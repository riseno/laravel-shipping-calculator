//! The manager: drivers combined, failures, the fallback, the timeout, markup, the cache, confirm
//! and the fake. Drivers of the test's stand in for the live ones, and for `rates` where a test
//! counts its calls or needs it to fail.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(feature = "organization")]
use common::organization;
use common::{Logs, cluster, cluster_of, cluster_with, error, gbp};
use laravel::testing::prelude::*;
use laravel_shipping_calculator::prelude::*;

/// A driver that answers its services at its prices, in the subtotal's currency, or fails, and
/// counts the times it's asked.
#[derive(Clone)]
struct Canned {
    answer: Result<Vec<(&'static str, &'static str)>, Error>,
    asked: Arc<AtomicUsize>,
}

impl Canned {
    fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }
}

impl RateProvider for Canned {
    async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let currency = shipment.subtotal.currency;
        self.answer
            .clone()?
            .into_iter()
            .map(|(service, price)| Ok(ShippingOption::new(service, Money::of(price, currency)?)))
            .collect()
    }
}

fn answering(options: &[(&'static str, &'static str)]) -> Canned {
    Canned {
        answer: Ok(options.to_vec()),
        asked: Arc::default(),
    }
}

/// A driver that fails as a provider that's down does.
fn failing(provider: &str) -> Canned {
    Canned {
        answer: Err(Error::Unavailable {
            provider: provider.to_owned(),
            reason: format!("{provider} answered 503"),
        }),
        asked: Arc::default(),
    }
}

/// A driver that answers after 3 seconds.
struct Slow;

impl RateProvider for Slow {
    async fn rates(&self, _shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        laravel::task::sleep(3.seconds()).await;
        Ok(vec![ShippingOption::new("Slow boat", gbp("1.00"))])
    }
}

/// The package's provider with `drivers` by name.
fn provider(drivers: &[(&str, &Canned)]) -> ShippingServiceProvider {
    drivers.iter().fold(
        ShippingServiceProvider::new(),
        |provider, (name, driver)| {
            let driver = (*driver).clone();
            provider.extend(*name, move |_app| {
                let driver = driver.clone();
                async move { Ok(driver) }
            })
        },
    )
}

/// Your own rates: a UK zone with Standard at 4.99.
async fn uk() {
    ShippingZone::named("UK")
        .countries(["GB"])
        .rate(ShippingRate::flat("Standard", gbp("4.99")))
        .await
        .unwrap();
}

fn shipment() -> Shipment {
    Shipment::to(Address::new("GB").postcode("SW1A 1AA"), gbp("42.00"))
}

/// The options' providers, services and prices.
fn priced(quotes: &Quotes) -> Vec<(String, String, String)> {
    quotes
        .options
        .iter()
        .map(|option| {
            let price = option.price.to_string();
            (option.provider.clone(), option.service.clone(), price)
        })
        .collect()
}

fn row(provider: &str, service: &str, price: &str) -> (String, String, String) {
    (provider.into(), service.into(), price.into())
}

/// The failures' providers and reasons.
fn failed(quotes: &Quotes) -> Vec<(&str, &str)> {
    quotes
        .failures
        .iter()
        .map(|failure| (failure.provider.as_str(), failure.reason.as_str()))
        .collect()
}

#[tokio::test]
async fn combines_every_drivers_options_by_price() {
    let courier = answering(&[("Express", "12.00"), ("Ground", "7.50")]);
    let post = answering(&[("Letter", "3.00")]);
    let env = [
        ("SHIPPING_DRIVER", "courier,post"),
        ("SHIPPING_FALLBACK", "none"),
    ];
    let cluster = cluster_with(1, &env, provider(&[("courier", &courier), ("post", &post)])).await;
    cluster
        .on(0, async || {
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(
                priced(&quotes),
                [
                    row("post", "Letter", "3.00 GBP"),
                    row("courier", "Ground", "7.50 GBP"),
                    row("courier", "Express", "12.00 GBP"),
                ]
            );
            assert!(quotes.failures.is_empty() && !quotes.fallback);
            assert!(quotes.options.iter().all(|option| option.id.len() == 32));
        })
        .await;
}

