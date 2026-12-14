//! The `rates` driver, the merchant's own rates: the zone that takes the shipment, and what each
//! of its rates charges. Zones are written here too, with [`PendingZone::create`].

use std::cmp::{Ordering, Reverse};
use std::collections::BTreeSet;
use std::future::{Future, IntoFuture};
use std::pin::Pin;

use laravel::container::Container;
use laravel::db;
use laravel_currency::{Currency, Money};

use crate::integrations::organization::current_organization;
use crate::providers::RateProvider;
use crate::{
    Address, Error, PendingRate, PendingZone, RateRule, Shipment, ShippingConfig, ShippingOption,
    ShippingRate, ShippingZone, ShippingZoneArea,
};

/// How many times a zone's write is tried when the database asks for a retry.
const ATTEMPTS: u32 = 5;

impl PendingZone {
    /// Writes the zone, its areas and its rates, in one transaction, and returns it. Awaiting the
    /// pending zone does the same.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example() -> laravel::Result<()> {
    /// let gbp = |amount| Money::of(amount, "GBP");
    /// let uk = ShippingZone::named("UK")
    ///     .countries(["GB"])
    ///     .rate(ShippingRate::flat("Standard", gbp("4.99")?).days(3).free_over(gbp("50.00")?))
    ///     .create()
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a zone or a rate it can't take, such as a zone that applies
    /// nowhere or a rate with no bands: then nothing is written. The database's, when it can't
    /// be written.
    pub async fn create(self) -> laravel::Result<ShippingZone> {
        self.check()?;
        db::transaction_with_attempts(ATTEMPTS, async |_| {
            let zone = ShippingZone::create().name(self.name.clone()).await?;
            for area in &self.areas {
                ShippingZoneArea::create()
                    .zone_id(zone.id)
                    .country(area.country.clone())
                    .region(area.region.clone())
                    .postcode(area.postcode.clone())
                    .await?;
            }
            for rate in &self.rates {
                write(&zone, rate).await?;
            }
            Ok(zone)
        })
        .await
    }
}

/// Awaiting a pending zone creates it, as [`PendingZone::create`] does.
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example() -> laravel::Result<()> {
/// let world = ShippingZone::named("Rest of the world").everywhere().await?;
/// # Ok(()) }
/// ```
impl IntoFuture for PendingZone {
    type Output = laravel::Result<ShippingZone>;
    type IntoFuture = Pin<Box<dyn Future<Output = Self::Output> + Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.create())
    }
}

impl ShippingZone {
    /// Adds `rate` to the zone, in the zone's organization, and returns it.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example(uk: ShippingZone) -> laravel::Result<()> {
    /// let express = uk
    ///     .add_rate(ShippingRate::flat("Express", Money::of("9.99", "GBP")?).days(1))
    ///     .await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] for a rate it can't take, such as one with no bands: then nothing is
    /// written. The database's, when it can't be written.
    pub async fn add_rate(&self, rate: PendingRate) -> laravel::Result<ShippingRate> {
        rate.check()?;
        write(self, &rate).await
    }
}

/// Writes `rate` to `zone`, in the zone's organization.
async fn write(zone: &ShippingZone, rate: &PendingRate) -> laravel::Result<ShippingRate> {
    ShippingRate::create()
        .zone_id(zone.id)
        .organization_id(zone.organization_id)
        .name(rate.name.clone())
        .carrier(rate.carrier.clone())
        .rule(rate.rule.clone())
        .free_over(rate.free_over)
        .handling(rate.handling)
        .days(rate.days.map(i64::from))
        .await
}

/// The `rates` driver: the most specific zone that takes the shipment, of the current
/// organization's in the database and `ShippingConfig`'s, and each of its rates that applies.
pub(crate) struct OwnRates {
    /// `ShippingConfig`'s zones, which serve every organization.
    zones: Vec<PendingZone>,
}

