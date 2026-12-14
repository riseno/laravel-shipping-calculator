use std::fmt;

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;
use laravel::http::{IntoResponse, Json};

use crate::providers::{Drivers, Factory, factory};
use crate::quotes::ShippingManager;
use crate::{Error, RateProvider, ShippingConfig};

laravel::db::migrations!(pub(crate) fn migrations = "database/migrations");

/// Registers shipping: the `shipping_*` migrations and the drivers, and renders the package's
/// refusals as JSON for a request that expects it. Booting fails, with an error that names what
/// to fix, for a driver nobody registered, a missing `SHIPPO_API_KEY`, the `fake` driver in
/// production, settings out of range, or a config zone `create` would refuse.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_shipping_calculator::prelude::*;
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(ShippingServiceProvider::new());
/// });
/// # let _ = app;
/// ```
#[derive(Clone, Default)]
pub struct ShippingServiceProvider {
    drivers: Vec<(String, Factory)>,
}

impl ShippingServiceProvider {
    /// The provider, with the drivers `rates`, `shippo` and, outside production, `fake`.
    ///
    /// ```
    /// let provider = laravel_shipping_calculator::ShippingServiceProvider::new();
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self {
            drivers: Vec::new(),
        }
    }

    /// Names a driver of yours, for `SHIPPING_DRIVER` and `Shipping::driver(name)`: `make`
    /// builds it from the application's container, once per quote, so it reads its settings
    /// there. A name of a built-in driver replaces it.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// struct Pigeon;
    ///
    /// impl RateProvider for Pigeon {
    ///     async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
    ///         Ok(vec![ShippingOption::new("Pigeon post", Money::of("3.00", shipment.subtotal.currency)?)])
    ///     }
    /// }
    ///
    /// let provider = ShippingServiceProvider::new().extend("pigeon", async |_app| Ok(Pigeon));
    /// ```
    #[must_use]
    pub fn extend<P, F, Fut>(mut self, name: impl Into<String>, make: F) -> Self
    where
        P: RateProvider,
        F: Fn(Container) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<P>> + Send + 'static,
    {
        self.drivers.push((name.into(), factory(make)));
        self
    }
}

impl fmt::Debug for ShippingServiceProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.drivers.iter().map(|(name, _)| name).collect();
        formatter
            .debug_struct("ShippingServiceProvider")
            .field("drivers", &names)
            .finish()
    }
}

impl ServiceProvider for ShippingServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        // A refusal tells a JSON client what it is and why, in plain words, and leaves the
        // developer's message, which names the calls to make, to the log. Of the 5xx, only
        // every provider down is the customer's to retry; the framework logs it at `error`.
        app.errors().render(|refusal: &Error, request, status| {
            if status.is_server_error() && !matches!(refusal, Error::Unavailable { .. }) {
                return None;
            }
            // The message may echo an address the customer typed: no line of theirs in the log.
            let message = refusal.to_string().replace(char::is_control, " ");
            tracing::debug!(error = refusal.code(), "{message}");
            request
                .expects_json()
                .then(|| (status, Json(refusal.body())).into_response())
        });
        let production = app.config().app.env.is_production();
        app.instance(Drivers::new(&self.drivers, production));
        app.singleton(ShippingManager::new);
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        let drivers = app.resolve::<Drivers>().await?;
        app.config().section::<ShippingConfig>().check(&drivers)?;
        Ok(())
    }
}
