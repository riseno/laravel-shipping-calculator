//! Step 4: the `fake` driver, two fixed options for local work without a key.

use laravel::container::Container;

use crate::providers::RateProvider;
use crate::{Error, Shipment, ShippingOption};

/// Standard, 5.00 in 5 days, and Express, 15.00 in 1 day, carrier Fake.
#[allow(dead_code, reason = "step 4 builds the driver")]
pub(crate) struct Fake;

impl Fake {
    pub(crate) async fn new(_app: Container) -> laravel::Result<Self> {
        todo!("step 4")
    }
}

impl RateProvider for Fake {
    async fn rates(&self, _shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        todo!("step 4")
    }
}