#[tokio::test]
async fn a_driver_that_fails_leaves_the_others_options_and_its_failure() {
    let courier = failing("courier");
    let post = answering(&[("Letter", "3.00")]);
    let courier_config = Canned {
        answer: Err(Error::Config {
            setting: "COURIER_URL".into(),
            message: "isn't a URL: give https://..".into(),
        }),
        asked: Arc::default(),
    };
    let env = [
        ("SHIPPING_DRIVER", "courier,broken,post"),
        ("SHIPPING_FALLBACK", "none"),
    ];
    let drivers = [
        ("courier", &courier),
        ("broken", &courier_config),
        ("post", &post),
    ];
    let cluster = cluster_with(1, &env, provider(&drivers)).await;
    cluster
        .on(0, async || {
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(priced(&quotes), [row("post", "Letter", "3.00 GBP")]);
            // A driver's own `Unavailable` gives its reason alone, any other error its message.
            assert_eq!(
                failed(&quotes),
                [
                    ("courier", "courier answered 503"),
                    ("broken", "COURIER_URL isn't a URL: give https://.."),
                ]
            );
            assert!(!quotes.fallback);
        })
        .await;
}

#[tokio::test]
async fn the_fallback_answers_when_every_driver_fails() {
    let env = [("SHIPPING_DRIVER", "fake"), ("SHIPPING_FALLBACK", "rates")];
    let cluster = cluster_with(1, &env, ShippingServiceProvider::new()).await;
    cluster
        .on(0, async || {
            uk().await;
            Shipping::fake().await.fail("fake", "fake answered 503");
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(priced(&quotes), [row("rates", "Standard", "4.99 GBP")]);
            assert_eq!(failed(&quotes), [("fake", "fake answered 503")]);
            assert!(quotes.fallback);
        })
        .await;
}

#[tokio::test]
async fn unavailable_names_the_first_driver_and_what_the_fallback_did() {
    let (courier, post) = (failing("courier"), failing("post"));
    let none = "SHIPPING_FALLBACK is none: set it to rates for your own rates to answer when a provider is down";
    for (fallback, rates, then) in [
        ("rates", failing("rates"), "rates, the fallback, failed too"),
        (
            "rates",
            answering(&[]),
            "rates, the fallback, had nothing for GB",
        ),
        // Asked with the drivers already.
        (
            "post",
            answering(&[("Standard", "4.99")]),
            "post, the fallback, failed too",
        ),
        ("none", answering(&[("Standard", "4.99")]), none),
    ] {
        let unavailable = Error::Unavailable {
            provider: "courier".into(),
            reason: format!("courier answered 503; {then}"),
        };
        let env = [
            ("SHIPPING_DRIVER", "courier,post"),
            ("SHIPPING_FALLBACK", fallback),
        ];
        let drivers = [("courier", &courier), ("post", &post), ("rates", &rates)];
        let cluster = cluster_with(1, &env, provider(&drivers)).await;
        cluster
            .on(0, async || {
                let refused = Shipping::quote(&shipment()).await.unwrap_err();
                assert!(refused.is_unavailable());
                assert_eq!(error(&refused), unavailable, "with the fallback {fallback}");
            })
            .await;
    }
}

#[tokio::test]
async fn a_driver_too_slow_counts_as_failed() {
    let (logs, _capturing) = Logs::capture();
    let post = answering(&[("Letter", "3.00")]);
    let env = [
        ("SHIPPING_DRIVER", "slow,post"),
        ("SHIPPING_FALLBACK", "none"),
        ("SHIPPING_TIMEOUT", "1"),
    ];
    let provider = provider(&[("post", &post)]).extend("slow", async |_app| Ok(Slow));
    let cluster = cluster_with(1, &env, provider).await;
    cluster
        .on(0, async || {
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(priced(&quotes), [row("post", "Letter", "3.00 GBP")]);
            assert_eq!(
                failed(&quotes),
                [(
                    "slow",
                    "it didn't answer within 1s: raise SHIPPING_TIMEOUT if it's often this slow"
                )]
            );
        })
        .await;
    let warned: Vec<_> = logs
        .text()
        .lines()
        .filter(|line| line.starts_with("level=WARN"))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        warned,
        [
            "level=WARN message=slow couldn't quote the shipment (it didn't answer within 1s: raise SHIPPING_TIMEOUT if it's often this slow) provider=\"slow\" "
        ]
    );
}

