//! The manager: [`Shipping::quote`] asks the drivers `SHIPPING_DRIVER` names, [`Shipping::driver`]
//! one of them, and [`Shipping::confirm`] checks the option a customer chose.

use std::convert::Infallible;
use std::sync::{Arc, Mutex, PoisonError};

use laravel::cache::{self, LockTimeout};
use laravel::container::{Container, Inject};
use laravel::task;
use laravel::time::ExactDuration;
use laravel_currency::{ExactMoney, Money, Rounding};

use super::{Failure, Quotes};
use crate::integrations::organization::current_organization;
use crate::providers::Drivers;
use crate::testing::FakeShipping;
use crate::{Error, Shipment, ShippingConfig, ShippingOption};

/// The driver of the merchant's own rates, which are their prices already: no cache, markup or
/// fake.
const OWN_RATES: &str = "rates";

/// Shipping quotes, as Laravel's managers have them: [`quote`](Self::quote) asks every driver
/// `SHIPPING_DRIVER` names at once and combines their options, [`driver`](Self::driver) asks one,
/// and [`confirm`](Self::confirm) checks the option a customer chose before the order is placed.
/// It works in an application that registers the `ShippingServiceProvider`.
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example() -> laravel::Result<()> {
/// let shipment = Shipment::to(Address::new("GB").postcode("SW1A 1AA"), Money::of("42.00", "GBP")?);
/// let quotes = Shipping::quote(&shipment).await?;
/// let option = Shipping::confirm(&shipment, &quotes.options[0]).await?;
/// # Ok(()) }
/// ```
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct Shipping;

impl Shipping {
    /// The options for `shipment` from every driver `SHIPPING_DRIVER` names, asked at once,
    /// each within `SHIPPING_TIMEOUT`, and combined into one list by price. The shipment leaves
    /// from `ShippingConfig::origin` unless it says. A driver that fails or times out is in
    /// `quotes.failures`, and the others still count; when none answered with an option, the
    /// `SHIPPING_FALLBACK` driver answers and `quotes.fallback` is `true`.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example(shipment: Shipment) -> laravel::Result<()> {
    /// let quotes = Shipping::quote(&shipment).await?;
    /// let cheapest = quotes.cheapest();
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`Error::Invalid`] for a shipment no quote can take, before any driver is asked;
    /// - [`Error::NoOptions`] when every driver answered and none had an option for it;
    /// - [`Error::Unavailable`], naming the first driver that failed, when no driver answered
    ///   with an option and the fallback failed too, had none, or isn't set;
    /// - [`Error::Config`] in an application without the `ShippingServiceProvider`.
    ///
    /// # Panics
    ///
    /// Outside an application.
    pub async fn quote(shipment: &Shipment) -> laravel::Result<Quotes> {
        let asking = &Asking::new(shipment).await?;
        let drivers = &asking.settings.drivers;
        let (options, failures) = asking.drivers().await;
        if !options.is_empty() {
            return Ok(Quotes::new(options, failures, false));
        }
        let Some(first) = failures.first() else {
            return Err(asking.no_options().into());
        };
        // A fallback with nothing to offer leaves the failure standing: the driver that failed
        // might ship there, so "we don't ship to this address" would be a guess.
        let fallback = match asking.settings.fallback_driver() {
            None => "SHIPPING_FALLBACK is none: set it to rates for your own rates to answer when a provider is down".to_owned(),
            Some(fallback) => {
                // Asked with the drivers already, it had nothing or failed.
                let failed = if drivers.iter().any(|name| name == fallback) {
                    failures.iter().any(|failure| failure.provider == fallback)
                } else {
                    match asking.ask(fallback).await {
                        Ok(options) if !options.is_empty() => {
                            return Ok(Quotes::new(options, failures, true));
                        }
                        answer => answer.is_err(),
                    }
                };
                if failed {
                    format!("{fallback}, the fallback, failed too")
                } else {
                    let country = &asking.shipment.destination.country;
                    format!("{fallback}, the fallback, had nothing for {country}")
                }
            }
        };
        Err(Error::Unavailable {
            provider: first.provider.clone(),
            reason: format!("{}; {fallback}", first.reason),
        }
        .into())
    }

    /// The driver `name` alone, such as `shippo`, to quote or confirm with: `rates`, `shippo`,
    /// `fake` outside production, or one `ShippingServiceProvider::extend` named. It needn't be in
    /// `SHIPPING_DRIVER`.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example(shipment: Shipment) -> laravel::Result<()> {
    /// let quotes = Shipping::driver("shippo").quote(&shipment).await?;
    /// # Ok(()) }
    /// ```
    #[must_use]
    pub fn driver(name: impl Into<String>) -> Driver {
        Driver { name: name.into() }
    }

    /// The option `chosen` as its provider prices it now, for the order to record: the customer
    /// chose it from a quote, and it may have come back from a browser. It asks `chosen.provider`
    /// alone, which must be a driver `SHIPPING_DRIVER` names, or `SHIPPING_FALLBACK`'s while those
    /// drivers have no option and one fails, as a quote would offer it. The cache answers when it
    /// can. There's no fallback in a confirm.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example(shipment: Shipment, chosen: ShippingOption) -> laravel::Result<()> {
    /// let option = Shipping::confirm(&shipment, &chosen).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`Error::PriceChanged`] when the option costs another price now, with both prices;
    /// - [`Error::OptionGone`] when the provider doesn't offer it any more, `chosen.provider`
    ///   isn't one of the configured drivers, or it's the fallback and the drivers answer again;
    /// - [`Error::Unavailable`] when the provider fails;
    /// - [`Error::Invalid`] for a shipment no quote can take;
    /// - [`Error::Config`] in an application without the `ShippingServiceProvider`.
    ///
    /// # Panics
    ///
    /// Outside an application.
    pub async fn confirm(
        shipment: &Shipment,
        chosen: &ShippingOption,
    ) -> laravel::Result<ShippingOption> {
        let asking = Asking::new(shipment).await?;
        let settings = &asking.settings;
        // The provider came back from the browser: only a configured one may price the order,
        // and the fallback only while a quote would offer it, the drivers having none.
        if !settings.drivers.contains(&chosen.provider) {
            let standing_in = settings.fallback_driver() == Some(chosen.provider.as_str()) && {
                let (options, failures) = asking.drivers().await;
                options.is_empty() && !failures.is_empty()
            };
            if !standing_in {
                return Err(gone(chosen).into());
            }
        }
        asking.confirm(&chosen.provider, chosen).await
    }
}

