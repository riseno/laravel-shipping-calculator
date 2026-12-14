//! `Shipping::fake()` and its assertions: the live drivers answer what a test says, and every
//! quote is recorded.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::providers::RateProvider;
use crate::providers::fake::Fake;
use crate::quotes::ShippingManager;
use crate::{Shipment, Shipping, ShippingOption};

impl Shipping {
    /// Fakes the live drivers for the rest of the test, so none is asked: each answers what
    /// [`respond`](FakeShipping::respond) or [`fail`](FakeShipping::fail) says, else the `fake`
    /// driver's two options. Your own `rates` still answer, and nothing is cached. Every quote
    /// and confirm is recorded for the assertions. A second fake starts a new record.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example(shipment: Shipment) -> laravel::Result<()> {
    /// let shipping = Shipping::fake().await;
    /// let usd = |amount| Money::of(amount, "USD").unwrap();
    /// shipping.respond("shippo", [ShippingOption::new("Ground", usd("7.50")).carrier("UPS").days(3)]);
    /// Shipping::quote(&shipment).await?;
    /// shipping.assert_quoted(|shipment| shipment.destination.country == "GB");
    /// # Ok(()) }
    /// ```
    ///
    /// # Panics
    ///
    /// Outside an application, or in one without the `ShippingServiceProvider`.
    pub async fn fake() -> FakeShipping {
        let manager = ShippingManager::current()
            .await
            .unwrap_or_else(|error| panic!("`Shipping::fake()` {error}"));
        let fake = FakeShipping::default();
        manager.fake(fake.clone());
        fake
    }
}

/// The live drivers' answers in a test, and the shipments quoted, from [`Shipping::fake`].
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example(shipment: Shipment) {
/// let shipping = Shipping::fake().await;
/// shipping.fail("shippo", "Shippo answered 503");
/// let _ = Shipping::quote(&shipment).await;
/// shipping.assert_quoted_times(1);
/// # }
/// ```
#[derive(Clone, Debug, Default)]
pub struct FakeShipping(Arc<Mutex<Faked>>);

#[derive(Debug, Default)]
struct Faked {
    answers: HashMap<String, Result<Vec<ShippingOption>, String>>,
    quoted: Vec<Shipment>,
}

impl FakeShipping {
    /// Driver `driver` answers `options` from now on, priced as they are: markup still applies.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example() {
    /// let usd = |amount| Money::of(amount, "USD").unwrap();
    /// Shipping::fake()
    ///     .await
    ///     .respond("shippo", [ShippingOption::new("Ground", usd("7.50")).carrier("UPS")])
    ///     .respond("pigeon", []);
    /// # }
    /// ```
    pub fn respond(
        &self,
        driver: impl Into<String>,
        options: impl IntoIterator<Item = ShippingOption>,
    ) -> &Self {
        self.faked()
            .answers
            .insert(driver.into(), Ok(options.into_iter().collect()));
        self
    }

    /// Driver `driver` fails with `reason` from now on, as a timeout or a provider's error would.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example() {
    /// Shipping::fake().await.fail("shippo", "Shippo answered 503");
    /// # }
    /// ```
    pub fn fail(&self, driver: impl Into<String>, reason: impl Into<String>) -> &Self {
        self.faked()
            .answers
            .insert(driver.into(), Err(reason.into()));
        self
    }

    /// The shipments quoted or confirmed since the fake, oldest first, as the drivers got them.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example() {
    /// let shipping = Shipping::fake().await;
    /// assert!(shipping.quoted().is_empty());
    /// # }
    /// ```
    #[must_use]
    pub fn quoted(&self) -> Vec<Shipment> {
        self.faked().quoted.clone()
    }

    /// Asserts a shipment `matches` was quoted or confirmed.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example() {
    /// let shipping = Shipping::fake().await;
    /// shipping.assert_quoted(|shipment| shipment.destination.country == "GB");
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When none did, listing those that were.
    #[track_caller]
    pub fn assert_quoted(&self, matches: impl Fn(&Shipment) -> bool) {
        let quoted = self.quoted();
        assert!(
            quoted.iter().any(matches),
            "no shipment quoted matches, of the {} quoted: {quoted:#?}",
            quoted.len()
        );
    }

    /// Asserts `times` shipments were quoted or confirmed.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example() {
    /// Shipping::fake().await.assert_quoted_times(0);
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When another number were, listing them.
    #[track_caller]
    pub fn assert_quoted_times(&self, times: usize) {
        let quoted = self.quoted();
        assert!(
            quoted.len() == times,
            "expected {times} shipments quoted, but {} were: {quoted:#?}",
            quoted.len()
        );
    }

    /// Asserts no shipment was quoted or confirmed.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example() {
    /// Shipping::fake().await.assert_nothing_quoted();
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When one was, listing them.
    #[track_caller]
    pub fn assert_nothing_quoted(&self) {
        self.assert_quoted_times(0);
    }

    pub(crate) fn record(&self, shipment: &Shipment) {
        self.faked().quoted.push(shipment.clone());
    }

    /// Driver `driver`'s answer: the one the test set, else the `fake` driver's.
    pub(crate) async fn answer(
        &self,
        driver: &str,
        shipment: &Shipment,
    ) -> Result<Vec<ShippingOption>, String> {
        let set = self.faked().answers.get(driver).cloned();
        match set {
            Some(answer) => answer,
            None => Fake
                .rates(shipment)
                .await
                .map_err(|error| error.to_string()),
        }
    }

    fn faked(&self) -> MutexGuard<'_, Faked> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