#[tokio::test]
async fn no_options_when_every_driver_answers_with_none() {
    let (courier, rates) = (answering(&[]), answering(&[("Standard", "4.99")]));
    let env = [
        ("SHIPPING_DRIVER", "courier"),
        ("SHIPPING_FALLBACK", "rates"),
    ];
    let cluster = cluster_with(
        1,
        &env,
        provider(&[("courier", &courier), ("rates", &rates)]),
    )
    .await;
    cluster
        .on(0, async || {
            let refused = Shipping::quote(&shipment()).await.unwrap_err();
            assert!(refused.is_no_options());
            assert_eq!(
                refused.to_string(),
                "No shipping option covers the shipment to GB: add a zone that covers GB with ShippingZone::named(..), or check what the providers in SHIPPING_DRIVER offer"
            );
            assert_eq!(rates.asked(), 0, "the fallback is for failures");

            let to_uk = Shipment::to(Address::new("UK"), gbp("42.00"));
            let refused = Shipping::quote(&to_uk).await.unwrap_err();
            assert_eq!(
                refused.to_string(),
                "No shipping option covers the shipment to UK: the United Kingdom's ISO 3166-1 code is GB, not UK"
            );
        })
        .await;
}

#[tokio::test]
async fn no_options_names_the_zone_that_takes_it_when_its_rates_are_in_another_currency() {
    let dublin = || {
        ShippingZone::named("Dublin")
            .postcodes("IE", ["D*"])
            .rate(ShippingRate::flat(
                "Courier",
                Money::of("5.00", "EUR").unwrap(),
            ))
    };
    let europe = || {
        ShippingZone::named("Europe")
            .countries(["IE", "FR"])
            .rate(ShippingRate::flat("Post", gbp("9.99")))
    };
    let to_dublin = Shipment::to(Address::new("IE").postcode("D02 X285"), gbp("20.00"));
    let because = "No shipping option covers the shipment to IE: Dublin's rates are in EUR, and the basket is in GBP, so add a GBP rate to Dublin";
    let stored = cluster(1).await;
    stored
        .on(0, async || {
            europe().await.unwrap();
            dublin().await.unwrap();
            let refused = Shipping::quote(&to_dublin).await.unwrap_err();
            assert!(refused.is_no_options());
            assert_eq!(refused.to_string(), because, "in the database");
        })
        .await;
    let configured = cluster_of(1, |app| {
        app.with_providers(|providers| {
            providers.add(ShippingServiceProvider::new());
        })
        .with_config(move |config, _env| {
            let zones = &mut config.section_mut::<ShippingConfig>().zones;
            zones.extend([europe(), dublin()]);
        })
    })
    .await;
    configured
        .on(0, async || {
            let refused = Shipping::quote(&to_dublin).await.unwrap_err();
            assert_eq!(refused.to_string(), because, "in the config");
        })
        .await;
}

#[tokio::test]
async fn the_same_shipment_gets_the_same_ids_whatever_its_subtotal() {
    let courier = answering(&[("Ground", "7.50"), ("Express", "12.00")]);
    let env = [
        ("SHIPPING_DRIVER", "courier"),
        ("SHIPPING_CACHE_MINUTES", "0"),
    ];
    let cluster = cluster_with(1, &env, provider(&[("courier", &courier)])).await;
    cluster
        .on(0, async || {
            let ids = async |shipment: Shipment| {
                let quotes = Shipping::quote(&shipment).await.unwrap();
                let mut ids: Vec<_> = quotes.options.into_iter().map(|option| option.id).collect();
                // Free options all cost 0, which can change their order.
                ids.sort();
                ids
            };
            let first = ids(shipment()).await;
            assert_eq!(first.len(), 2);
            assert_ne!(first[0], first[1]);
            assert_eq!(ids(shipment()).await, first);

            let mut coupon = shipment();
            coupon.subtotal = gbp("10.00");
            coupon.free_shipping = true;
            assert_eq!(ids(coupon).await, first);

            let elsewhere = Shipment::to(Address::new("FR").postcode("75001"), gbp("42.00"));
            assert!(ids(elsewhere).await.iter().all(|id| !first.contains(id)));
        })
        .await;
}