/// One driver by name, from [`Shipping::driver`]. It answers alone: there's no fallback when a
/// driver is named.
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example(shipment: Shipment) -> laravel::Result<()> {
/// let shippo = Shipping::driver("shippo");
/// let quotes = shippo.quote(&shipment).await?;
/// let option = shippo.confirm(&shipment, &quotes.options[0]).await?;
/// # Ok(()) }
/// ```
#[derive(Clone, Debug)]
pub struct Driver {
    name: String,
}

impl Driver {
    /// The driver's options for `shipment`, sorted, as [`Shipping::quote`] makes them, within
    /// `SHIPPING_TIMEOUT`. No fallback answers when a driver is named: its failure is the
    /// error, `quotes.failures` is empty and `quotes.fallback` is `false`.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example(shipment: Shipment) -> laravel::Result<()> {
    /// let quotes = Shipping::driver("shippo").quote(&shipment).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`Error::Unavailable`] when the driver fails or times out;
    /// - [`Error::NoOptions`] when it has no option for the shipment;
    /// - [`Error::UnknownDriver`] when no driver is registered by the name;
    /// - [`Error::Invalid`] for a shipment no quote can take;
    /// - [`Error::Config`] in an application without the `ShippingServiceProvider`.
    ///
    /// # Panics
    ///
    /// Outside an application.
    pub async fn quote(&self, shipment: &Shipment) -> laravel::Result<Quotes> {
        let asking = Asking::new(shipment).await?;
        let options = asking.only(&self.name).await?;
        if options.is_empty() {
            return Err(asking.no_options().into());
        }
        Ok(Quotes::new(options, Vec::new(), false))
    }

    /// The option `chosen` as this driver prices it now, as [`Shipping::confirm`] checks it.
    ///
    /// ```no_run
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// # async fn example(shipment: Shipment, chosen: ShippingOption) -> laravel::Result<()> {
    /// let option = Shipping::driver("shippo").confirm(&shipment, &chosen).await?;
    /// # Ok(()) }
    /// ```
    ///
    /// # Errors
    ///
    /// - [`Error::PriceChanged`] when the option costs another price now, with both prices;
    /// - [`Error::OptionGone`] when the driver doesn't offer it any more;
    /// - [`Error::Unavailable`] when the driver fails;
    /// - [`Error::UnknownDriver`] when no driver is registered by the name;
    /// - [`Error::Invalid`] for a shipment no quote can take;
    /// - [`Error::Config`] in an application without the `ShippingServiceProvider`.
    ///
    /// # Panics
    ///
    /// Outside an application.
    pub async fn confirm(
        &self,
        shipment: &Shipment,
        chosen: &ShippingOption,
    ) -> laravel::Result<ShippingOption> {
        Asking::new(shipment)
            .await?
            .confirm(&self.name, chosen)
            .await
    }
}

/// The drivers and the fake a test turned on, a singleton, so each application has its own.
pub(crate) struct ShippingManager {
    app: Container,
    drivers: Arc<Drivers>,
    faked: Mutex<Option<FakeShipping>>,
}

impl ShippingManager {
    pub(crate) async fn new(app: Container) -> laravel::Result<Self> {
        let drivers = app.resolve::<Drivers>().await?;
        Ok(Self {
            app,
            drivers,
            faked: Mutex::default(),
        })
    }

    /// The application's manager.
    pub(crate) async fn current() -> laravel::Result<Inject<Self>> {
        // Only the provider registers it, and the drivers it needs, so it's the provider missing.
        laravel::resolve::<Self>().await.map_err(|_| {
            Error::config(
                "ShippingServiceProvider",
                "isn't registered: add providers.add(ShippingServiceProvider::new()) to the application",
            )
            .into()
        })
    }

    /// Fake the live drivers with `fake`, in place of the fake before.
    pub(crate) fn fake(&self, fake: FakeShipping) {
        *self.faked.lock().unwrap_or_else(PoisonError::into_inner) = Some(fake);
    }

    fn faked(&self) -> Option<FakeShipping> {
        self.faked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// One quote or confirm: the settings, the shipment as the drivers get it, and its fingerprint.
struct Asking {
    manager: Inject<ShippingManager>,
    faked: Option<FakeShipping>,
    settings: ShippingConfig,
    shipment: Shipment,
    fingerprint: String,
    /// Why a driver had no option, when it said.
    why_none: Mutex<Option<String>>,
}

impl Asking {
    /// `shipment` ready to ask about: from the configured origin unless it says, its countries
    /// and postcodes in one spelling, checked, and recorded by the fake.
    async fn new(shipment: &Shipment) -> laravel::Result<Self> {
        // First, as the settings are the provider's too.
        let manager = ShippingManager::current().await?;
        let settings = ShippingConfig::current();
        let mut shipment = shipment.clone();
        if shipment.origin.is_none() {
            shipment.origin.clone_from(&settings.origin);
        }
        // As `Address::new` does, for an address deserialized or changed since.
        for address in std::iter::once(&mut shipment.destination).chain(&mut shipment.origin) {
            address.country = address.country.trim().to_ascii_uppercase();
            // However it's typed, a postcode is one shipment's: the same ids, and one cache entry.
            address.postcode = match address.postcode_parts() {
                Some((outward, inward)) => Some(format!("{outward} {inward}")),
                None => address.postcode.as_deref().map(|postcode| {
                    let words: Vec<_> = postcode.split_whitespace().collect();
                    words.join(" ").to_ascii_uppercase()
                }),
            };
        }
        shipment.check()?;
        let faked = manager.faked();
        if let Some(fake) = &faked {
            fake.record(&shipment);
        }
        Ok(Self {
            fingerprint: shipment.fingerprint(current_organization()),
            manager,
            faked,
            settings,
            shipment,
            why_none: Mutex::default(),
        })
    }

    /// The options of `SHIPPING_DRIVER`'s drivers, asked together, and the failures.
    async fn drivers(&self) -> (Vec<ShippingOption>, Vec<Failure>) {
        let drivers = &self.settings.drivers;
        let Ok(answers) = task::map(drivers, drivers.len().max(1), |name| async move {
            Ok::<_, Infallible>(self.ask(name).await)
        })
        .await;
        let (mut options, mut failures) = (Vec::new(), Vec::new());
        for answer in answers {
            match answer {
                Ok(answered) => options.extend(answered),
                Err(failure) => failures.push(failure),
            }
        }
        (options, failures)
    }

    /// Driver `name`'s options, identified, marked up when it's live, and free when the shipment
    /// ships free; or why it failed, logged.
    async fn ask(&self, name: &str) -> Result<Vec<ShippingOption>, Failure> {
        let live = name != OWN_RATES;
        let answer = match &self.faked {
            Some(fake) if live => fake.answer(name, &self.shipment).await,
            _ if live && !self.settings.cache_for.is_zero() => match self.cached(name).await {
                Some(answer) => answer,
                None => {
                    // The request that asked the driver logs its failure.
                    let timeout = self.settings.timeout;
                    tracing::debug!(provider = name, "waited {timeout} for {name}'s quotes");
                    return Err(Failure {
                        provider: name.to_owned(),
                        reason: too_slow(timeout),
                    });
                }
            },
            _ => self.rates(name).await,
        };
        let currency = self.shipment.subtotal.currency;
        let priced = answer.and_then(|mut options| {
            for option in &mut options {
                option.identify(name, &self.fingerprint);
                // The order adds the price as it is: never under 0, nor in another currency.
                let (service, price) = (&option.service, option.price);
                if price.amount < 0 {
                    return Err(format!("it priced {service} at {price}, under 0"));
                }
                if price.currency != currency {
                    return Err(format!(
                        "it priced {service} in {}, and the order is in {currency}",
                        price.currency
                    ));
                }
                if live {
                    option.price = mark_up(&self.settings, option.price)
                        .map_err(|error| format!("its price couldn't be marked up: {error}"))?;
                }
                // Free shipping zeroes every option, own rates and live ones alike.
                if self.shipment.free_shipping {
                    option.price.amount = 0;
                }
            }
            // A driver may offer a service twice, such as Shippo with two accounts at a carrier:
            // the cheaper stays, so a confirm finds the price the quote showed.
            options.sort_by(|a, b| a.id.cmp(&b.id).then(a.price.amount.cmp(&b.price.amount)));
            options.dedup_by(|later, kept| later.id == kept.id);
            Ok(options)
        });
        priced.map_err(|reason| {
            // The reason may echo an address the customer typed: no line of theirs in the log.
            let logged = reason.replace(char::is_control, " ");
            tracing::warn!(
                provider = name,
                "{name} couldn't quote the shipment ({logged})"
            );
            Failure {
                provider: name.to_owned(),
                reason,
            }
        })
    }

    /// Driver `name`'s answer from the cache, else from the driver, then kept for `cache_for`.
    /// One request asks the driver at a time, and the others wait for its answer in the cache:
    /// none when it hasn't answered within the timeout. A failure isn't kept, and a cache that
    /// fails only costs the driver a call.
    async fn cached(&self, name: &str) -> Option<Result<Vec<ShippingOption>, String>> {
        // The fingerprint leaves out the subtotal, and a driver prices in its currency.
        let currency = self.shipment.subtotal.currency;
        let key = format!("shipping:quotes:{name}:{currency}:{}", self.fingerprint);
        if let Some(options) = remembered(name, &key).await {
            return Some(Ok(options));
        }
        let timeout = self.settings.timeout;
        let locked = match cache::lock(&format!("{key}:lock"), timeout) {
            Ok(lock) => {
                lock.block(timeout)
                    .get(async || Ok(self.remember(name, &key).await))
                    .await
            }
            Err(error) => Err(error),
        };
        match locked {
            Ok(answer) => Some(answer),
            // Another request asked for as long as a driver may take, and it hasn't answered.
            Err(error) if error.is::<LockTimeout>() => None,
            Err(error) => {
                tracing::warn!(
                    provider = name,
                    "couldn't lock {name}'s cached quotes: {error}"
                );
                Some(self.remember(name, &key).await)
            }
        }
    }

    /// The answer under `key`, else driver `name`'s, kept there.
    async fn remember(&self, name: &str, key: &str) -> Result<Vec<ShippingOption>, String> {
        if let Some(options) = remembered(name, key).await {
            return Ok(options);
        }
        let options = self.rates(name).await?;
        if let Err(error) = cache::put(key, &options, self.settings.cache_for).await {
            tracing::warn!(provider = name, "couldn't cache {name}'s quotes: {error}");
        }
        Ok(options)
    }

    /// Driver `name`'s answer, made and asked within the timeout.
    async fn rates(&self, name: &str) -> Result<Vec<ShippingOption>, String> {
        let manager = &self.manager;
        let asked = task::timeout(self.settings.timeout, async {
            let driver = manager.drivers.make(name, manager.app.clone()).await?;
            Ok::<_, laravel::Error>(driver.rates(&self.shipment).await?)
        })
        .await;
        match asked {
            Ok(Ok(options)) => Ok(options),
            // A driver's own `Unavailable` gives its reason, which the manager's wraps again.
            Ok(Err(error)) => Err(match Error::from_laravel(&error) {
                Some(Error::Unavailable { reason, .. }) => reason.clone(),
                Some(Error::NoOptions { reason, .. }) => {
                    let mut why = self.why_none.lock().unwrap_or_else(PoisonError::into_inner);
                    why.get_or_insert_with(|| reason.clone());
                    return Ok(Vec::new());
                }
                _ => error.to_string(),
            }),
            Err(_) => Err(too_slow(self.settings.timeout)),
        }
    }

    /// Driver `name`'s options, with no fallback.
    async fn only(&self, name: &str) -> laravel::Result<Vec<ShippingOption>> {
        if !self.manager.drivers.contains(name) {
            return Err(self.manager.drivers.unknown(name).into());
        }
        self.ask(name).await.map_err(|failure| {
            Error::Unavailable {
                provider: failure.provider,
                reason: failure.reason,
            }
            .into()
        })
    }

    /// The option of `chosen.id` from driver `name`, at the price `chosen` has.
    async fn confirm(
        &self,
        name: &str,
        chosen: &ShippingOption,
    ) -> laravel::Result<ShippingOption> {
        let fresh = self
            .only(name)
            .await?
            .into_iter()
            .find(|option| option.id == chosen.id)
            .ok_or_else(|| gone(chosen))?;
        if fresh.price != chosen.price {
            return Err(Error::PriceChanged {
                option: fresh.service,
                was: chosen.price,
                now: fresh.price,
            }
            .into());
        }
        Ok(fresh)
    }

    fn no_options(&self) -> Error {
        let country = &self.shipment.destination.country;
        let why = self
            .why_none
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let reason = why.unwrap_or_else(|| match country.as_str() {
            "UK" => "the United Kingdom's ISO 3166-1 code is GB, not UK".to_owned(),
            _ => format!("add a zone that covers {country} with ShippingZone::named(..), or check what the providers in SHIPPING_DRIVER offer"),
        });
        Error::NoOptions {
            country: country.clone(),
            reason,
        }
    }
}

/// The answer kept under `key`, if there's one; a cache that fails is logged.
async fn remembered(name: &str, key: &str) -> Option<Vec<ShippingOption>> {
    cache::get(key)
        .await
        .inspect_err(|error| {
            tracing::warn!(
                provider = name,
                "couldn't read {name}'s cached quotes: {error}"
            );
        })
        .ok()
        .flatten()
}

fn too_slow(timeout: ExactDuration) -> String {
    format!("it didn't answer within {timeout}: raise SHIPPING_TIMEOUT if it's often this slow")
}

fn gone(chosen: &ShippingOption) -> Error {
    Error::OptionGone {
        option: chosen.service.clone(),
    }
}

/// `price` marked up: the percent, rounded up to the minor unit, then the amount, then rounded
/// up to a multiple of `round_to`.
fn mark_up(settings: &ShippingConfig, mut price: Money) -> Result<Money, laravel_currency::Error> {
    let currency = price.currency;
    if let Some(percent) = &settings.markup_percent {
        price = price
            .exact()
            .multiply(percent)
            .divide(100)
            .add(price)
            .round(Rounding::Up)?;
    }
    if let Some(amount) = &settings.markup_amount {
        price = price
            .exact()
            .add(ExactMoney::of(amount, currency)?)
            .round(Rounding::Up)?;
    }
    if let Some(step) = &settings.round_to {
        // Boot refuses a step of 0 or under, so it's at least one minor unit.
        let step = ExactMoney::of(step, currency)?.round(Rounding::Up)?.amount;
        let over = price.amount.rem_euclid(step);
        if over > 0 {
            price = price.add(Money::of_minor(step - over, currency)?)?;
        }
    }
    Ok(price)
}

#[cfg(test)]
mod tests {
    use laravel::config::Env;
    use laravel::testing::prelude::*;

    use super::*;
    use crate::common::{Logs, cluster_with, error, gbp};
    use crate::{Address, ShippingServiceProvider};

    #[tokio::test]
    async fn a_quote_waiting_on_another_servers_lock_gives_up_at_the_timeout() {
        let (logs, _capturing) = Logs::capture();
        let env = [("SHIPPING_DRIVER", "fake"), ("SHIPPING_TIMEOUT", "1")];
        let cluster = cluster_with(1, &env, ShippingServiceProvider::new()).await;
        cluster
            .on(0, async || {
                let shipment = Shipment::to(Address::new("GB"), gbp("42.00"));
                // Another server is asking the driver, and never answers.
                let key = format!("shipping:quotes:fake:GBP:{}:lock", shipment.fingerprint(0));
                let held = cache::lock(&key, 1.minutes()).unwrap();
                assert!(held.acquire().await.unwrap());

                let refused = Shipping::driver("fake").quote(&shipment).await.unwrap_err();
                assert_eq!(
                    error(&refused),
                    Error::Unavailable {
                        provider: "fake".into(),
                        reason: too_slow(ShippingConfig::current().timeout),
                    }
                );
                held.release().await.unwrap();
                assert!(Shipping::driver("fake").quote(&shipment).await.is_ok());
            })
            .await;
        let logged = logs.text();
        assert!(
            logged.contains("level=DEBUG message=waited 1s for fake's quotes"),
            "{logged}"
        );
        assert!(
            !logged.contains("level=WARN"),
            "the server that asked logs the failure: {logged}"
        );
    }

    #[test]
    fn marks_up_by_the_percent_then_the_amount_then_rounds_up_to_the_step() {
        let settings =
            |vars: &[(&str, &str)]| ShippingConfig::from_env(&Env::from_iter(vars.iter().copied()));
        let marked = |vars: &[(&str, &str)], price| {
            mark_up(&settings(vars), gbp(price)).unwrap().to_string()
        };
        assert_eq!(marked(&[], "4.99"), "4.99 GBP");
        assert_eq!(
            marked(&[("SHIPPING_MARKUP_PERCENT", "10")], "4.99"),
            "5.49 GBP",
            "5.489 rounds up"
        );
        assert_eq!(
            marked(&[("SHIPPING_MARKUP_AMOUNT", "1.50")], "4.99"),
            "6.49 GBP"
        );
        assert_eq!(marked(&[("SHIPPING_ROUND_TO", "0.50")], "4.99"), "5.00 GBP");
        assert_eq!(marked(&[("SHIPPING_ROUND_TO", "0.50")], "5.00"), "5.00 GBP");
        let all = [
            ("SHIPPING_MARKUP_PERCENT", "10"),
            ("SHIPPING_MARKUP_AMOUNT", "1"),
            ("SHIPPING_ROUND_TO", "0.25"),
        ];
        assert_eq!(
            marked(&all, "4.99"),
            "6.50 GBP",
            "5.49, then 6.49, then 6.50"
        );
    }
}
