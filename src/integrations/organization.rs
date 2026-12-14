//! The `organization` feature: each laravel-organization `Organization` has zones and rates of
//! its own. Without the feature, everything is organization `0`.

/// The current organization's id, or `0` outside one.
#[cfg(feature = "organization")]
pub(crate) fn current_organization() -> i64 {
    laravel_organization::Organization::current().map_or(0, |organization| organization.id)
}

/// `0`: without the `organization` feature there's one set of zones.
#[cfg(not(feature = "organization"))]
pub(crate) const fn current_organization() -> i64 {
    0
}

// laravel-rust 0.3's `#[model]` makes `find` and the route binding with no scope, so the scoped
// paths are laravel-organization's: `ShippingZone::scoped().get()`, `Scoped<ShippingZone>` and
// `ShippingZone::without_organization_scope()`. Not `#[belongs_to_organization]`: its guard would
// fail this package's own queries, and every guest's quote.
#[cfg(feature = "organization")]
mod tenant {
    use laravel::db::Builder;
    use laravel_organization::__private::{Level, TenantColumn};
    use laravel_organization::BelongsToTenant;

    use crate::{ShippingRate, ShippingZone, ShippingZoneArea};

    macro_rules! belongs_to_organization {
        ($($model:ty),*) => {$(
            impl BelongsToTenant for $model {
                const __TENANT: TenantColumn<Self> = TenantColumn {
                    level: Level::Organization,
                    column: Self::organization_id,
                };

                fn __query() -> Builder<Self> {
                    Self::query()
                }
            }
        )*};
    }

    belongs_to_organization!(ShippingZone, ShippingZoneArea, ShippingRate);
}
