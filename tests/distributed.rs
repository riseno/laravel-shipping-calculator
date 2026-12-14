//! Several servers quote one shipment at once, with the cache in their shared database: every
//! server offers the same options under the same ids, and Shippo is asked once per cache window.

mod common;

use common::cluster_with;
use laravel::http::client::{self, HttpFake};
use laravel::time::ToSpan;
use laravel_shipping_calculator::prelude::*;
use serde_json::Value;

mod cache_tables {
    laravel::cache::tables!();
}

/// Shippo's example: San Francisco 94117 to 94103, a 12 x 8 x 4 in, 2 lb parcel.
fn shipment() -> Shipment {
    let to = Address::new("US")
        .city("San Francisco")
        .region("CA")
        .postcode("94103");
    let from = Address::new("US")
        .city("San Francisco")
        .region("CA")
        .postcode("94117");
    let parcel =
        Parcel::new(Weight::lb(2).unwrap()).dimensions(Dimensions::inches(12, 8, 4).unwrap());
    Shipment::to(to, Money::of("50.00", "USD").unwrap())
        .from(from)
        .parcel(parcel)
}

/// Every option's id, for each of `n` quotes asked at once over the servers.
async fn race(cluster: &common::Cluster, n: usize) -> Vec<Vec<String>> {
    cluster
        .race(n, |_| {
            Box::pin(async {
                let quotes = Shipping::quote(&shipment()).await.unwrap();
                quotes.options.into_iter().map(|option| option.id).collect()
            })
        })
        .await
}

fn asked(shippo: &[HttpFake]) -> usize {
    shippo.iter().map(|fake| fake.sent().len()).sum()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn servers_share_one_answer_per_cache_window() {
    let env = [
        ("CACHE_STORE", "database"),
        ("SHIPPING_DRIVER", "shippo"),
        ("SHIPPO_API_KEY", "shippo_test_fake"),
        ("SHIPPO_ENDPOINT", "https://shippo.test"),
    ];
    let cluster = cluster_with(3, &env, ShippingServiceProvider::new()).await;
    cluster
        .on(0, async || {
            laravel::db::transaction(async |tx| cache_tables::migrate(tx).await)
                .await
                .unwrap();
        })
        .await;
    let rates: Value = serde_json::from_str(include_str!("fixtures/shippo/rates.json")).unwrap();
    let mut shippo = Vec::new();
    for i in 0..cluster.apps.len() {
        let fake = cluster
            .on(i, async || {
                client::fake()
                    .prevent_stray_requests()
                    .with("https://shippo.test/*", rates.clone())
            })
            .await;
        shippo.push(fake);
    }

    let first = race(&cluster, 12).await;
    assert_eq!(first[0].len(), 3, "Shippo's three USD rates");
    assert!(first.iter().all(|ids| *ids == first[0]), "{first:?}");
    assert_eq!(
        asked(&shippo),
        1,
        "one server asked, the others read its answer"
    );

    // SHIPPING_CACHE_MINUTES is 10.
    for app in &cluster.apps {
        app.travel(11.minutes());
    }
    let later = race(&cluster, 12).await;
    assert!(later.iter().all(|ids| *ids == first[0]), "{later:?}");
    assert_eq!(asked(&shippo), 2, "asked again once the window closed");
}
