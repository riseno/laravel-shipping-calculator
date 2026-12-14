use laravel::model::{HasMany, model};
use laravel::time::Timestamp;

use crate::ShippingRate;

/// A zone of the merchant's own rates: where they apply, as areas, and what each charges, as
/// rates. Make one with [`ShippingZone::named`]. With the `organization` feature, it belongs to
/// the organization that was current when it was made.
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example() -> laravel::Result<()> {
/// for zone in ShippingZone::query().get().await? {
///     println!("{} has {} rates", zone.name, zone.rates().get().await?.len());
/// }
/// # Ok(()) }
/// ```
///
/// With the `organization` feature, laravel-organization refuses a read without its scope, as
/// `query()`, `find` and `zone.rates()` are, with `UnscopedQuery`, inside an organization or not:
/// read the organization's zones with `ShippingZone::scoped()`, a zone's rates with
/// `zone.rates().filter(ShippingRate::tenant_scope())`, and the zones of no organization with
/// `.filter(ShippingZone::organization_id.eq(0))`.
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "shipping_zones", hooks)]
#[non_exhaustive]
pub struct ShippingZone {
    pub id: i64,
    /// The organization it belongs to, `0` without the `organization` feature.
    #[default]
    pub organization_id: i64,
    /// What the merchant calls it, such as "UK".
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Where it applies.
    #[has_many(foreign_key = "zone_id")]
    pub areas: HasMany<ShippingZoneArea>,
    /// What it charges.
    #[has_many(foreign_key = "zone_id")]
    pub rates: HasMany<ShippingRate>,
}

/// A place a zone applies: a country, a region of it, or postcodes in it; every column `""`
/// is everywhere. Countries and regions are upper case; a postcode is an upper-case pattern
/// without spaces, matched as the whole postcode or, in the UK's format, its outward code, or,
/// ending in `*`, as a prefix.
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example(zone: ShippingZone) -> laravel::Result<()> {
/// for area in zone.areas().get().await? {
///     println!("{} {} {}", area.country, area.region, area.postcode);
/// }
/// # Ok(()) }
/// ```
#[cfg_attr(
    feature = "organization",
    laravel_organization::belongs_to_organization
)]
#[model(table = "shipping_zone_areas", hooks)]
#[non_exhaustive]
pub struct ShippingZoneArea {
    pub id: i64,
    pub zone_id: i64,
    /// Its zone's organization.
    #[default]
    pub organization_id: i64,
    /// ISO 3166-1's two letters, or `""` for every country.
    pub country: String,
    /// A region as the country codes it, such as `CA`, or `""` for all of the country.
    pub region: String,
    /// A postcode pattern, such as `SW*`, `E1` or `E16AN`, or `""` for any.
    pub postcode: String,
}