#[tokio::test]
async fn markup_and_rounding_apply_to_live_drivers_only_and_free_shipping_to_all() {
    let courier = answering(&[("Ground", "4.99")]);
    let env = [
        ("SHIPPING_DRIVER", "rates,courier"),
        ("SHIPPING_MARKUP_PERCENT", "10"),
        ("SHIPPING_MARKUP_AMOUNT", "1"),
        ("SHIPPING_ROUND_TO", "0.25"),
    ];
    let cluster = cluster_with(1, &env, provider(&[("courier", &courier)])).await;
    cluster
        .on(0, async || {
            uk().await;
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(
                priced(&quotes),
                [
                    row("rates", "Standard", "4.99 GBP"),
                    row("courier", "Ground", "6.50 GBP"),
                ],
                "4.99, then 5.49 at 10%, 6.49 with 1, and 6.50 at a step of 0.25"
            );

            let mut free = shipment();
            free.free_shipping = true;
            let quotes = Shipping::quote(&free).await.unwrap();
            assert_eq!(quotes.options.len(), 2);
            assert!(quotes.options.iter().all(|option| option.price == gbp("0")));
        })
        .await;
}

#[tokio::test]
async fn the_cache_answers_a_live_drivers_second_quote_but_never_a_failure() {
    let (courier, down, rates) = (
        answering(&[("Ground", "7.50")]),
        failing("down"),
        answering(&[("Standard", "4.99")]),
    );
    let env = [("SHIPPING_DRIVER", "courier,down,rates")];
    let drivers = [("courier", &courier), ("down", &down), ("rates", &rates)];
    let cluster = cluster_with(1, &env, provider(&drivers)).await;
    cluster
        .on(0, async || {
            let first = Shipping::quote(&shipment()).await.unwrap();
            let second = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(second, first);
            assert_eq!((courier.asked(), down.asked(), rates.asked()), (1, 2, 2));

            // However the postcode is typed, it's one shipment: the same ids, from the cache.
            let typed = Shipment::to(Address::new("GB").postcode(" sw1a1aa"), gbp("42.00"));
            assert_eq!(Shipping::quote(&typed).await.unwrap(), first);
            assert_eq!(courier.asked(), 1);

            let euros = Shipment::to(
                Address::new("GB").postcode("SW1A 1AA"),
                Money::of(42, "EUR").unwrap(),
            );
            let quotes = Shipping::quote(&euros).await.unwrap();
            assert_eq!(courier.asked(), 2, "the cache keeps each currency apart");
            assert!(
                quotes
                    .options
                    .iter()
                    .all(|option| option.price.currency == euros.subtotal.currency)
            );
        })
        .await;
}

