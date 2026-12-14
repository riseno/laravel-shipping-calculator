//! The settings: which drivers quote, the fallback, the timeout, the cache, markup, Shippo's key,
//! and the origin and zones set in code.

use std::fmt;

use laravel::config::Section;
use laravel::numeric::Decimal;
use laravel::time::ExactDuration;

use crate::providers::Drivers;
use crate::{Address, Error, PendingZone};

/// The fallback's value that turns it off: a blank variable counts as unset, so it can't be "".
const NO_FALLBACK: &str = "none";

/// The package's settings, read from these variables, then changed in code if the app likes:
///
/// | Variable | Default | What it sets |
/// | --- | --- | --- |
/// | `SHIPPING_DRIVER` | `rates` | The drivers quotes come from, a comma list combined into one list |
/// | `SHIPPING_FALLBACK` | `rates` | The driver that answers when every one above failed; `none` for none |
/// | `SHIPPING_TIMEOUT` | `10` | Seconds each driver gets before it counts as failed: 1 to 60 |
/// | `SHIPPING_CACHE_MINUTES` | `10` | How long live quotes are kept; `0` turns it off; up to 1,440 |
/// | `SHIPPING_MARKUP_PERCENT` | none | Added to every live quote: 0 to 1,000 |
/// | `SHIPPING_MARKUP_AMOUNT` | none | Added after the percent, in the quote's currency: 0 or more |
/// | `SHIPPING_ROUND_TO` | none | Live quotes are rounded up to a multiple of it, such as `0.50` |
/// | `SHIPPO_API_KEY` | none | Shippo's API token; required when a driver is `shippo` |
/// | `SHIPPO_ENDPOINT` | `https://api.goshippo.com` | Shippo's origin, for a proxy or a test |
///
/// Boot refuses a setting out of range, a driver nobody registered, the `fake` driver in
/// production, and a zone `.create()` would refuse. Its `Debug` prints the Shippo key as
/// `[redacted]`.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_shipping_calculator::prelude::*;
///
/// # fn example() {
/// Application::configure().with_config(|config, _env| {
///     let shipping = config.section_mut::<ShippingConfig>();
///     shipping.origin = Some(Address::new("GB").postcode("M1 1AA"));
///     shipping.zones.push(
///         ShippingZone::named("Everywhere")
///             .everywhere()
///             .rate(ShippingRate::flat("Standard", Money::of("9.99", "GBP").expect("a price"))),
///     );
/// });
/// # }
/// ```
#[derive(Clone, Section)]
#[non_exhaustive]
pub struct ShippingConfig {
    /// The drivers quotes come from, combined: `rates`, `shippo`, `fake` outside production, or
    /// your own.
    #[env("SHIPPING_DRIVER", separator = ",", default = vec!["rates".to_owned()])]
    pub drivers: Vec<String>,
    /// The driver that answers when every driver failed; `None`, or `none` in the variable, for
    /// none.
    #[env("SHIPPING_FALLBACK", default = "rates")]
    pub fallback: Option<String>,
    /// How long each driver gets before it counts as failed: 1 to 60 seconds.
    #[env("SHIPPING_TIMEOUT", seconds, default = 10)]
    pub timeout: ExactDuration,
    /// How long a live driver's options are kept in the cache: 0 is not at all, up to a day.
    #[env("SHIPPING_CACHE_MINUTES", minutes, default = 10)]
    pub cache_for: ExactDuration,
    /// The percent added to every live option: 0 to 1,000.
    #[env("SHIPPING_MARKUP_PERCENT")]
    pub markup_percent: Option<Decimal>,
    /// The amount added to every live option after the percent, in its currency: 0 or more.
    #[env("SHIPPING_MARKUP_AMOUNT")]
    pub markup_amount: Option<Decimal>,
    /// Every live option is rounded up to a multiple of it, such as `0.50`.
    #[env("SHIPPING_ROUND_TO")]
    pub round_to: Option<Decimal>,
    /// Shippo's API token. Never in an error, a log line or `Debug`.
    #[env("SHIPPO_API_KEY")]
    pub shippo_key: Option<String>,
    /// Shippo's origin, without a path.
    #[env("SHIPPO_ENDPOINT", default = "https://api.goshippo.com")]
    pub shippo_endpoint: String,
    /// Where a shipment leaves from when it doesn't say: `Shipment::from(..)`'s default.
    pub origin: Option<Address>,
    /// Zones of your own rates set in code, beside the database's, for every organization.
    pub zones: Vec<PendingZone>,
}

