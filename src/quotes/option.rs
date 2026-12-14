//! One way to ship, as a provider prices it.

use laravel_currency::Money;
use serde::{Deserialize, Serialize};

use super::sha256_hex;

/// One way to ship a shipment: a carrier's service, its price, and how many days it takes. A
/// driver makes them with [`ShippingOption::new`]; the manager gives each its `id` and
/// `provider`. It's `Serialize` and `Deserialize`, so the one a customer chose can come back
/// from a form.
///
/// ```
/// use laravel_shipping_calculator::prelude::*;
///
/// let ground = ShippingOption::new("Ground", Money::of("7.50", "USD")?).carrier("UPS").code("ups_ground").days(3);
/// assert_eq!(ground.days, Some(3));
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ShippingOption {
    /// An opaque id, the same for the same shipment, provider and service: what a form sends
    /// back, and what `Shipping::confirm` looks for. Empty until the manager sets it.
    pub id: String,
    /// The driver that priced it: `rates`, `shippo`, `fake` or yours.
    pub provider: String,
    /// Who carries it, such as `USPS`; `None` for a rate of the merchant's with no carrier.
    pub carrier: Option<String>,
    /// The service, as the customer sees it, such as `Priority Mail`.
    pub service: String,
    /// The provider's code for the service, such as Shippo's `usps_priority`.
    pub code: Option<String>,
    /// What it costs, in the subtotal's currency.
    pub price: Money,
    /// The days it's estimated to take, if the provider says.
    pub days: Option<u32>,
}

impl ShippingOption {
    /// The service `service` at `price`, for a driver to return.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let standard = ShippingOption::new("Standard", Money::of("4.99", "GBP")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn new(service: impl Into<String>, price: Money) -> Self {
        Self {
            id: String::new(),
            provider: String::new(),
            carrier: None,
            service: service.into(),
            code: None,
            price,
            days: None,
        }
    }

    /// Who carries it.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let option = ShippingOption::new("Ground", Money::of("7.50", "USD")?).carrier("UPS");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn carrier(mut self, carrier: impl Into<String>) -> Self {
        self.carrier = Some(carrier.into());
        self
    }

    /// The provider's code for the service. The `id` is made from it when there is one, so a
    /// renamed service keeps its id.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let option = ShippingOption::new("Priority Mail", Money::of("9.10", "USD")?).code("usps_priority");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// The days it's estimated to take.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let option = ShippingOption::new("Express", Money::of("15.00", "USD")?).days(1);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub const fn days(mut self, days: u32) -> Self {
        self.days = Some(days);
        self
    }

    /// Sets `provider`, and an `id` from the shipment's `fingerprint`, the provider, the carrier
    /// and the code (else the service): not the price, so a confirm tells a new price from a
    /// gone option.
    #[allow(dead_code, reason = "step 4's manager identifies each option")]
    pub(crate) fn identify(&mut self, provider: &str, fingerprint: &str) {
        provider.clone_into(&mut self.provider);
        let service = self.code.as_deref().unwrap_or(&self.service);
        let carrier = self.carrier.as_deref().unwrap_or_default();
        let named = [fingerprint, provider, carrier, service].join("\n");
        self.id = sha256_hex(named.as_bytes())[..32].to_owned();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_an_option_by_what_it_is_not_its_price() {
        let usd = |amount| Money::of(amount, "USD").unwrap();
        let ups = |price| ShippingOption::new("Ground", usd(price)).carrier("UPS");
        let identified = |mut option: ShippingOption, provider, fingerprint| {
            option.identify(provider, fingerprint);
            option
        };
        let ground = identified(ups("7.50"), "shippo", "abc");
        assert_eq!((ground.provider.as_str(), ground.id.len()), ("shippo", 32));

        let dearer = identified(ups("8.00"), "shippo", "abc");
        assert_eq!(dearer.id, ground.id, "a new price keeps the id");
        for other in [
            identified(
                ShippingOption::new("Ground", usd("7.50")).carrier("FedEx"),
                "shippo",
                "abc",
            ),
            identified(ups("7.50"), "rates", "abc"),
            identified(ups("7.50"), "shippo", "abd"),
            identified(ups("7.50").code("ups_ground"), "shippo", "abc"),
        ] {
            assert_ne!(other.id, ground.id);
        }
    }
}