#[tokio::test]
async fn confirm_returns_the_option_or_says_what_changed() {
    let env = [("SHIPPING_DRIVER", "fake"), ("SHIPPING_FALLBACK", "none")];
    let cluster = cluster_with(1, &env, ShippingServiceProvider::new()).await;
    cluster
        .on(0, async || {
            let shipping = Shipping::fake().await;
            let ground = |price| ShippingOption::new("Ground", gbp(price)).carrier("UPS");
            shipping.respond("fake", [ground("7.50")]);
            let chosen = Shipping::quote(&shipment()).await.unwrap().options[0].clone();
            assert_eq!(
                Shipping::confirm(&shipment(), &chosen).await.unwrap(),
                chosen
            );

            // The customer's price is the one the provider gives now, not the one sent back.
            let mut cheaper = chosen.clone();
            cheaper.price = gbp("0.01");
            let changed = Error::PriceChanged {
                option: "Ground".into(),
                was: gbp("0.01"),
                now: gbp("7.50"),
            };
            let refused = Shipping::confirm(&shipment(), &cheaper).await.unwrap_err();
            assert_eq!(error(&refused), changed);

            shipping.respond("fake", [ground("8.00")]);
            let refused = Shipping::confirm(&shipment(), &chosen).await.unwrap_err();
            assert!(refused.is_price_changed());
            assert_eq!(
                error(&refused),
                Error::PriceChanged {
                    option: "Ground".into(),
                    was: gbp("7.50"),
                    now: gbp("8.00"),
                }
            );

            let gone = Error::OptionGone {
                option: "Ground".into(),
            };
            shipping.respond("fake", []);
            let refused = Shipping::confirm(&shipment(), &chosen).await.unwrap_err();
            assert_eq!(error(&refused), gone);

            // A provider sent back from the browser must be one of the configured drivers.
            shipping.respond("fake", [ground("7.50")]);
            let mut elsewhere = chosen.clone();
            elsewhere.provider = "rates".into();
            let refused = Shipping::confirm(&shipment(), &elsewhere)
                .await
                .unwrap_err();
            assert_eq!(error(&refused), gone);

            shipping.fail("fake", "Shippo answered 503");
            let refused = Shipping::confirm(&shipment(), &chosen).await.unwrap_err();
            assert_eq!(
                error(&refused),
                Error::Unavailable {
                    provider: "fake".into(),
                    reason: "Shippo answered 503".into(),
                }
            );
            assert_eq!(
                refused.to_string(),
                "fake couldn't quote the shipment (Shippo answered 503)",
                "a confirm has no fallback to speak of"
            );
        })
        .await;
}

/// What a checkout form sends back: the address, and the option the customer chose, as the quote
/// gave it.
#[laravel::input]
#[validate(anyone)]
struct Checkout {
    to: Address,
    chosen: ShippingOption,
}

async fn checkout(Valid(input): Valid<Checkout>) -> laravel::Result<Json<ShippingOption>> {
    let shipment = Shipment::to(input.to, gbp("20.00"));
    Ok(Json(Shipping::confirm(&shipment, &input.chosen).await?))
}

#[tokio::test]
async fn a_request_takes_the_address_and_the_chosen_option_as_its_input() {
    let cluster = cluster_of(1, |app| {
        let env = [
            ("SHIPPING_DRIVER", "fake"),
            ("SHIPPING_FALLBACK", "none"),
            ("APP_DEBUG", "false"),
        ];
        app.with_envs(env)
            .with_providers(|providers| {
                providers.add(ShippingServiceProvider::new());
            })
            .with_routing(|routing, _| {
                routing.routes(|router| {
                    router.post("/checkout", checkout);
                });
            })
    })
    .await;
    let to = Address::new("GB").postcode("EH1 1AA");
    let shipment = Shipment::to(to.clone(), gbp("20.00"));
    let quotes = cluster
        .on(0, async || Shipping::quote(&shipment).await)
        .await;
    let chosen = &quotes.unwrap().options[0];

    let typed = json!({ "country": "gb", "postcode": "eh11aa" });
    for to in [json!(to), typed] {
        cluster.apps[0]
            .post("/checkout")
            .json(json!({ "to": to, "chosen": chosen }))
            .await
            .assert_ok()
            .assert_json(chosen);
    }

    // Every provider down is the customer's to retry, so it's told so, not "Server Error".
    cluster
        .on(0, async || {
            Shipping::fake().await.fail("fake", "Shippo answered 503");
        })
        .await;
    cluster.apps[0]
        .post("/checkout")
        .json(json!({ "to": to, "chosen": chosen }))
        .await
        .assert_status(503)
        .assert_exact_json(json!({
            "message": "Shipping can't be worked out right now. Please try again in a few minutes.",
            "error": "unavailable",
        }));
}