impl OwnRates {
    pub(crate) async fn new(app: Container) -> laravel::Result<Self> {
        Ok(Self {
            zones: app.config().section::<ShippingConfig>().zones.clone(),
        })
    }
}

impl RateProvider for OwnRates {
    async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        let to = Destination::of(&shipment.destination);
        let organization = current_organization();
        let areas = ShippingZoneArea::query()
            .filter(ShippingZoneArea::organization_id.eq(organization))
            .get()
            .await
            .map_err(unreadable)?;
        // The most specific area wins. A tie goes to the database's zone of the lowest id, then
        // to the first config zone.
        let configured = self
            .zones
            .iter()
            .filter_map(|zone| {
                let best = zone
                    .areas
                    .iter()
                    .filter_map(|area| to.specificity(&area.country, &area.region, &area.postcode))
                    .max()?;
                Some((best, zone))
            })
            .min_by_key(|&(best, _)| Reverse(best));
        let stored = areas
            .iter()
            .filter_map(|area| {
                Some((
                    to.specificity(&area.country, &area.region, &area.postcode)?,
                    area.zone_id,
                ))
            })
            .min_by_key(|&(best, zone_id)| (Reverse(best), zone_id))
            .filter(|&(best, _)| configured.is_none_or(|(theirs, _)| best >= theirs));