impl fmt::Debug for ShippingConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ShippingConfig")
            .field("drivers", &self.drivers)
            .field("fallback", &self.fallback)
            .field("timeout", &self.timeout)
            .field("cache_for", &self.cache_for)
            .field("markup_percent", &self.markup_percent)
            .field("markup_amount", &self.markup_amount)
            .field("round_to", &self.round_to)
            .field(
                "shippo_key",
                &self.shippo_key.as_ref().map(|_| "[redacted]"),
            )
            .field("shippo_endpoint", &self.shippo_endpoint)
            .field("origin", &self.origin)
            .field("zones", &self.zones)
            .finish()
    }
}

impl ShippingConfig {
    /// The settings as the app has them.
    pub(crate) fn current() -> Self {
        laravel::config().section::<Self>().clone()
    }

    /// The fallback driver's name, unless there's none.
    pub(crate) fn fallback_driver(&self) -> Option<&str> {
        self.fallback
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case(NO_FALLBACK))
    }

    /// The settings' error, if one is out of range, names a driver not in `drivers`, or leaves a
    /// driver without what it needs, or a zone is one `.create()` would refuse.
    pub(crate) fn check(&self, drivers: &Drivers) -> Result<(), Error> {
        if self.drivers.is_empty() {
            return Err(Error::config(
                "SHIPPING_DRIVER",
                "is empty: give the drivers quotes come from, such as rates or rates,shippo",
            ));
        }
        let named = self
            .drivers
            .iter()
            .map(String::as_str)
            .chain(self.fallback_driver());
        for name in named.clone() {
            if drivers.contains(name) {
                continue;
            }
            // Only production has no fake.
            if name == "fake" {
                let in_drivers = self.drivers.iter().any(|driver| driver == "fake");
                let setting = if in_drivers {
                    "SHIPPING_DRIVER"
                } else {
                    "SHIPPING_FALLBACK"
                };
                return Err(Error::config(
                    setting,
                    format!(
                        "names fake, which prices every order 5.00 or 15.00: production has none \
                         but one the application extends, so take fake out of {setting}, or set \
                         APP_ENV=local to try it"
                    ),
                ));
            }
            return Err(drivers.unknown(name));
        }
        if named.clone().any(|name| name == "shippo")
            && self
                .shippo_key
                .as_deref()
                .is_none_or(|key| key.trim().is_empty())
        {
            return Err(Error::NotConfigured {
                driver: "shippo".to_owned(),
                variable: "SHIPPO_API_KEY".to_owned(),
            });
        }
        if !(1..=60).contains(&self.timeout.as_secs()) {
            return Err(Error::config(
                "SHIPPING_TIMEOUT",
                format!("is {} seconds: give 1 to 60", self.timeout.as_secs()),
            ));
        }
        if self.cache_for.as_secs() > 1440 * 60 {
            return Err(Error::config(
                "SHIPPING_CACHE_MINUTES",
                format!(
                    "is {} minutes: give 0 to 1440",
                    self.cache_for.as_secs() / 60
                ),
            ));
        }
        let zero = Decimal::from(0);
        if let Some(percent) = &self.markup_percent
            && (*percent < zero || *percent > Decimal::from(1000))
        {
            return Err(Error::config(
                "SHIPPING_MARKUP_PERCENT",
                format!("is {percent}: give 0 to 1000, such as 10 for 10%"),
            ));
        }
        if let Some(amount) = &self.markup_amount
            && *amount < zero
        {
            return Err(Error::config(
                "SHIPPING_MARKUP_AMOUNT",
                format!("is {amount}: give 0 or more, such as 1.50"),
            ));
        }
        if let Some(step) = &self.round_to
            && *step <= zero
        {
            return Err(Error::config(
                "SHIPPING_ROUND_TO",
                format!("is {step}: give an amount over 0, such as 0.50, or leave it unset"),
            ));
        }
        self.zones.iter().try_for_each(PendingZone::check)
    }
}

