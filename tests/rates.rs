//! Zones of the merchant's own rates, written with `create()`, `.await` and `add_rate`, and the
//! zones those refuse.

mod common;

use common::{cluster, error, gbp};
use laravel_shipping_calculator::prelude::*;
use laravel_shipping_calculator::{RateRule, ShippingZoneArea, WeightBand};

/// How many zones, areas and rates the database has.
async fn counts() -> [u64; 3] {
    [
        ShippingZone::query().count().await.unwrap(),
        ShippingZoneArea::query().count().await.unwrap(),
        ShippingRate::query().count().await.unwrap(),
    ]
}

#[tokio::test]
async fn create_writes_the_zone_its_areas_and_its_rates() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let zone = ShippingZone::named("UK")
                .countries(["gb", "GB"])
                .postcodes("GB", ["sw1a 1aa"])
                .rate(
                    ShippingRate::flat("Standard", gbp("4.99"))
                        .days(3)
                        .free_over(gbp("50.00")),
                )
                .rate(
                    ShippingRate::by_weight("Express")
                        .up_to(Weight::kg(2).unwrap(), gbp("9.99"))
                        .handling(gbp("1.00"))
                        .carrier("DPD"),
                )
                .create()
                .await
                .unwrap();
            assert_eq!((zone.name.as_str(), zone.organization_id), ("UK", 0));

            let mut areas: Vec<_> = zone
                .areas()
                .get()
                .await
                .unwrap()
                .into_iter()
                .map(|area| (area.country, area.region, area.postcode))
                .collect();
            areas.sort();
            assert_eq!(
                areas,
                [
                    ("GB".into(), String::new(), String::new()),
                    ("GB".into(), String::new(), "SW1A1AA".into()),
                ],
                "a repeated area is written once, normalized"
            );

            let mut rates = zone.rates().get().await.unwrap();
            rates.sort_by_key(|rate| rate.id);
            let written: Vec<_> = rates
                .iter()
                .map(|rate| {
                    (
                        rate.name.as_str(),
                        rate.carrier.as_deref(),
                        rate.rule.clone(),
                        rate.free_over.money(),
                        rate.handling.money(),
                        rate.days,
                    )
                })
                .collect();
            assert_eq!(
                written,
                [
                    (
                        "Standard",
                        None,
                        RateRule::Flat { price: gbp("4.99") },
                        Some(gbp("50.00")),
                        None,
                        Some(3),
                    ),
                    (
                        "Express",
                        Some("DPD"),
                        RateRule::ByWeight {
                            bands: vec![WeightBand {
                                up_to: Weight::kg(2).unwrap(),
                                price: gbp("9.99"),
                            }],
                        },
                        None,
                        Some(gbp("1.00")),
                        None,
                    ),
                ]
            );
        })
        .await;
}

#[tokio::test]
async fn awaiting_a_zone_creates_it_and_add_rate_adds_one() {
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            let world = ShippingZone::named("World").everywhere().await.unwrap();
            let express = world
                .add_rate(ShippingRate::flat("Express", gbp("9.99")).days(1))
                .await
                .unwrap();
            assert_eq!(
                (express.zone_id, express.organization_id, express.days),
                (world.id, world.organization_id, Some(1))
            );
            assert_eq!(counts().await, [1, 1, 1]);
            let area = &world.areas().get().await.unwrap()[0];
            assert_eq!(
                (
                    area.country.as_str(),
                    area.region.as_str(),
                    area.postcode.as_str()
                ),
                ("", "", ""),
                "everywhere is every column blank"
            );
        })
        .await;
}

#[tokio::test]
async fn a_refused_zone_or_rate_writes_nothing() {
    let uk = || ShippingZone::named("UK").countries(["GB"]);
    let refused = [
        (
            ShippingZone::named(" ").everywhere(),
            "A zone's name must be 1 to 255 characters.",
        ),
        (
            ShippingZone::named("x".repeat(256)).everywhere(),
            "A zone's name must be 1 to 255 characters.",
        ),
        (
            ShippingZone::named("Nowhere"),
            "A zone must say where it applies.",
        ),
        (
            ShippingZone::named("US").regions("US", ["CA", " "]),
            "A region or postcode can't be blank.",
        ),
        (
            ShippingZone::named("UK").countries(["GBR"]),
            "The country must be a two-letter code, such as GB.",
        ),
        (
            ShippingZone::named("London").postcodes("GB", ["S*W"]),
            "A postcode pattern can only end in *.",
        ),
        (
            uk().rate(ShippingRate::flat("", gbp("4.99"))),
            "A rate's name must be 1 to 255 characters.",
        ),
        (
            uk().rate(ShippingRate::by_weight("Express").up_to(gbp("20.00"), gbp("4.99"))),
            "A rate's bands must all be by weight, or all by price.",
        ),
        (
            uk().rate(ShippingRate::by_price("Standard")),
            "A rate by weight or price needs at least one band.",
        ),
        (
            uk().rate(
                ShippingRate::flat("Standard", gbp("4.99"))
                    .free_over(Money::of("50.00", "USD").unwrap()),
            ),
            "A rate's prices must all be in one currency.",
        ),
        (
            uk().rate(ShippingRate::flat("Standard", gbp("-0.01"))),
            "A shipping price can't be under 0.",
        ),
        (
            uk().rate(
                ShippingRate::by_price("Standard")
                    .up_to(gbp("50.00"), gbp("2.99"))
                    .up_to(gbp("20.00"), gbp("4.99")),
            ),
            "A rate's bands must go up, each limit over the one before.",
        ),
    ];
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            for (zone, reason) in refused {
                let refusal = zone.create().await.unwrap_err();
                assert!(refusal.is_invalid(), "{refusal}");
                assert_eq!(error(&refusal).message(), reason, "{refusal}");
            }
            assert_eq!(counts().await, [0, 0, 0]);

            let zone = uk().await.unwrap();
            let refusal = zone
                .add_rate(ShippingRate::by_weight("Express"))
                .await
                .unwrap_err();
            assert_eq!(
                error(&refusal).message(),
                "A rate by weight or price needs at least one band."
            );
            assert_eq!(counts().await, [1, 1, 0]);
        })
        .await;
}

#[cfg(feature = "organization")]
#[tokio::test]
async fn add_rate_writes_the_rate_in_its_zones_organization() {
    use laravel_organization::Organization;

    let acme: Organization = serde_json::from_value(serde_json::json!({
        "id": 42, "owner_id": 1, "name": "Acme", "slug": "acme", "personal": false,
        "settings": {}, "deleted_at": null, "suspended_at": null,
        "created_at": "2026-12-13T09:00:00Z", "updated_at": "2026-12-13T09:00:00Z",
    }))
    .unwrap();
    let cluster = cluster(1).await;
    cluster
        .on(0, async || {
            acme.make_current();
            let zone = ShippingZone::named("Acme's UK")
                .countries(["GB"])
                .await
                .unwrap();
            Organization::forget_current();
            let express = zone
                .add_rate(ShippingRate::flat("Express", gbp("9.99")))
                .await
                .unwrap();
            assert_eq!(
                (zone.organization_id, express.organization_id),
                (42, 42),
                "the zone's organization, not the current one"
            );
        })
        .await;
}
