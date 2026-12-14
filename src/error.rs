use laravel::errors::Status;
use laravel_currency::Money;
use serde::Serialize;
use serde_json::{Value, json};

/// Why a shipment couldn't be quoted, an option confirmed, or a zone saved. Its `Display` is for
/// the developer, and says what to do next in code; [`message`](Self::message) is for the
/// customer, in plain words; [`code`](Self::code) names it for a client.
///
/// The package's async calls return a `laravel::Error` that carries it. Returned from a handler
/// with `?`, a shipment the package can't quote answers `422`, a chosen option that changed
/// `409`, every provider down `503`, and a setting that's wrong `500`. A request that expects
/// JSON, refused with a 4xx or a `503`, gets `{"message": .., "error": .., ..}`: the plain
/// message, the code, and the error's fields, even with `APP_DEBUG` off; the developer's message
/// is logged at `debug`, and a 503's at `error` too. [`ShippingError`] checks which it is, and
/// [`Error::from_laravel`] gets it back to match on its fields:
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example(shipment: Shipment) -> laravel::Result<()> {
/// match Shipping::quote(&shipment).await {
///     Ok(quotes) => { /* show quotes.options */ }
///     Err(error) if error.is_no_options() => { /* say you don't ship there */ }
///     Err(error) => return Err(error),
/// }
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Status, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Error {
    /// No provider answered, and no fallback did either: `provider` is the first that failed,
    /// and `reason` says why, in the developer's words, then, for a quote, what the fallback did.
    /// It never carries a secret, and a JSON client gets neither.
    #[error("{provider} couldn't quote the shipment ({reason})")]
    #[status(503)]
    Unavailable {
        #[serde(skip)]
        provider: String,
        #[serde(skip)]
        reason: String,
    },

    /// Every provider answered, and none had an option for the shipment to `country`: `reason`
    /// says why, or what to add, in the developer's words.
    #[error("No shipping option covers the shipment to {country}: {reason}")]
    #[status(422)]
    NoOptions {
        country: String,
        #[serde(skip)]
        reason: String,
    },

    /// The chosen option `option` (its service) costs `now`, not the `was` the customer saw.
    #[error(
        "The price of {option} changed from {was} to {now} since it was quoted: show the customer the new price, and confirm the option Shipping::confirm(..) returned"
    )]
    #[status(409)]
    PriceChanged {
        option: String,
        was: Money,
        now: Money,
    },

    /// The provider doesn't offer the chosen option `option` (its service) for the shipment any
    /// more.
    #[error(
        "{option} is no longer offered for the shipment: quote it again with Shipping::quote(..), and let the customer choose"
    )]
    #[status(409)]
    OptionGone { option: String },

    /// No driver is registered as `name`: `advice` names the one it's closest to, else the
    /// drivers there are, and how to register it.
    #[error("No shipping driver is named `{name}`: {advice}")]
    #[status(500)]
    UnknownDriver {
        name: String,
        #[serde(skip)]
        advice: String,
    },

    /// The driver `driver` needs the setting `variable`, which isn't set.
    #[error(
        "The {driver} driver needs {variable}: set it in .env, or take {driver} out of SHIPPING_DRIVER and SHIPPING_FALLBACK"
    )]
    #[status(500)]
    NotConfigured { driver: String, variable: String },

    /// An argument isn't one the call can take. `reason` says what to fix in a customer's words,
    /// such as "The country must be a two-letter code, such as GB.", and is the `message` a JSON
    /// client gets; `message` says it for the developer, naming the call.
    ///
    /// ```
    /// use laravel_shipping_calculator::Error;
    ///
    /// let error = Error::Invalid {
    ///     reason: "The country must be a two-letter code, such as GB.".into(),
    ///     message: "Address::new(\"GBR\") isn't a country code: give ISO 3166-1's two letters, such as GB".into(),
    /// };
    /// assert_eq!(error.message(), "The country must be a two-letter code, such as GB.");
    /// ```
    #[error("{message}")]
    #[status(422)]
    Invalid {
        #[serde(skip)]
        reason: String,
        message: String,
    },

    /// A setting isn't one the package can work with, as `message` says.
    #[error("{setting} {message}")]
    #[status(500)]
    Config { setting: String, message: String },

    /// Money was refused by laravel-currency, as its message says.
    #[error(transparent)]
    #[status(422)]
    #[serde(skip)]
    Money(#[from] laravel_currency::Error),
}

impl Error {
    /// The error of a setting that's wrong, as `message` says.
    pub(crate) fn config(setting: &str, message: impl Into<String>) -> Self {
        Self::Config {
            setting: setting.to_owned(),
            message: message.into(),
        }
    }

    /// The error of an argument that's wrong: `reason` for the customer, `message` for the
    /// developer.
    pub(crate) fn invalid(reason: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Invalid {
            reason: reason.into(),
            message: message.into(),
        }
    }