        let offers = if let Some((_, zone_id)) = stored {
            // The organization too: a rate or area made with `create()` naming another
            // organization's zone is its maker's.
            let rates = ShippingRate::query()
                .filter(ShippingRate::zone_id.eq(zone_id))
                .filter(ShippingRate::organization_id.eq(organization))
                .oldest(ShippingRate::id)
                .get()
                .await
                .map_err(unreadable)?;
            if let Some(currencies) =
                other_currencies(shipment, rates.iter().map(|rate| &rate.rule))
            {
                let zone = ShippingZone::query()
                    .filter(ShippingZone::id.eq(zone_id))
                    .filter(ShippingZone::organization_id.eq(organization))
                    .first()
                    .await
                    .map_err(unreadable)?;
                let name = zone.map_or_else(|| format!("zone {zone_id}"), |zone| zone.name);
                return Err(in_other_currencies(shipment, &name, &currencies));
            }
            rates
                .iter()
                .map(|rate| {
                    offer(
                        shipment,
                        &rate.name,
                        rate.carrier.as_deref(),
                        &rate.rule,
                        rate.free_over.money(),
                        rate.handling.money(),
                        rate.days.and_then(|days| u32::try_from(days).ok()),
                    )
                })
                .collect::<Vec<_>>()
        } else if let Some((_, zone)) = configured {
            if let Some(currencies) =
                other_currencies(shipment, zone.rates.iter().map(|rate| &rate.rule))
            {
                return Err(in_other_currencies(shipment, &zone.name, &currencies));
            }
            zone.rates
                .iter()
                .map(|rate| {
                    offer(
                        shipment,
                        &rate.name,
                        rate.carrier.as_deref(),
                        &rate.rule,
                        rate.free_over,
                        rate.handling,
                        rate.days,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        offers.into_iter().filter_map(Result::transpose).collect()
    }
}

/// The driver's failure when the database can't be read.
fn unreadable(error: laravel::Error) -> Error {
    Error::Unavailable {
        provider: "rates".to_owned(),
        reason: format!("the shipping zones couldn't be read: {error}"),
    }
}

/// The currencies of `rules` when they have some and none is the subtotal's: no rule of them
/// can apply then, whatever the shipment.
fn other_currencies<'a>(
    shipment: &Shipment,
    rules: impl IntoIterator<Item = &'a RateRule>,
) -> Option<BTreeSet<Currency>> {
    let currencies: BTreeSet<_> = rules
        .into_iter()
        .filter_map(|rule| match rule {
            RateRule::Flat { price } => Some(price.currency),
            RateRule::ByWeight { bands } => bands.first().map(|band| band.price.currency),
            RateRule::ByPrice { bands } => bands.first().map(|band| band.price.currency),
        })
        .collect();
    let basket = shipment.subtotal.currency;
    (!currencies.is_empty() && !currencies.contains(&basket)).then_some(currencies)
}

/// No option, as the zone `zone` that takes `shipment` has its rates in `currencies` alone.
fn in_other_currencies(shipment: &Shipment, zone: &str, currencies: &BTreeSet<Currency>) -> Error {
    let basket = shipment.subtotal.currency;
    let theirs: Vec<_> = currencies.iter().map(ToString::to_string).collect();
    Error::NoOptions {
        country: shipment.destination.country.clone(),
        reason: format!(
            "{zone}'s rates are in {}, and the basket is in {basket}, so add a {basket} rate to {zone}",
            theirs.join(" and ")
        ),
    }
}

/// A shipment's destination as areas have it: the country and region upper case, the postcode
/// and its outward code upper case without whitespace. Outside the UK's format, the outward
/// code is the whole postcode.
struct Destination {
    country: String,
    region: String,
    postcode: String,
    outward: String,
}

impl Destination {
    fn of(address: &Address) -> Self {
        let postcode = address
            .postcode
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase();
        Self {
            country: address.country.trim().to_ascii_uppercase(),
            region: address
                .region
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase(),
            outward: address
                .postcode_parts()
                .map_or_else(|| postcode.clone(), |(outward, _)| outward),
            postcode,
        }
    }

    /// How specifically an area takes it: 3 by its postcode pattern, 2 its region, 1 its
    /// country, 0 everywhere. `None` when a part the area has doesn't match. A pattern ending in
    /// `*` is a prefix of the postcode; another is the postcode or its outward code, so `E1`
    /// takes `E1 6AN` but not `E10 5NP` or `E1W 1AA`.
    fn specificity(&self, country: &str, region: &str, postcode: &str) -> Option<u8> {
        let postcode_matches = match postcode.strip_suffix('*') {
            Some(prefix) => self.postcode.starts_with(prefix),
            None => postcode.is_empty() || postcode == self.postcode || postcode == self.outward,
        };
        let takes = (country.is_empty() || country == self.country)
            && (region.is_empty() || region == self.region)
            && postcode_matches;
        takes.then_some(if !postcode.is_empty() {
            3
        } else if !region.is_empty() {
            2
        } else {
            u8::from(!country.is_empty())
        })
    }
}

/// What a rate charges `shipment`, as an option: its band's or flat price plus `handling`, and
/// 0 when the subtotal is at or over `free_over`. `None` when it doesn't apply: in another
/// currency than the subtotal's, by weight with no weight, or over its last band.
fn offer(
    shipment: &Shipment,
    name: &str,
    carrier: Option<&str>,
    rule: &RateRule,
    free_over: Option<Money>,
    handling: Option<Money>,
    days: Option<u32>,
) -> Result<Option<ShippingOption>, Error> {
    let subtotal = shipment.subtotal;
    let price = match rule {
        RateRule::Flat { price } => Some(*price),
        RateRule::ByWeight { bands } => shipment.weight().and_then(|weight| {
            bands
                .iter()
                .find(|band| band.up_to >= weight)
                .map(|band| band.price)
        }),
        RateRule::ByPrice { bands } => bands
            .iter()
            .find(|band| band.up_to.compare(subtotal).is_ok_and(Ordering::is_ge))
            .map(|band| band.price),
    };
    let Some(price) = price.filter(|price| price.currency == subtotal.currency) else {
        return Ok(None);
    };
    let price = match handling {
        Some(fee) => price.add(fee)?,
        None => price,
    };
    let price = if free_over.is_some_and(|over| subtotal.compare(over).is_ok_and(Ordering::is_ge)) {
        Money { amount: 0, ..price }
    } else {
        price
    };
    let mut option = ShippingOption::new(name, price);
    if let Some(carrier) = carrier {
        option = option.carrier(carrier);
    }
    if let Some(days) = days {
        option = option.days(days);
    }
    Ok(Some(option))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::{cluster, gbp};
    use crate::{Line, Parcel, Weight};

    fn usd(amount: &str) -> Money {
        Money::of(amount, "USD").unwrap()
    }

    fn flat(name: &str) -> PendingRate {
        ShippingRate::flat(name, gbp("4.99"))
    }

    /// What `zones` offer each of `shipments` from the config, and again from the database once
    /// they're written there: the two agree.
    async fn quote(zones: &[PendingZone], shipments: &[Shipment]) -> Vec<Vec<ShippingOption>> {
        let configured = OwnRates {
            zones: zones.to_vec(),
        };
        let mut offers = Vec::new();
        for shipment in shipments {
            offers.push(configured.rates(shipment).await.unwrap());
        }
        for zone in zones {
            zone.clone().create().await.unwrap();
        }
        let stored = OwnRates { zones: Vec::new() };
        for (shipment, offered) in shipments.iter().zip(&offers) {
            assert_eq!(
                &stored.rates(shipment).await.unwrap(),
                offered,
                "the database offers {shipment:?} what the config does"
            );
        }
        offers
    }

    fn services(offers: &[ShippingOption]) -> Vec<&str> {
        offers.iter().map(|offer| offer.service.as_str()).collect()
    }

    fn prices(offers: &[Vec<ShippingOption>]) -> Vec<Vec<String>> {
        offers
            .iter()
            .map(|offered| {
                offered
                    .iter()
                    .map(|offer| offer.price.to_string())
                    .collect()
            })
            .collect()
    }

    #[tokio::test]
    async fn the_most_specific_area_wins() {
        let zones = [
            ShippingZone::named("World")
                .everywhere()
                .rate(flat("World")),
            ShippingZone::named("UK").countries(["GB"]).rate(flat("UK")),
            ShippingZone::named("England")
                .regions("GB", ["ENG"])
                .rate(flat("England")),
            ShippingZone::named("London")
                .postcodes("GB", ["SW*"])
                .rate(flat("London")),
            ShippingZone::named("Whitechapel")
                .postcodes("GB", ["E1 6AN"])
                .rate(flat("Whitechapel")),
        ];
        let to = |address| Shipment::to(address, gbp("30.00"));
        let shipments = [
            to(Address::new("GB").postcode("sw1a 1aa")),
            to(Address::new("gb").postcode("E16AN")),
            to(Address::new("GB").postcode("E1 6AB")),
            to(Address::new("GB").region("eng").postcode("M1 1AA")),
            to(Address::new("GB").region("ENG").postcode("SW1A 1AA")),
            to(Address::new("GB").region("SCT")),
            to(Address::new("FR")),
        ];
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let offers = quote(&zones, &shipments).await;
                let won: Vec<_> = offers
                    .iter()
                    .flat_map(|offered| services(offered))
                    .collect();
                assert_eq!(
                    won,
                    [
                        "London",
                        "Whitechapel",
                        "UK",
                        "England",
                        "London",
                        "UK",
                        "World"
                    ]
                );
            })
            .await;
    }

