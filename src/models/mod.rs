//! The models: zones of the merchant's own rates, where each applies, and what it charges.

mod builder;
mod rate;
mod values;
mod zone;

pub use builder::{BandLimit, PendingRate, PendingZone};
pub use rate::{PriceBand, RateRule, ShippingRate, ShippingRateUpdate, WeightBand};
pub use values::OptionalMoney;
pub use zone::{ShippingZone, ShippingZoneArea, ShippingZoneAreaUpdate, ShippingZoneUpdate};
