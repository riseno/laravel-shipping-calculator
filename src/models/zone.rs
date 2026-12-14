use laravel::model::{Draft, HasMany, Hooks, model};
use laravel::time::Timestamp;

use crate::ShippingRate;
use crate::integrations::organization::current_organization;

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
/// without spaces, matched exactly or, ending in `*`, as a prefix.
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
    /// A postcode pattern, such as `SW*` or `E16AN`, or `""` for any.
    pub postcode: String,
}

/// A new zone or area belongs to the current organization, unless the create names one.
impl Hooks for ShippingZone {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        if draft.get(Self::organization_id).is_none() {
            draft.set(Self::organization_id, current_organization());
        }
        Ok(())
    }
}

impl Hooks for ShippingZoneArea {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        if draft.get(Self::organization_id).is_none() {
            draft.set(Self::organization_id, current_organization());
        }
        Ok(())
    }
}
