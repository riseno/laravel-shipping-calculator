//! Step 2: the `rates` driver, the merchant's own rates: the zone that takes the shipment, and
//! what each of its rates charges. Step 2 also writes zones, with `PendingZone::create`.

use laravel::container::Container;

use crate::providers::RateProvider;
use crate::{Error, Shipment, ShippingOption};

/// The zones of the database, the current organization's, and of `ShippingConfig`.
#[allow(dead_code, reason = "step 2 builds the driver")]
pub(crate) struct OwnRates;

impl OwnRates {
    pub(crate) async fn new(_app: Container) -> laravel::Result<Self> {
        todo!("step 2")
    }
}

impl RateProvider for OwnRates {
    async fn rates(&self, _shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        todo!("step 2")
    }
}