#[tokio::test]
async fn a_named_driver_answers_alone_with_no_fallback() {
    let (courier, rates) = (failing("courier"), answering(&[("Standard", "4.99")]));
    let post = answering(&[("Letter", "3.00")]);
    let env = [
        ("SHIPPING_DRIVER", "courier"),
        ("SHIPPING_FALLBACK", "rates"),
    ];
    let drivers = [("courier", &courier), ("post", &post), ("rates", &rates)];
    let cluster = cluster_with(1, &env, provider(&drivers)).await;
    cluster
        .on(0, async || {
            let refused = Shipping::driver("courier")
                .quote(&shipment())
                .await
                .unwrap_err();
            assert!(refused.is_unavailable());
            assert_eq!(rates.asked(), 0);

            let post = Shipping::driver("post");
            let quotes = post.quote(&shipment()).await.unwrap();
            assert_eq!(priced(&quotes), [row("post", "Letter", "3.00 GBP")]);
            assert!(quotes.failures.is_empty() && !quotes.fallback);
            let chosen = &quotes.options[0];
            assert_eq!(&post.confirm(&shipment(), chosen).await.unwrap(), chosen);
            let refused = Shipping::driver("rates").confirm(&shipment(), chosen).await;
            assert!(
                refused.unwrap_err().is_option_gone(),
                "another driver's option"
            );

            let refused = Shipping::driver("pigeon")
                .quote(&shipment())
                .await
                .unwrap_err();
            assert!(refused.is_unknown_driver());
            assert!(
                refused
                    .to_string()
                    .contains("use courier, fake, post, rates or shippo")
            );
        })
        .await;
}

#[tokio::test]
async fn the_fake_answers_for_the_live_drivers_and_records_every_quote() {
    // A driver the fake stands in for, which fails the test if it's asked.
    let courier = failing("courier");
    let env = [("SHIPPING_DRIVER", "courier,rates")];
    let cluster = cluster_with(1, &env, provider(&[("courier", &courier)])).await;
    cluster
        .on(0, async || {
            uk().await;
            let shipping = Shipping::fake().await;
            shipping.assert_nothing_quoted();

            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(
                priced(&quotes),
                [
                    row("rates", "Standard", "4.99 GBP"),
                    row("courier", "Standard", "5.00 GBP"),
                    row("courier", "Express", "15.00 GBP"),
                ],
                "the fake driver's options, and your own rates"
            );
            assert_eq!(courier.asked(), 0);

            shipping.fail("courier", "courier answered 503");
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(failed(&quotes), [("courier", "courier answered 503")]);

            shipping.assert_quoted_times(2);
            shipping.assert_quoted(|shipment| shipment.destination.country == "GB");
            let missed = std::panic::catch_unwind(|| {
                shipping.assert_quoted(|shipment| shipment.destination.country == "FR");
            });
            let message = missed.unwrap_err().downcast::<String>().unwrap();
            assert!(message.starts_with("no shipment quoted matches, of the 2 quoted:"));
            let missed = std::panic::catch_unwind(|| shipping.assert_nothing_quoted());
            let message = missed.unwrap_err().downcast::<String>().unwrap();
            assert!(message.starts_with("expected 0 shipments quoted, but 2 were:"));

            Shipping::fake().await.assert_nothing_quoted();
        })
        .await;
}

#[tokio::test]
async fn quoting_without_the_provider_says_to_register_it() {
    let app = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .create();
    app.scope(async || {
        let refused = Shipping::quote(&shipment()).await.unwrap_err();
        assert_eq!(
            refused.to_string(),
            "ShippingServiceProvider isn't registered: add providers.add(ShippingServiceProvider::new()) to the application"
        );
    })
    .await;
}