    /// What to tell the customer, in plain words, unlike the developer's `Display`. It's the
    /// `message` a JSON client gets.
    ///
    /// ```
    /// use laravel_shipping_calculator::Error;
    ///
    /// let gone = Error::OptionGone { option: "Express".into() };
    /// assert_eq!(gone.message(), "That shipping option is no longer available. Please choose another.");
    /// assert!(gone.to_string().contains("Shipping::quote"));
    /// ```
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Unavailable { .. } => {
                "Shipping can't be worked out right now. Please try again in a few minutes."
                    .to_owned()
            }
            Self::NoOptions { .. } => "We don't ship to this address.".to_owned(),
            Self::PriceChanged { option, was, now } => format!(
                "The price of {option} changed from {} to {}. Please check and confirm.",
                was.format(),
                now.format()
            ),
            Self::OptionGone { .. } => {
                "That shipping option is no longer available. Please choose another.".to_owned()
            }
            Self::UnknownDriver { .. } | Self::NotConfigured { .. } | Self::Config { .. } => {
                "Shipping isn't set up yet.".to_owned()
            }
            Self::Invalid { reason, .. } => reason.clone(),
            Self::Money(error) => error.to_string(),
        }
    }

    /// The body a JSON client gets: the plain [`message`](Self::message), the
    /// [`code`](Self::code) as `error`, and the error's fields but a `message` of its own, which
    /// the plain message says.
    pub(crate) fn body(&self) -> Value {
        let mut body = json!({ "message": self.message(), "error": self.code() });
        if let Ok(Value::Object(tagged)) = serde_json::to_value(self)
            && let Some((_, Value::Object(fields))) = tagged.into_iter().next()
        {
            for (field, value) in fields {
                if field != "message" {
                    body[field] = value;
                }
            }
        }
        body
    }

    /// The package's error inside a `laravel::Error`, as the async calls return it.
    ///
    /// ```
    /// use laravel_shipping_calculator::Error;
    ///
    /// let error: laravel::Error = Error::OptionGone { option: "Express".into() }.into();
    ///
    /// assert!(matches!(Error::from_laravel(&error), Some(Error::OptionGone { .. })));
    /// ```
    #[must_use]
    pub fn from_laravel(error: &laravel::Error) -> Option<&Self> {
        error.downcast_ref::<Self>()
    }
}

/// The checks of [`ShippingError`], one per variant, each with its doc comment and example.
macro_rules! checks {
    ($($method:ident => $variant:ident,)*) => {
        /// Checks on a `laravel::Error` for each error, so the common case needs no `match`:
        /// `error.is_price_changed()`. It's in the prelude. [`Error::from_laravel`] gets the
        /// error back, to match on its fields.
        ///
        /// ```no_run
        /// use laravel_shipping_calculator::prelude::*;
        ///
        /// # async fn example(shipment: Shipment, chosen: ShippingOption) -> laravel::Result<()> {
        /// match Shipping::confirm(&shipment, &chosen).await {
        ///     Err(error) if error.is_price_changed() => { /* show the new price */ }
        ///     result => { result?; }
        /// }
        /// # Ok(()) }
        /// ```
        pub trait ShippingError {
            $(
                #[doc = concat!("Whether this is [`Error::", stringify!($variant), "`].")]
                ///
                /// ```
                /// use laravel_shipping_calculator::prelude::*;
                ///
                #[doc = concat!("fn refused(error: &laravel::Error) -> bool {\n    error.", stringify!($method), "()\n}")]
                /// ```
                fn $method(&self) -> bool;
            )*
        }

        impl Error {
            /// The error's name for a client, as JSON's `error` gives it: its variant in snake
            /// case, as its check has it, such as `price_changed` for
            /// [`is_price_changed`](ShippingError::is_price_changed).
            ///
            /// ```
            /// use laravel_shipping_calculator::Error;
            ///
            /// assert_eq!(Error::OptionGone { option: "Express".into() }.code(), "option_gone");
            /// ```
            #[must_use]
            pub fn code(&self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => &stringify!($method)[3..],)*
                }
            }
        }

        impl ShippingError for laravel::Error {
            $(
                fn $method(&self) -> bool {
                    matches!(self.downcast_ref(), Some(Error::$variant { .. }))
                }
            )*
        }
    };
}

checks! {
    is_unavailable => Unavailable,
    is_no_options => NoOptions,
    is_price_changed => PriceChanged,
    is_option_gone => OptionGone,
    is_unknown_driver => UnknownDriver,
    is_not_configured => NotConfigured,
    is_invalid => Invalid,
    is_config => Config,
    is_money => Money,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::gbp;

    #[test]
    fn gives_json_clients_a_code_a_plain_message_and_the_fields() {
        let changed = Error::PriceChanged {
            option: "Express".into(),
            was: gbp("4.99"),
            now: gbp("5.49"),
        };
        assert_eq!(
            changed.body(),
            json!({
                "message": "The price of Express changed from £4.99 to £5.49. Please check and confirm.",
                "error": "price_changed",
                "option": "Express",
                "was": { "amount": 499, "currency": "GBP" },
                "now": { "amount": 549, "currency": "GBP" },
            })
        );
        assert!(changed.to_string().contains("Shipping::confirm"));

        assert_eq!(
            Error::Unavailable {
                provider: "shippo".into(),
                reason: "Shippo answered 401: check SHIPPO_API_KEY".into(),
            }
            .body(),
            json!({
                "message": "Shipping can't be worked out right now. Please try again in a few minutes.",
                "error": "unavailable",
            }),
            "which provider failed, and why, stays in the log"
        );
        assert_eq!(
            Error::invalid(
                "The country must be a two-letter code, such as GB.",
                "Address::new(\"GBR\") isn't a country code: give ISO 3166-1's two letters, such as GB"
            )
            .body(),
            json!({ "message": "The country must be a two-letter code, such as GB.", "error": "invalid" }),
            "the customer is told why, and the developer's message stays in the log"
        );
        assert_eq!(
            Error::NotConfigured {
                driver: "shippo".into(),
                variable: "SHIPPO_API_KEY".into()
            }
            .message(),
            "Shipping isn't set up yet."
        );

        let money = Error::Money(laravel_currency::Error::Overflow).body();
        assert_eq!(money["error"], "money");
        assert!(money["message"].as_str().unwrap().contains("too large"));
    }
}
