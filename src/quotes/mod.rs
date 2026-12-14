//! Quotes: the shipment the app asks about, the options the providers price it at, and the
//! settings and manager that ask them.

pub(crate) mod config;
mod manager;
mod option;
mod shipment;
mod units;

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use config::ShippingConfig;
pub use option::ShippingOption;
pub use shipment::{Address, Line, Parcel, Shipment};
pub use units::{Dimensions, IntoDecimal, LengthUnit, MassUnit, Weight};

/// Every option for a shipment, by price, then days (unknown last), and the providers that
/// didn't answer. `options[0]` is the cheapest.
///
/// ```ignore
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example(shipment: Shipment) -> laravel::Result<()> {
/// let quotes = Shipping::quote(&shipment).await?;
/// let cheapest = quotes.cheapest();
/// # Ok(()) }
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Quotes {
    /// The options, by price, then days, then provider, carrier and service.
    pub options: Vec<ShippingOption>,
    /// The drivers that timed out or failed, in the order they're configured. Not serialized:
    /// their reasons are the developer's.
    #[serde(skip)]
    pub failures: Vec<Failure>,
    /// Whether the fallback answered, because every driver failed.
    pub fallback: bool,
}

impl Quotes {
    /// The options, sorted, as the manager returns them.
    #[allow(dead_code, reason = "step 4's manager makes the quotes")]
    pub(crate) fn new(
        mut options: Vec<ShippingOption>,
        failures: Vec<Failure>,
        fallback: bool,
    ) -> Self {
        options.sort_by(|a, b| {
            let key =
                |option: &ShippingOption| (option.price.amount, option.days.is_none(), option.days);
            key(a).cmp(&key(b)).then_with(|| {
                (&a.provider, &a.carrier, &a.service).cmp(&(&b.provider, &b.carrier, &b.service))
            })
        });
        Self {
            options,
            failures,
            fallback,
        }
    }

    /// The cheapest option, if there's one.
    ///
    /// ```
    /// use laravel_shipping_calculator::Quotes;
    ///
    /// assert!(Quotes::default().cheapest().is_none());
    /// ```
    #[must_use]
    pub fn cheapest(&self) -> Option<&ShippingOption> {
        self.options.iter().min_by_key(|option| option.price.amount)
    }

    /// The option of the fewest days, the cheapest of them on a tie; `None` when no option says
    /// how many days it takes.
    ///
    /// ```
    /// use laravel_shipping_calculator::Quotes;
    ///
    /// assert!(Quotes::default().fastest().is_none());
    /// ```
    #[must_use]
    pub fn fastest(&self) -> Option<&ShippingOption> {
        self.options
            .iter()
            .filter(|option| option.days.is_some())
            .min_by_key(|option| (option.days, option.price.amount))
    }

    /// The option of `id`, such as the one a customer chose.
    ///
    /// ```
    /// use laravel_shipping_calculator::Quotes;
    ///
    /// assert!(Quotes::default().find("4f1c..").is_none());
    /// ```
    #[must_use]
    pub fn find(&self, id: &str) -> Option<&ShippingOption> {
        self.options.iter().find(|option| option.id == id)
    }
}

/// A driver that didn't answer: which, and why, in the developer's words. The reason never
/// carries a secret.
///
/// ```ignore
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example(shipment: Shipment) -> laravel::Result<()> {
/// for failure in &Shipping::quote(&shipment).await?.failures {
///     tracing::warn!(provider = failure.provider, "{}", failure.reason);
/// }
/// # Ok(()) }
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Failure {
    /// The driver's name, such as `shippo`.
    pub provider: String,
    /// Why, such as "Shippo answered 401: check SHIPPO_API_KEY".
    pub reason: String,
}

/// The SHA-256 of `bytes`, in lower-case hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

#[cfg(test)]
mod tests {
    use laravel_currency::Money;

    use super::*;

    #[test]
    fn sorts_by_price_then_days_and_finds_the_cheapest_and_fastest() {
        let usd = |amount| Money::of(amount, "USD").unwrap();
        let option = |service: &str, price, days: Option<u32>| {
            let mut option = ShippingOption::new(service, usd(price));
            option.days = days;
            option.id = service.to_owned();
            option
        };
        let quotes = Quotes::new(
            vec![
                option("Express", "15.00", Some(1)),
                option("Unknown", "5.00", None),
                option("Standard", "5.00", Some(5)),
                option("Priority", "9.00", Some(2)),
            ],
            Vec::new(),
            false,
        );
        let services: Vec<_> = quotes
            .options
            .iter()
            .map(|option| option.service.as_str())
            .collect();
        assert_eq!(services, ["Standard", "Unknown", "Priority", "Express"]);
        assert_eq!(quotes.cheapest().unwrap().service, "Standard");
        assert_eq!(quotes.fastest().unwrap().service, "Express");
        assert_eq!(quotes.find("Priority").unwrap().price, usd("9.00"));
        assert!(quotes.find("Overnight").is_none());
    }

    #[test]
    fn hashes_to_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