    #[tokio::test]
    async fn a_postcode_pattern_is_an_outward_code_or_with_a_star_a_prefix() {
        let zones = [
            ShippingZone::named("World")
                .everywhere()
                .rate(flat("World")),
            ShippingZone::named("UK").countries(["GB"]).rate(flat("UK")),
            ShippingZone::named("E1")
                .postcodes("GB", ["e1"])
                .rate(flat("E1")),
            ShippingZone::named("N1*")
                .postcodes("GB", ["N1*"])
                .rate(flat("N1*")),
            ShippingZone::named("Jersey")
                .postcodes("JE", ["JE2"])
                .rate(flat("Jersey")),
            ShippingZone::named("Paris")
                .postcodes("FR", ["750"])
                .rate(flat("Paris")),
        ];
        let to = |country, postcode| {
            Shipment::to(Address::new(country).postcode(postcode), gbp("30.00"))
        };
        let shipments = [
            to("GB", "E1 6AN"),
            to("GB", "e16an"),
            to("GB", "E10 5NP"),
            to("GB", "E1W 1AA"),
            to("GB", "N10 1AA"),
            to("GB", "N1C 4AG"),
            to("JE", "JE2 3AB"),
            // Outside the UK's format, a plain pattern is the whole postcode.
            to("FR", "75001"),
        ];
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let offers = quote(&zones, &shipments).await;
                let won: Vec<_> = offers
                    .iter()
                    .flat_map(|offered| services(offered))
                    .collect();
                assert_eq!(
                    won,
                    ["E1", "E1", "UK", "UK", "N1*", "N1*", "Jersey", "World"]
                );
            })
            .await;
    }

    #[tokio::test]
    async fn a_tie_goes_to_the_database_then_its_oldest_zone() {
        let uk = Shipment::to(Address::new("GB"), gbp("30.00"));
        let london = Shipment::to(Address::new("GB").postcode("SW1A 1AA"), gbp("30.00"));
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let configured = OwnRates {
                    zones: vec![
                        ShippingZone::named("UK, configured")
                            .countries(["GB"])
                            .rate(flat("UK, configured")),
                        ShippingZone::named("UK, configured later")
                            .countries(["GB"])
                            .rate(flat("UK, configured later")),
                        ShippingZone::named("London, configured")
                            .postcodes("GB", ["SW*"])
                            .rate(flat("London, configured")),
                    ],
                };
                let offered = configured.rates(&uk).await.unwrap();
                assert_eq!(services(&offered), ["UK, configured"]);

                for name in ["UK, stored", "UK, stored later"] {
                    ShippingZone::named(name)
                        .countries(["GB"])
                        .rate(flat(name))
                        .await
                        .unwrap();
                }
                let offered = configured.rates(&uk).await.unwrap();
                assert_eq!(services(&offered), ["UK, stored"]);
                let offered = configured.rates(&london).await.unwrap();
                assert_eq!(
                    services(&offered),
                    ["London, configured"],
                    "a more specific config zone beats the database's"
                );
            })
            .await;
    }

    #[tokio::test]
    async fn a_weight_band_takes_the_first_that_fits() {
        let zones = [ShippingZone::named("UK").countries(["GB"]).rate(
            ShippingRate::by_weight("Parcel")
                .up_to(Weight::kg(2).unwrap(), gbp("4.99"))
                .up_to(Weight::kg(5).unwrap(), gbp("7.99")),
        )];
        let weighing =
            |weight| Shipment::to(Address::new("GB"), gbp("30.00")).parcel(Parcel::new(weight));
        let shipments = [
            weighing(Weight::kg(2).unwrap()),
            weighing(Weight::lb(4).unwrap()),
            weighing(Weight::kg(3).unwrap()),
            Shipment::to(Address::new("GB"), gbp("30.00"))
                .line(Line::new("MUG", 10, gbp("3.00")).weight(Weight::g(350).unwrap())),
            weighing(Weight::g(5001).unwrap()),
            Shipment::to(Address::new("GB"), gbp("30.00")),
        ];
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let offers = quote(&zones, &shipments).await;
                assert_eq!(
                    prices(&offers),
                    [
                        &["4.99 GBP"][..],
                        &["4.99 GBP"],
                        &["7.99 GBP"],
                        &["7.99 GBP"],
                        &[],
                        &[],
                    ]
                );
            })
            .await;
    }

    #[tokio::test]
    async fn a_price_band_takes_the_subtotal() {
        let zones = [ShippingZone::named("UK").countries(["GB"]).rate(
            ShippingRate::by_price("Standard")
                .up_to(gbp("20.00"), gbp("4.99"))
                .up_to(gbp("50.00"), gbp("2.99")),
        )];
        let shipments = ["20.00", "20.01", "50.01"]
            .map(|subtotal| Shipment::to(Address::new("GB"), gbp(subtotal)));
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let offers = quote(&zones, &shipments).await;
                assert_eq!(prices(&offers), [&["4.99 GBP"][..], &["2.99 GBP"], &[]]);
            })
            .await;
    }

    #[tokio::test]
    async fn adds_handling_and_ships_free_over_the_amount() {
        let zones = [ShippingZone::named("UK").countries(["GB"]).rate(
            ShippingRate::flat("Express", gbp("9.99"))
                .handling(gbp("1.50"))
                .free_over(gbp("50.00"))
                .carrier("Royal Mail")
                .days(1),
        )];
        let shipments =
            ["49.99", "50.00"].map(|subtotal| Shipment::to(Address::new("GB"), gbp(subtotal)));
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let offers = quote(&zones, &shipments).await;
                assert_eq!(prices(&offers), [["11.49 GBP"], ["0.00 GBP"]]);
                let express = &offers[0][0];
                assert_eq!(
                    (
                        express.carrier.as_deref(),
                        express.days,
                        express.code.as_deref()
                    ),
                    (Some("Royal Mail"), Some(1), None)
                );
            })
            .await;
    }

    #[tokio::test]
    async fn leaves_out_a_rate_in_another_currency() {
        let zones = [ShippingZone::named("Everywhere")
            .everywhere()
            .rate(ShippingRate::flat("Dollars", usd("4.99")))
            .rate(ShippingRate::by_price("Dollar bands").up_to(usd("20.00"), usd("4.99")))
            .rate(flat("Pounds"))];
        let shipments = [
            Shipment::to(Address::new("GB"), gbp("10.00")),
            Shipment::to(Address::new("US"), usd("10.00")),
        ];
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let offers = quote(&zones, &shipments).await;
                assert_eq!(services(&offers[0]), ["Pounds"]);
                assert_eq!(services(&offers[1]), ["Dollars", "Dollar bands"]);
            })
            .await;
    }

    #[tokio::test]
    async fn nothing_matching_is_no_options() {
        let zones = [ShippingZone::named("UK")
            .countries(["GB"])
            .rate(ShippingRate::by_weight("Parcel").up_to(Weight::kg(2).unwrap(), gbp("4.99")))];
        let shipments = [
            Shipment::to(Address::new("FR"), gbp("30.00")),
            Shipment::to(Address::new("GB"), gbp("30.00")),
        ];
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                let none = OwnRates { zones: Vec::new() };
                assert_eq!(none.rates(&shipments[1]).await.unwrap(), []);
                assert_eq!(quote(&zones, &shipments).await, [[], []]);
            })
            .await;
    }

    #[cfg(feature = "organization")]
    #[tokio::test]
    async fn another_organizations_zones_dont_count() {
        use laravel_organization::Organization;

        let acme: Organization = serde_json::from_value(serde_json::json!({
            "id": 42, "owner_id": 1, "name": "Acme", "slug": "acme", "personal": false,
            "settings": {}, "deleted_at": null, "suspended_at": null,
            "created_at": "2026-12-13T09:00:00Z", "updated_at": "2026-12-13T09:00:00Z",
        }))
        .unwrap();
        let uk = Shipment::to(Address::new("GB"), gbp("30.00"));
        let cluster = cluster(1).await;
        cluster
            .on(0, async || {
                acme.make_current();
                ShippingZone::named("Acme's UK")
                    .countries(["GB"])
                    .rate(flat("Acme's UK"))
                    .await
                    .unwrap();
                Organization::forget_current();

                let driver = OwnRates {
                    zones: vec![
                        ShippingZone::named("Everywhere")
                            .everywhere()
                            .rate(flat("Everywhere")),
                    ],
                };
                let offered = driver.rates(&uk).await.unwrap();
                assert_eq!(services(&offered), ["Everywhere"]);
                acme.make_current();
                let offered = driver.rates(&uk).await.unwrap();
                assert_eq!(services(&offered), ["Acme's UK"]);
                Organization::forget_current();
            })
            .await;
    }
}
