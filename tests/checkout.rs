//! A checkout: the cart quotes on one server, the customer picks an option, and the order confirms
//! it on another, as it came back from the browser, after the merchant changed a price or dropped
//! a rate in between.

mod common;

use common::{cluster, error, gbp};
use laravel_shipping_calculator::RateRule;
use laravel_shipping_calculator::prelude::*;

fn basket() -> Shipment {
    Shipment::to(Address::new("GB").postcode("SW1A 1AA"), gbp("42.00"))
}

/// The option the customer picked, as the browser sends it back with the order.
fn sent_back(option: &ShippingOption) -> ShippingOption {
    serde_json::from_value(serde_json::to_value(option).unwrap()).unwrap()
}

/// The options' services and prices.
fn offered(quotes: &Quotes) -> Vec<(&str, String)> {
    quotes
        .options
        .iter()
        .map(|option| (option.service.as_str(), option.price.to_string()))
        .collect()
}

#[tokio::test]
async fn the_order_confirms_what_the_cart_offered_and_refuses_what_changed_since() {
    let cluster = cluster(2).await;
    let (mut standard, express) = cluster
        .on(0, async || {
            let uk = ShippingZone::named("UK").countries(["GB"]).await.unwrap();
            let rate = |name, price| ShippingRate::flat(name, gbp(price));
            (
                uk.add_rate(rate("Standard", "4.99").days(3)).await.unwrap(),
                uk.add_rate(rate("Express", "9.99").days(1)).await.unwrap(),
            )
        })
        .await;

    let cart = cluster
        .on(0, async || Shipping::quote(&basket()).await.unwrap())
        .await;
    assert_eq!(
        offered(&cart),
        [
            ("Standard", "4.99 GBP".into()),
            ("Express", "9.99 GBP".into())
        ]
    );
    let order = async |chosen: &ShippingOption| {
        let chosen = sent_back(chosen);
        cluster
            .on(1, async || Shipping::confirm(&basket(), &chosen).await)
            .await
    };
    assert_eq!(order(&cart.options[0]).await.unwrap(), cart.options[0]);

    cluster
        .on(0, async || {
            standard
                .update()
                .rule(RateRule::Flat { price: gbp("5.49") })
                .await
                .unwrap();
        })
        .await;
    let refused = order(&cart.options[0]).await.unwrap_err();
    assert_eq!(
        error(&refused),
        Error::PriceChanged {
            option: "Standard".into(),
            was: gbp("4.99"),
            now: gbp("5.49"),
        }
    );
    // The cart asks again, and the option keeps its id at the new price.
    let again = cluster
        .on(0, async || Shipping::quote(&basket()).await.unwrap())
        .await;
    assert_eq!(again.options[0].id, cart.options[0].id);
    assert_eq!(order(&again.options[0]).await.unwrap().price, gbp("5.49"));

    cluster
        .on(0, async || express.delete().await.unwrap())
        .await;
    let refused = order(&cart.options[1]).await.unwrap_err();
    assert!(refused.is_option_gone());
    assert_eq!(
        error(&refused),
        Error::OptionGone {
            option: "Express".into()
        }
    );
}
