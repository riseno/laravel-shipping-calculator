//! The `fake` driver: two fixed options, for local work without a provider's key.

use laravel::container::Container;
use laravel_currency::Money;

use crate::providers::RateProvider;
use crate::{Error, Shipment, ShippingOption};

/// Standard, 5.00 in 5 days, and Express, 15.00 in 1 day, carrier Fake, in the subtotal's
/// currency.
pub(crate) struct Fake;

impl Fake {
    pub(crate) async fn new(_app: Container) -> laravel::Result<Self> {
        Ok(Self)
    }
}

impl RateProvider for Fake {
    async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        let currency = shipment.subtotal.currency;
        Ok(vec![
            ShippingOption::new("Standard", Money::of(5, currency)?)
                .carrier("Fake")
                .days(5),
            ShippingOption::new("Express", Money::of(15, currency)?)
                .carrier("Fake")
                .days(1),
        ])
    }
}
