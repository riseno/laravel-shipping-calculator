//! What the app asks a price for: where to, from where, what, and what it's worth.

use laravel_currency::Money;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Dimensions, Weight, sha256_hex};
use crate::Error;

/// The most units a line can have.
const MOST_UNITS: i64 = 1_000_000_000;

/// What a quote prices: a destination, the order's subtotal, and optionally an origin, parcels,
/// lines and free shipping. Make one with [`Shipment::to`]; the rest are setters. It's
/// `Serialize` and `Deserialize`, so a cart can keep it in a session.
///
/// ```
/// use laravel_shipping_calculator::prelude::*;
///
/// let shipment = Shipment::to(Address::new("GB").postcode("SW1A 1AA"), Money::of("42.00", "GBP")?)
///     .parcel(Parcel::new(Weight::kg("1.2")?).dimensions(Dimensions::cm(30, 20, 10)?))
///     .free_shipping(false);
/// assert_eq!(shipment.weight(), Some(Weight::g(1200)?));
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Shipment {
    /// Where it goes.
    pub destination: Address,
    /// Where it leaves from; `None` takes `ShippingConfig`'s `origin`.
    #[serde(default)]
    pub origin: Option<Address>,
    /// The boxes it goes in, as the app packs them.
    #[serde(default)]
    pub parcels: Vec<Parcel>,
    /// What's in it.
    #[serde(default)]
    pub lines: Vec<Line>,
    /// What the order is worth, after discounts: price bands and `free_over` read it.
    pub subtotal: Money,
    /// Whether the order ships free, such as laravel-discount's `pricing.free_shipping`.
    #[serde(default)]
    pub free_shipping: bool,
}