#[cfg(test)]
mod tests {
    use laravel::config::Env;
    use laravel::time::ToSpan;

    use super::*;
    use crate::common::gbp;
    use crate::{ShippingRate, ShippingZone};

    fn config(vars: &[(&str, &str)]) -> ShippingConfig {
        ShippingConfig::from_env(&Env::from_iter(vars.iter().copied()))
    }

    fn refusal(config: &ShippingConfig) -> String {
        config
            .check(&Drivers::new(&[], true))
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn reads_the_variables_with_their_defaults() {
        let defaults = config(&[]);
        assert_eq!(defaults.drivers, ["rates"]);
        assert_eq!(defaults.fallback_driver(), Some("rates"));
        assert_eq!(
            (defaults.timeout.as_secs(), defaults.cache_for.as_secs()),
            (10, 600)
        );
        assert_eq!(defaults.shippo_endpoint, "https://api.goshippo.com");
        assert!(defaults.check(&Drivers::new(&[], true)).is_ok());

        let set = config(&[
            ("SHIPPING_DRIVER", " rates, shippo ,"),
            ("SHIPPING_FALLBACK", "none"),
            ("SHIPPING_MARKUP_PERCENT", "12.5"),
            ("SHIPPO_API_KEY", "shippo_test_abc"),
        ]);
        assert_eq!(set.drivers, ["rates", "shippo"]);
        assert_eq!(set.fallback_driver(), None);
        assert_eq!(set.markup_percent.unwrap().to_string(), "12.5");
    }

    #[test]
    fn refuses_settings_out_of_range_and_drivers_nobody_registered() {
        let shippo = [("SHIPPO_API_KEY", "shippo_test_abc")];
        for (setting, value) in [
            ("SHIPPING_TIMEOUT", "0"),
            ("SHIPPING_TIMEOUT", "61"),
            ("SHIPPING_CACHE_MINUTES", "1441"),
            ("SHIPPING_MARKUP_PERCENT", "-1"),
            ("SHIPPING_MARKUP_PERCENT", "1001"),
            ("SHIPPING_MARKUP_AMOUNT", "-0.01"),
            ("SHIPPING_ROUND_TO", "0"),
        ] {
            let refused = refusal(&config(&[(setting, value), shippo[0]]));
            assert!(refused.starts_with(setting), "{setting}={value}: {refused}");
        }
        assert!(
            config(&[("SHIPPING_CACHE_MINUTES", "0")])
                .check(&Drivers::new(&[], true))
                .is_ok()
        );

        assert!(
            refusal(&config(&[("SHIPPING_DRIVER", "easypost")])).contains("extend(\"easypost\"")
        );
        assert!(refusal(&config(&[("SHIPPING_FALLBACK", "easypost")])).contains("`easypost`"));
        assert!(
            refusal(&config(&[("SHIPPING_DRIVER", ",")])).starts_with("SHIPPING_DRIVER is empty")
        );
        for shippo in [
            &[("SHIPPING_DRIVER", "shippo")][..],
            &[("SHIPPING_FALLBACK", "shippo"), ("SHIPPO_API_KEY", " ")],
        ] {
            assert!(refusal(&config(shippo)).contains("needs SHIPPO_API_KEY"));
        }
    }

    #[test]
    fn refuses_a_zone_create_would_refuse() {
        let mut shipping = config(&[]);
        shipping
            .zones
            .push(ShippingZone::named("Nowhere").rate(ShippingRate::flat("Standard", gbp("4.99"))));
        assert!(refusal(&shipping).contains("ShippingZone::named(\"Nowhere\")"));
    }

    #[test]
    fn never_shows_the_shippo_key() {
        let mut shipping = config(&[("SHIPPO_API_KEY", "shippo_test_s3cret")]);
        shipping.timeout = 5.seconds().into();
        let shown = format!("{shipping:?}");
        assert!(
            shown.contains(r#"shippo_key: Some("[redacted]")"#),
            "{shown}"
        );
        assert!(!shown.contains("s3cret"));
    }
}
