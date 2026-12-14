#![doc = include_str!("../README.md")]

mod error;
mod integrations;
mod models;
mod providers;
mod quotes;
mod rates;
mod service_provider;
mod testing;

#[cfg(test)]
extern crate self as laravel_shipping_calculator;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;

pub use error::{Error, ShippingError};
pub use models::*;
pub use providers::RateProvider;
pub use quotes::*;
pub use service_provider::ShippingServiceProvider;
pub use testing::FakeShipping;

/// What most code needs: `use laravel_shipping_calculator::prelude::*;`, with laravel-currency's
/// `Money` and `Currency`, and `ToSpan` for `5.seconds()`, beside the package's own.
pub mod prelude {
    pub use crate::{
        Address, Dimensions, Error, Line, Parcel, Quotes, RateProvider, Shipment, Shipping,
        ShippingConfig, ShippingError, ShippingOption, ShippingRate, ShippingServiceProvider,
        ShippingZone, ShippingZoneArea, Weight,
    };
    pub use laravel::time::ToSpan;
    pub use laravel_currency::{Currency, Money};
}
