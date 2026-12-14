//! The drivers quotes come from: the [`RateProvider`] trait, and the drivers by name, the
//! built-in ones and those `ShippingServiceProvider::extend` names.

pub(crate) mod fake;
pub(crate) mod shippo;

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;

use laravel::container::Container;

use crate::{Error, Shipment, ShippingOption};

/// Anything that prices a shipment: the drivers `rates`, `shippo` and `fake`, and yours. A
/// driver returns its options, in the shipment's subtotal currency, as
/// [`ShippingOption::new`] makes them; the manager gives them ids, adds the markup, applies free
/// shipping, sorts them, caches them, and times the driver out. An error, or no answer within
/// `SHIPPING_TIMEOUT`, counts as the driver failing, and the fallback answers. Name it with
/// `ShippingServiceProvider::new().extend(..)`.
///
/// ```
/// use laravel_shipping_calculator::prelude::*;
///
/// struct Pigeon;
///
/// impl RateProvider for Pigeon {
///     async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
///         let price = Money::of("3.00", shipment.subtotal.currency)?;
///         Ok(vec![ShippingOption::new("Pigeon post", price).carrier("Coo").days(2)])
///     }
/// }
/// ```
pub trait RateProvider: Send + Sync + 'static {
    /// The options for `shipment`, in any order; none when it doesn't ship there.
    ///
    /// # Errors
    ///
    /// Whatever kept it from pricing the shipment, in words that name the provider and never a
    /// secret, such as [`Error::Invalid`] for a shipment it can't take.
    fn rates(
        &self,
        shipment: &Shipment,
    ) -> impl Future<Output = Result<Vec<ShippingOption>, Error>> + Send;
}

type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A [`RateProvider`] behind a pointer, as the manager holds every driver.
pub(crate) trait Provider: Send + Sync {
    fn rates<'a>(
        &'a self,
        shipment: &'a Shipment,
    ) -> BoxFuture<'a, Result<Vec<ShippingOption>, Error>>;
}

impl<P: RateProvider> Provider for P {
    fn rates<'a>(
        &'a self,
        shipment: &'a Shipment,
    ) -> BoxFuture<'a, Result<Vec<ShippingOption>, Error>> {
        Box::pin(RateProvider::rates(self, shipment))
    }
}

/// What makes a driver from the application's container.
pub(crate) type Factory =
    Arc<dyn Fn(Container) -> BoxFuture<'static, laravel::Result<Arc<dyn Provider>>> + Send + Sync>;

/// The factory of `make`, as `ShippingServiceProvider::extend` takes it.
pub(crate) fn factory<P, F, Fut>(make: F) -> Factory
where
    P: RateProvider,
    F: Fn(Container) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<P>> + Send + 'static,
{
    Arc::new(move |app| {
        let made = make(app);
        Box::pin(async move { Ok(Arc::new(made.await?) as Arc<dyn Provider>) })
    })
}

/// The drivers by name, in the container: `rates`, `shippo` and, outside production, `fake`,
/// then the extended ones, which may replace them.
pub(crate) struct Drivers(HashMap<String, Factory>);

impl Drivers {
    /// The drivers, with no `fake` in `production` unless one is extended: it prices every order
    /// 5.00 or 15.00.
    pub(crate) fn new(extended: &[(String, Factory)], production: bool) -> Self {
        let mut drivers = HashMap::from([
            ("rates".to_owned(), factory(crate::rates::OwnRates::new)),
            ("shippo".to_owned(), factory(shippo::Shippo::new)),
        ]);
        if !production {
            drivers.insert("fake".to_owned(), factory(fake::Fake::new));
        }
        drivers.extend(extended.iter().cloned());
        Self(drivers)
    }

    /// Whether a driver is named `name`.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    /// The driver `name`, made from `app`.
    pub(crate) async fn make(
        &self,
        name: &str,
        app: Container,
    ) -> laravel::Result<Arc<dyn Provider>> {
        let factory = self.0.get(name).ok_or_else(|| Error::UnknownDriver {
            name: name.to_owned(),
        })?;
        factory(app).await
    }
}