impl Shipment {
    /// A shipment to `destination` of an order worth `subtotal`, with no parcels or lines yet.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let shipment = Shipment::to(Address::new("US").postcode("94103"), Money::of("25.00", "USD")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub const fn to(destination: Address, subtotal: Money) -> Self {
        Self {
            destination,
            origin: None,
            parcels: Vec::new(),
            lines: Vec::new(),
            subtotal,
            free_shipping: false,
        }
    }

    /// Ships it from `origin`, not `ShippingConfig`'s.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let shipment = Shipment::to(Address::new("GB"), Money::of("42.00", "GBP")?)
    ///     .from(Address::new("GB").postcode("M1 1AA"));
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn from(mut self, origin: Address) -> Self {
        self.origin = Some(origin);
        self
    }

    /// Adds a parcel. Call it once per box.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let shipment = Shipment::to(Address::new("GB"), Money::of("42.00", "GBP")?)
    ///     .parcel(Parcel::new(Weight::kg(2)?))
    ///     .parcel(Parcel::new(Weight::g(400)?));
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub fn parcel(mut self, parcel: Parcel) -> Self {
        self.parcels.push(parcel);
        self
    }

    /// Adds a line of the order. Call it once per line.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let shipment = Shipment::to(Address::new("GB"), Money::of("24.00", "GBP")?)
    ///     .line(Line::new("MUG", 2, Money::of("12.00", "GBP")?).weight(Weight::g(350)?));
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub fn line(mut self, line: Line) -> Self {
        self.lines.push(line);
        self
    }

    /// Whether the order ships free: every option then costs 0.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let shipment = Shipment::to(Address::new("GB"), Money::of("42.00", "GBP")?).free_shipping(true);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub const fn free_shipping(mut self, free: bool) -> Self {
        self.free_shipping = free;
        self
    }

    /// What it weighs: its parcels' weights, or, with no parcels, its lines' weights times their
    /// quantities. `None` when there are neither, or a line has no weight.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let shipment = Shipment::to(Address::new("GB"), Money::of("24.00", "GBP")?)
    ///     .line(Line::new("MUG", 2, Money::of("12.00", "GBP")?).weight(Weight::g(350)?));
    /// assert_eq!(shipment.weight(), Some(Weight::g(700)?));
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub fn weight(&self) -> Option<Weight> {
        if !self.parcels.is_empty() {
            return Some(
                self.parcels
                    .iter()
                    .map(|parcel| parcel.weight.clone())
                    .sum(),
            );
        }
        if self.lines.is_empty() {
            return None;
        }
        self.lines
            .iter()
            .map(|line| Some(line.weight.as_ref()?.times(line.quantity)))
            .sum()
    }

    /// [`Error::Invalid`] for a shipment no quote can take: a country that isn't two letters, a
    /// subtotal under 0, or a line in another currency than the subtotal's or with a quantity
    /// out of range.
    #[allow(
        dead_code,
        reason = "step 4's manager checks a shipment before quoting it"
    )]
    pub(crate) fn check(&self) -> Result<(), Error> {
        for address in std::iter::once(&self.destination).chain(&self.origin) {
            let country = &address.country;
            if country.len() != 2 || !country.bytes().all(|byte| byte.is_ascii_uppercase()) {
                return Err(Error::invalid(
                    "The country must be a two-letter code, such as GB.",
                    format!(
                        "Address::new({country:?}) isn't a country code: give ISO 3166-1's two letters, such as GB"
                    ),
                ));
            }
        }
        if self.subtotal.amount < 0 {
            return Err(Error::invalid(
                "The order's subtotal can't be under 0.",
                format!(
                    "Shipment::to(.., {}) is under 0: give what the order is worth after discounts",
                    self.subtotal
                ),
            ));
        }
        for line in &self.lines {
            if line.unit.currency != self.subtotal.currency {
                return Err(Error::invalid(
                    "Every item must be priced in the order's currency.",
                    format!(
                        "Line {:?} is in {} and the subtotal in {}: give the shipment one currency",
                        line.id, line.unit.currency, self.subtotal.currency
                    ),
                ));
            }
            if !(1..=MOST_UNITS).contains(&line.quantity) {
                return Err(Error::invalid(
                    "An item's quantity must be 1 or more.",
                    format!(
                        "Line {:?} has a quantity of {}: give 1 to 1,000,000,000, and leave out a line with none",
                        line.id, line.quantity
                    ),
                ));
            }
        }
        Ok(())
    }

    /// A SHA-256 of what's shipped, where from and to, and for which organization: not the
    /// subtotal or free shipping, so a coupon at checkout keeps the options' ids and the cache.
    #[allow(dead_code, reason = "step 4's manager keys ids and the cache by it")]
    pub(crate) fn fingerprint(&self, organization: i64) -> String {
        let shipped = json!({
            "organization": organization,
            "origin": self.origin,
            "destination": self.destination,
            "parcels": self.parcels,
            "lines": self.lines,
        });
        sha256_hex(shipped.to_string().as_bytes())
    }
}

/// A street address. Only the country is required; carriers such as Shippo need more. Its
/// fields are public, and each has a setter.
///
/// ```
/// use laravel_shipping_calculator::Address;
///
/// let home = Address::new("gb ").name("Ada Lovelace").line1("10 Downing St").city("London").postcode("SW1A 2AA");
/// assert_eq!(home.country, "GB");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Address {
    /// ISO 3166-1's two letters, upper case, such as `GB`.
    pub country: String,
    /// Who it's for.
    pub name: Option<String>,
    /// Their company.
    pub company: Option<String>,
    /// The street address.
    pub line1: Option<String>,
    /// More of the street address, such as a flat.
    pub line2: Option<String>,
    /// The city or town.
    pub city: Option<String>,
    /// The state, province or county, as the country codes it, such as `CA`.
    pub region: Option<String>,
    /// The postcode or ZIP code.
    pub postcode: Option<String>,
    /// A phone number, which some carriers need.
    pub phone: Option<String>,
    /// An email address, which some carriers need.
    pub email: Option<String>,
}

