//! Step 3: the `shippo` driver, Shippo's live rates for a shipment.

use laravel::container::Container;

use crate::providers::RateProvider;
use crate::{Error, Shipment, ShippingOption};

/// Shippo, with the key and endpoint of `ShippingConfig`.
#[allow(dead_code, reason = "step 3 builds the driver")]
pub(crate) struct Shippo;

impl Shippo {
    pub(crate) async fn new(_app: Container) -> laravel::Result<Self> {
        todo!("step 3")
    }
}

impl RateProvider for Shippo {
    async fn rates(&self, _shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        todo!("step 3")
    }
}
