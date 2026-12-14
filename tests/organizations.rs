//! With laravel-organization's guard on, as an app with its `OrganizationServiceProvider` has it:
//! a shop reads and changes its own zones, areas and rates alone, and its storefront quotes them
//! beside the zone set in code.

#![cfg(feature = "organization")]

mod common;

use common::{Cluster, cluster_of, error, gbp, organization};
use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::model;
use laravel_organization::prelude::*;
use laravel_organization::{Error as Refused, OrganizationServiceProvider};
use laravel_shipping_calculator::prelude::*;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
}

impl HasOrganizations for User {}

/// One app with both providers, our rates alone, and a zone in code for everyone.
async fn shops() -> Cluster {
    cluster_of(1, |app| {
        app.with_envs([
            ("ORGANIZATION_PROJECTS", "false"),
            ("SHIPPING_DRIVER", "rates"),
            ("SHIPPING_FALLBACK", "none"),
        ])
        .with_providers(|providers| {
            providers.add(OrganizationServiceProvider::<User>::new());
            providers.add(ShippingServiceProvider::new());
        })
        .with_config(|config, _env| {
            config.section_mut::<ShippingConfig>().zones.push(
                ShippingZone::named("World")
                    .everywhere()
                    .rate(ShippingRate::flat("Post", gbp("9.99"))),
            );
        })
    })
    .await
}

/// What the guard or the write hooks refused.
fn refused<T: std::fmt::Debug>(result: laravel::Result<T>) -> Refused {
    let error = result.unwrap_err();
    error
        .downcast_ref::<Refused>()
        .unwrap_or_else(|| panic!("not the guard's refusal: {error}"))
        .clone()
}

fn unscoped(table: &str, refusal: &Refused) -> bool {
    matches!(refusal, Refused::UnscopedQuery { table: theirs, .. } if *theirs == table)
}

fn cross_tenant(refusal: &Refused) -> bool {
    matches!(refusal, Refused::CrossTenantWrite { .. })
}

/// The services quoted to the shipment, by the current shop or none.
async fn services() -> laravel::Result<Vec<String>> {
    let shipment = Shipment::to(Address::new("GB").postcode("EH1 1AA"), gbp("20.00"));
    let quotes = Shipping::quote(&shipment).await?;
    Ok(quotes
        .options
        .into_iter()
        .map(|option| option.service)
        .collect())
}

#[tokio::test]
async fn a_shop_reads_and_changes_its_own_zones_areas_and_rates_alone() {
    let (bow, leith) = (organization(1, "Bow"), organization(2, "Leith"));
    let cluster = shops().await;
    cluster
        .on(0, async || {
            let uk = |service| {
                ShippingZone::named("UK")
                    .countries(["GB"])
                    .rate(ShippingRate::flat(service, gbp("3.00")))
            };
            let leiths = leith.execute(|| uk("Courier")).await.unwrap();
            let bows = bow.execute(|| uk("Same day")).await.unwrap();
            let (mut leiths_rate, leiths_area) = without_organization_scope(async {
                let rate = leiths.rates().first().await?.unwrap();
                let area = leiths.areas().first().await?.unwrap();
                Ok::<_, laravel::Error>((rate, area))
            })
            .await
            .unwrap();

            bow.execute(|| async {
                let reads = [
                    ("shipping_zones", refused(ShippingZone::query().get().await)),
                    ("shipping_rates", refused(ShippingRate::query().get().await)),
                    (
                        "shipping_zone_areas",
                        refused(ShippingZoneArea::query().get().await),
                    ),
                    (
                        "shipping_zones",
                        refused(ShippingZone::find(leiths.id).await),
                    ),
                    ("shipping_rates", refused(bows.rates().get().await)),
                ];
                for (table, refusal) in reads {
                    assert!(unscoped(table, &refusal), "{refusal}");
                }
                let mut zones = ShippingZone::scoped().get().await?;
                assert_eq!(
                    zones.iter().map(|zone| zone.id).collect::<Vec<_>>(),
                    [bows.id]
                );
                let mut rates = bows
                    .rates()
                    .filter(ShippingRate::tenant_scope())
                    .get()
                    .await?;
                assert_eq!(rates.len(), 1);
                assert_eq!(ShippingRate::scoped().count().await?, 1);
                assert_eq!(ShippingZoneArea::scoped().count().await?, 1);

                // A model with another shop's key, as a form or a session could forge it.
                let mut forged = zones[0].clone();
                forged.id = leiths.id;
                let writes = [
                    refused(leiths_rate.update().handling(Some(gbp("1.00"))).await),
                    refused(leiths_area.delete().await),
                    refused(
                        leiths
                            .add_rate(ShippingRate::flat("Free", gbp("0.00")))
                            .await,
                    ),
                    refused(leiths.delete().await),
                    refused(forged.delete().await),
                ];
                for refusal in writes {
                    assert!(cross_tenant(&refusal), "{refusal}");
                }

                assert_eq!(services().await?, ["Same day"]);
                rates[0].update().name("Next day").await?;
                assert_eq!(services().await?, ["Next day"]);
                zones.remove(0).delete().await
            })
            .await
            .unwrap();

            assert_eq!(bow.execute(services).await.unwrap(), ["Post"]);
            assert_eq!(leith.execute(services).await.unwrap(), ["Courier"]);
            assert_eq!(
                services().await.unwrap(),
                ["Post"],
                "a guest gets the zone in code"
            );
            let outside = refused(ShippingZone::query().count().await);
            assert!(unscoped("shipping_zones", &outside), "{outside}");
            let own = ShippingZone::query().filter(ShippingZone::organization_id.eq(0));
            assert_eq!(
                own.count().await.unwrap(),
                0,
                "the zones of no organization"
            );
            let left = without_organization_scope(async {
                Ok::<_, laravel::Error>([
                    ShippingZone::query().count().await?,
                    ShippingZoneArea::query().count().await?,
                    ShippingRate::query().count().await?,
                ])
            })
            .await
            .unwrap();
            assert_eq!(left, [1, 1, 1], "Leith's zone, area and rate, untouched");
        })
        .await;
}

#[tokio::test]
async fn an_option_quoted_at_one_shop_is_gone_at_another() {
    let (bow, leith) = (organization(1, "Bow"), organization(2, "Leith"));
    let cluster = shops().await;
    cluster
        .on(0, async || {
            let shipment = Shipment::to(Address::new("GB"), gbp("20.00"));
            bow.execute(|| {
                ShippingZone::named("UK")
                    .countries(["GB"])
                    .rate(ShippingRate::flat("Same day", gbp("6.00")))
            })
            .await
            .unwrap();
            let quotes = bow.execute(|| Shipping::quote(&shipment)).await.unwrap();
            let same_day = quotes.options[0].clone();
            assert_eq!(same_day.service, "Same day");

            let confirmed = bow.execute(|| Shipping::confirm(&shipment, &same_day));
            assert_eq!(confirmed.await.unwrap(), same_day);
            let elsewhere = leith.execute(|| Shipping::confirm(&shipment, &same_day));
            assert_eq!(
                error(&elsewhere.await.unwrap_err()),
                Error::OptionGone {
                    option: "Same day".into()
                }
            );
        })
        .await;
}