impl Address {
    /// An address in `country`, trimmed and upper-cased: `"gb"` is `GB`.
    ///
    /// ```
    /// use laravel_shipping_calculator::Address;
    ///
    /// assert_eq!(Address::new("us").country, "US");
    /// ```
    #[must_use]
    pub fn new(country: impl AsRef<str>) -> Self {
        Self {
            country: country.as_ref().trim().to_ascii_uppercase(),
            name: None,
            company: None,
            line1: None,
            line2: None,
            city: None,
            region: None,
            postcode: None,
            phone: None,
            email: None,
        }
    }
}

macro_rules! setters {
    ($($field:ident: $example:literal,)*) => {
        impl Address {$(
            #[doc = concat!("Sets `", stringify!($field), "`.")]
            ///
            /// ```
            /// use laravel_shipping_calculator::Address;
            ///
            #[doc = concat!("let address = Address::new(\"GB\").", stringify!($field), "(", stringify!($example), ");")]
            #[doc = concat!("assert_eq!(address.", stringify!($field), ".as_deref(), Some(", stringify!($example), "));")]
            /// ```
            #[must_use]
            pub fn $field(mut self, $field: impl Into<String>) -> Self {
                self.$field = Some($field.into());
                self
            }
        )*}
    };
}

setters! {
    name: "Ada Lovelace",
    company: "Analytical Engines Ltd",
    line1: "10 Downing St",
    line2: "Flat 2",
    city: "London",
    region: "Greater London",
    postcode: "SW1A 2AA",
    phone: "+44 20 7946 0000",
    email: "ada@example.com",
}

/// A box the shipment goes in: what it weighs, and optionally its size, which carriers such as
/// Shippo need.
///
/// ```
/// use laravel_shipping_calculator::{Dimensions, Parcel, Weight};
///
/// let parcel = Parcel::new(Weight::lb(2)?).dimensions(Dimensions::inches(12, 8, 4)?);
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Parcel {
    /// What it weighs, packed.
    pub weight: Weight,
    /// Its outside size.
    pub dimensions: Option<Dimensions>,
}

impl Parcel {
    /// A parcel that weighs `weight`, of no stated size.
    ///
    /// ```
    /// use laravel_shipping_calculator::{Parcel, Weight};
    ///
    /// let parcel = Parcel::new(Weight::kg("1.2")?);
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub const fn new(weight: Weight) -> Self {
        Self {
            weight,
            dimensions: None,
        }
    }

    /// Its outside size.
    ///
    /// ```
    /// use laravel_shipping_calculator::{Dimensions, Parcel, Weight};
    ///
    /// let parcel = Parcel::new(Weight::kg(1)?).dimensions(Dimensions::cm(30, 20, 10)?);
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub fn dimensions(mut self, dimensions: Dimensions) -> Self {
        self.dimensions = Some(dimensions);
        self
    }
}

/// A line of the order: `quantity` of `id` at `unit` each, and optionally what one weighs, so a
/// shipment without parcels has a weight.
///
/// ```
/// use laravel_shipping_calculator::prelude::*;
///
/// let line = Line::new("MUG", 3u32, Money::of("12.00", "GBP")?).weight(Weight::g(350)?);
/// assert_eq!(line.quantity, 3);
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Line {
    /// The app's id for what's sold, such as a SKU.
    pub id: String,
    /// How many: 1 to 1,000,000,000.
    pub quantity: i64,
    /// The price of one, in the subtotal's currency.
    pub unit: Money,
    /// What one weighs.
    pub weight: Option<Weight>,
}

impl Line {
    /// `quantity` of `id` at `unit` each. The quantity is any integer type, such as a cart's
    /// `u32`; one out of range is refused when the shipment is quoted.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let line = Line::new("MUG", 2, Money::of("12.00", "GBP")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    #[must_use]
    pub fn new(id: impl Into<String>, quantity: impl TryInto<i64>, unit: Money) -> Self {
        Self {
            id: id.into(),
            quantity: quantity.try_into().unwrap_or(i64::MAX),
            unit,
            weight: None,
        }
    }

