//! The tables and models on a migrated database, and the settings boot refuses.

mod common;

use common::{cluster, cluster_with, error, gbp};
use laravel::testing::prelude::*;
use laravel_shipping_calculator::prelude::*;
use laravel_shipping_calculator::{RateRule, ShippingZoneArea, WeightBand};

#[tokio::test]
async fn models_read_back_what_they_wrote() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let zone = ShippingZone::create().name("UK").await.unwrap();
            let area = async |postcode: &str| {
                ShippingZoneArea::create()
                    .zone_id(zone.id)
                    .country("GB")
                    .region("")
                    .postcode(postcode)
                    .await
            };
            area("").await.unwrap();
            area("SW*").await.unwrap();
            assert!(area("SW*").await.is_err(), "a zone has each area once");

            let rule = RateRule::ByWeight {
                bands: vec![WeightBand {
                    up_to: Weight::kg(2).unwrap(),
                    price: gbp("4.99"),
                }],
            };
            let rate = ShippingRate::create()
                .zone_id(zone.id)
                .name("Standard")
                .rule(rule.clone())
                .free_over(gbp("50.00"))
                .days(3)
                .await
                .unwrap();
            let read = ShippingRate::find(rate.id).await.unwrap().unwrap();
            assert_eq!(read.organization_id, 0);
            assert_eq!(read.rule, rule);
            assert_eq!(read.free_over.money(), Some(gbp("50.00")));
            assert_eq!(read.handling.money(), None);
            assert_eq!((read.carrier, read.days), (None, Some(3)));

            let zone = ShippingZone::find(zone.id).await.unwrap().unwrap();
            assert_eq!(zone.organization_id, 0);
            assert_eq!(zone.areas().get().await.unwrap().len(), 2);
            assert_eq!(zone.rates().get().await.unwrap().len(), 1);

            zone.delete().await.unwrap();
            assert_eq!(ShippingZoneArea::query().count().await.unwrap(), 0);
            assert_eq!(ShippingRate::query().count().await.unwrap(), 0);
        })
        .await;
}

struct Pigeon;

impl RateProvider for Pigeon {
    async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        Ok(vec![ShippingOption::new(
            "Pigeon post",
            Money::of("3.00", shipment.subtotal.currency)?,
        )])
    }
}

async fn boot(env: &[(&str, &str)], provider: ShippingServiceProvider) -> laravel::Result<()> {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(env.iter().copied())
        .with_providers(|providers| {
            providers.add(provider);
        })
        .create()
        .boot()
        .await
}

#[tokio::test]
async fn boot_refuses_a_driver_it_doesnt_know_or_one_without_its_key() {
    let pigeon = [("SHIPPING_DRIVER", "rates,pigeon")];
    let refused = boot(&pigeon, ShippingServiceProvider::new())
        .await
        .unwrap_err();
    assert_eq!(
        error(&refused),
        Error::UnknownDriver {
            name: "pigeon".to_owned()
        }
    );
    let extended = ShippingServiceProvider::new().extend("pigeon", async |_app| Ok(Pigeon));
    boot(&pigeon, extended).await.unwrap();

    let refused = boot(
        &[("SHIPPING_DRIVER", "shippo")],
        ShippingServiceProvider::new(),
    )
    .await
    .unwrap_err();
    assert!(refused.is_not_configured());
    let keyed = [
        ("SHIPPING_DRIVER", "shippo"),
        ("SHIPPO_API_KEY", "shippo_test_x"),
    ];
    boot(&keyed, ShippingServiceProvider::new()).await.unwrap();

    let refused = boot(&[("SHIPPING_TIMEOUT", "0")], ShippingServiceProvider::new())
        .await
        .unwrap_err();
    assert!(refused.is_config());
}

#[tokio::test]
async fn production_has_no_fake_unless_its_the_apps() {
    let refusal = |setting: &str| Error::Config {
        setting: setting.to_owned(),
        message: "names fake, which prices every order 5.00 or 15.00: production has no fake but \
                  one the application extends"
            .to_owned(),
    };
    let faked = [("APP_ENV", "production"), ("SHIPPING_DRIVER", "fake")];
    let refused = boot(&faked, ShippingServiceProvider::new())
        .await
        .unwrap_err();
    assert_eq!(error(&refused), refusal("SHIPPING_DRIVER"));
    let fallback = [("APP_ENV", "production"), ("SHIPPING_FALLBACK", "fake")];
    let refused = boot(&fallback, ShippingServiceProvider::new())
        .await
        .unwrap_err();
    assert_eq!(error(&refused), refusal("SHIPPING_FALLBACK"));
    let production = cluster_with(
        1,
        &[("APP_ENV", "production")],
        ShippingServiceProvider::new(),
    );
    production
        .await
        .on(0, async || {
            let shipment = Shipment::to(Address::new("GB"), gbp("42.00"));
            let refused = Shipping::driver("fake").quote(&shipment).await.unwrap_err();
            assert_eq!(
                error(&refused),
                Error::UnknownDriver {
                    name: "fake".to_owned()
                }
            );
        })
        .await;

    let extended = ShippingServiceProvider::new().extend("fake", async |_app| Ok(Pigeon));
    boot(&faked, extended).await.unwrap();
    boot(
        &[("SHIPPING_DRIVER", "fake")],
        ShippingServiceProvider::new(),
    )
    .await
    .unwrap();
}
