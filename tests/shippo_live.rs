//! Asks Shippo's test API, with a test token in `SHIPPO_TEST_API_KEY`:
//! `SHIPPO_TEST_API_KEY=shippo_test_.. cargo test --features laravel/database-sqlite --test shippo_live`.
//! Without the token it says so and passes, as CI has none.

use laravel::Application;
use laravel_shipping_calculator::prelude::*;

#[tokio::test]
async fn shippo_quotes_a_us_shipment() {
    let Ok(key) = std::env::var("SHIPPO_TEST_API_KEY") else {
        println!("skipped: set SHIPPO_TEST_API_KEY to a Shippo test token to ask Shippo");
        return;
    };
    // Shippo's example: San Francisco 94117 to 94103, a 12 x 8 x 4 in, 2 lb parcel.
    let to = Address::new("US")
        .name("Mrs. Hippo")
        .line1("965 Mission St")
        .line2("Ste 572")
        .city("San Francisco")
        .region("CA")
        .postcode("94103");
    let from = Address::new("US")
        .name("Mr. Hippo")
        .company("Shippo")
        .line1("215 Clayton St.")
        .city("San Francisco")
        .region("CA")
        .postcode("94117")
        .phone("+1 555 341 9393")
        .email("support@goshippo.com");
    let parcel =
        Parcel::new(Weight::lb(2).unwrap()).dimensions(Dimensions::inches(12, 8, 4).unwrap());
    let shipment = Shipment::to(to, Money::of("50.00", "USD").unwrap())
        .from(from)
        .parcel(parcel);

    let quotes = Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("SHIPPING_DRIVER", "shippo"),
            ("SHIPPO_API_KEY", key.as_str()),
        ])
        .with_providers(|providers| {
            providers.add(ShippingServiceProvider::new());
        })
        .create()
        .scope(async || Shipping::driver("shippo").quote(&shipment).await)
        .await
        .unwrap();
    assert!(
        quotes
            .options
            .iter()
            .any(|option| option.provider == "shippo"
                && option.price.currency.code() == "USD"
                && option.carrier.is_some()
                && option.code.is_some()),
        "{quotes:?}"
    );
}