#[tokio::test]
async fn no_error_failure_or_log_line_holds_the_shippo_key() {
    const KEY: &str = "never-show-this-shippo-key";
    let (logs, _capturing) = Logs::capture();
    let (courier, post) = (failing("courier"), answering(&[("Letter", "3.00")]));
    let env = [
        ("SHIPPING_DRIVER", "slow,courier,post"),
        ("SHIPPING_FALLBACK", "none"),
        ("SHIPPING_TIMEOUT", "1"),
        ("SHIPPO_API_KEY", KEY),
    ];
    let provider =
        provider(&[("courier", &courier), ("post", &post)]).extend("slow", async |_app| Ok(Slow));
    let cluster = cluster_with(1, &env, provider).await;
    let shown = cluster
        .on(0, async || {
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            let refused = Shipping::driver("courier")
                .quote(&shipment())
                .await
                .unwrap_err();
            let chosen = &quotes.options[0];
            let unconfirmed = Shipping::driver("courier")
                .confirm(&shipment(), chosen)
                .await
                .unwrap_err();
            format!("{quotes:?} {refused} {refused:?} {unconfirmed} {unconfirmed:?}")
        })
        .await;
    let logged = logs.text();
    assert!(
        logged.contains("provider=\"courier\"") && logged.contains("courier answered 503"),
        "the failure is logged: {logged}"
    );
    assert!(logged.contains("provider=\"slow\""), "{logged}");
    assert!(shown.contains("courier answered 503"), "{shown}");
    assert!(!shown.contains(KEY) && !logged.contains(KEY));
}

/// A driver that prices Ground in dollars, whatever the order's currency.
struct Dollars;

impl RateProvider for Dollars {
    async fn rates(&self, _shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        Ok(vec![ShippingOption::new(
            "Ground",
            Money::of("1.00", "USD")?,
        )])
    }
}

#[tokio::test]
async fn a_driver_price_under_0_or_in_another_currency_is_its_failure() {
    let (refund, post) = (
        answering(&[("Letter", "3.00"), ("Ground", "-5.00")]),
        answering(&[("Letter", "3.00")]),
    );
    let env = [
        ("SHIPPING_DRIVER", "refund,dollars,post"),
        ("SHIPPING_FALLBACK", "none"),
    ];
    let provider = provider(&[("refund", &refund), ("post", &post)])
        .extend("dollars", async |_app| Ok(Dollars));
    let cluster = cluster_with(1, &env, provider).await;
    cluster
        .on(0, async || {
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(priced(&quotes), [row("post", "Letter", "3.00 GBP")]);
            assert_eq!(
                failed(&quotes),
                [
                    ("refund", "it priced Ground at -5.00 GBP, under 0"),
                    (
                        "dollars",
                        "it priced Ground in USD, and the order is in GBP"
                    ),
                ]
            );
        })
        .await;
}

#[tokio::test]
async fn a_service_a_driver_offers_twice_is_offered_once_at_its_cheaper_price() {
    let courier = answering(&[("Ground", "7.50"), ("Express", "12.00"), ("Ground", "5.00")]);
    let env = [
        ("SHIPPING_DRIVER", "courier"),
        ("SHIPPING_FALLBACK", "none"),
    ];
    let cluster = cluster_with(1, &env, provider(&[("courier", &courier)])).await;
    cluster
        .on(0, async || {
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(
                priced(&quotes),
                [
                    row("courier", "Ground", "5.00 GBP"),
                    row("courier", "Express", "12.00 GBP"),
                ]
            );
            let chosen = &quotes.options[0];
            assert_eq!(
                &Shipping::confirm(&shipment(), chosen).await.unwrap(),
                chosen
            );
        })
        .await;
}

#[tokio::test]
async fn a_markup_past_the_largest_price_is_the_drivers_failure() {
    let (courier, post) = (
        answering(&[("Ground", "92233720368547758.07")]),
        answering(&[("Letter", "3.00")]),
    );
    let env = [
        ("SHIPPING_DRIVER", "courier,post"),
        ("SHIPPING_FALLBACK", "none"),
        ("SHIPPING_MARKUP_AMOUNT", "1"),
    ];
    let cluster = cluster_with(1, &env, provider(&[("courier", &courier), ("post", &post)])).await;
    cluster
        .on(0, async || {
            let quotes = Shipping::quote(&shipment()).await.unwrap();
            assert_eq!(priced(&quotes), [row("post", "Letter", "4.00 GBP")]);
            let failures = failed(&quotes);
            assert_eq!(failures[0].0, "courier");
            assert!(
                failures[0].1.starts_with("its price couldn't be marked up"),
                "{failures:?}"
            );
        })
        .await;
}