    /// What one weighs.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let line = Line::new("MUG", 2, Money::of("12.00", "GBP")?).weight(Weight::g(350)?);
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub fn weight(mut self, weight: Weight) -> Self {
        self.weight = Some(weight);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::gbp;

    fn shipment() -> Shipment {
        Shipment::to(Address::new("GB").postcode("SW1A 1AA"), gbp("24.00"))
    }

    #[test]
    fn weighs_the_parcels_else_the_lines() {
        let mug = Line::new("MUG", 2, gbp("12.00")).weight(Weight::g(350).unwrap());
        assert_eq!(shipment().weight(), None);
        assert_eq!(
            shipment().line(mug.clone()).weight(),
            Some(Weight::g(700).unwrap())
        );
        assert_eq!(
            shipment()
                .line(mug.clone())
                .line(Line::new("CARD", 1, gbp("0.00")))
                .weight(),
            None,
            "a line of unknown weight leaves the whole unknown"
        );
        assert_eq!(
            shipment()
                .line(mug)
                .parcel(Parcel::new(Weight::kg(1).unwrap()))
                .parcel(Parcel::new(Weight::lb(1).unwrap()))
                .weight()
                .map(|weight| weight.grams().to_string()),
            Some("1453.59237".to_owned()),
            "the packed parcels win over the lines"
        );
    }

    #[test]
    fn refuses_a_shipment_no_quote_can_take() {
        assert!(shipment().check().is_ok());
        let reason = |shipment: Shipment| shipment.check().unwrap_err().message();

        let mut uk = shipment();
        uk.destination = Address::new("GBR");
        assert_eq!(
            reason(uk),
            "The country must be a two-letter code, such as GB."
        );
        assert_eq!(
            reason(shipment().from(Address::new("1A"))),
            "The country must be a two-letter code, such as GB."
        );
        assert_eq!(
            reason(shipment().line(Line::new("MUG", 1, Money::of("12.00", "USD").unwrap()))),
            "Every item must be priced in the order's currency."
        );
        assert_eq!(
            reason(shipment().line(Line::new("MUG", 0, gbp("12.00")))),
            "An item's quantity must be 1 or more."
        );
        assert_eq!(
            reason(shipment().line(Line::new("MUG", u64::MAX, gbp("12.00")))),
            "An item's quantity must be 1 or more."
        );
        assert_eq!(
            reason(Shipment::to(Address::new("GB"), gbp("-1.00"))),
            "The order's subtotal can't be under 0."
        );
    }

    #[test]
    fn fingerprints_what_is_shipped_not_what_it_costs() {
        let parcel = Parcel::new(Weight::kg("1.20").unwrap());
        let base = shipment().parcel(parcel.clone()).fingerprint(0);
        assert_eq!(base.len(), 64);
        assert_eq!(
            Shipment::to(Address::new("GB").postcode("SW1A 1AA"), gbp("4.00"))
                .parcel(Parcel::new(Weight::kg("1.2").unwrap()))
                .free_shipping(true)
                .fingerprint(0),
            base,
            "a coupon at checkout keeps the ids"
        );
        assert_ne!(shipment().parcel(parcel.clone()).fingerprint(7), base);
        assert_ne!(
            shipment()
                .parcel(parcel)
                .from(Address::new("GB"))
                .fingerprint(0),
            base
        );
    }

    #[test]
    fn keeps_in_a_session() {
        let shipment = shipment()
            .parcel(
                Parcel::new(Weight::kg(1).unwrap()).dimensions(Dimensions::cm(30, 20, 10).unwrap()),
            )
            .line(Line::new("MUG", 2, gbp("12.00")));
        let json = serde_json::to_value(&shipment).unwrap();
        assert_eq!(serde_json::from_value::<Shipment>(json).unwrap(), shipment);

        let short: Shipment = serde_json::from_value(serde_json::json!({
            "destination": { "country": "GB" },
            "subtotal": { "amount": 2400, "currency": "GBP" },
        }))
        .unwrap();
        assert_eq!(short, Shipment::to(Address::new("GB"), gbp("24.00")));
    }
}