#[tokio::test]
async fn confirm_takes_the_fallbacks_option_only_while_the_drivers_have_none() {
    let env = [("SHIPPING_DRIVER", "fake"), ("SHIPPING_FALLBACK", "rates")];
    let cluster = cluster_with(1, &env, ShippingServiceProvider::new()).await;
    cluster
        .on(0, async || {
            uk().await;
            let shipping = Shipping::fake().await;
            shipping.fail("fake", "fake answered 429");
            let own = Shipping::quote(&shipment()).await.unwrap().options[0].clone();
            assert_eq!(own.provider, "rates");
            assert_eq!(Shipping::confirm(&shipment(), &own).await.unwrap(), own);

            // The driver is back: the cheaper own rate it stood in with is gone.
            shipping.respond("fake", [ShippingOption::new("Ground", gbp("7.50"))]);
            let refused = Shipping::confirm(&shipment(), &own).await.unwrap_err();
            assert_eq!(
                error(&refused),
                Error::OptionGone {
                    option: "Standard".into()
                }
            );
        })
        .await;
}

#[cfg(feature = "organization")]
#[tokio::test]
async fn another_organizations_option_is_gone_at_confirm() {
    use laravel_organization::Organization;

    let acme = organization(42, "Acme");
    let env = [("SHIPPING_DRIVER", "rates"), ("SHIPPING_FALLBACK", "none")];
    let cluster = cluster_with(1, &env, ShippingServiceProvider::new()).await;
    cluster
        .on(0, async || {
            uk().await;
            acme.make_current();
            ShippingZone::named("UK")
                .countries(["GB"])
                .rate(ShippingRate::flat("Standard", gbp("1.00")))
                .await
                .unwrap();
            let acmes = Shipping::quote(&shipment()).await.unwrap().options[0].clone();
            assert_eq!(acmes.price, gbp("1.00"));
            Organization::forget_current();

            let refused = Shipping::confirm(&shipment(), &acmes).await.unwrap_err();
            assert_eq!(
                error(&refused),
                Error::OptionGone {
                    option: "Standard".into()
                }
            );
        })
        .await;
}

#[cfg(feature = "organization")]
#[tokio::test]
async fn a_rate_or_area_made_in_another_organizations_zone_stays_its_own() {
    use laravel_shipping_calculator::RateRule;

    let (acme, rival) = (organization(42, "Acme"), organization(7, "Rival"));
    let env = [("SHIPPING_DRIVER", "rates"), ("SHIPPING_FALLBACK", "none")];
    let cluster = cluster_with(1, &env, ShippingServiceProvider::new()).await;
    cluster
        .on(0, async || {
            let shipment = shipment();
            let quote = async |shop: &laravel_organization::Organization| {
                shop.make_current();
                priced(&Shipping::quote(&shipment).await.unwrap())
            };
            acme.make_current();
            let zone = ShippingZone::named("UK")
                .countries(["GB"])
                .rate(ShippingRate::flat("Standard", gbp("4.99")))
                .await
                .unwrap();
            // The rival names Acme's zone, as a form's zone id could.
            rival.make_current();
            ShippingRate::create()
                .zone_id(zone.id)
                .name("Free")
                .rule(RateRule::Flat { price: gbp("0.00") })
                .await
                .unwrap();
            ShippingZoneArea::create()
                .zone_id(zone.id)
                .country("GB")
                .region("")
                .postcode("SW*")
                .await
                .unwrap();

            assert_eq!(quote(&acme).await, [row("rates", "Standard", "4.99 GBP")]);
            assert_eq!(quote(&rival).await, [row("rates", "Free", "0.00 GBP")]);
        })
        .await;
}
