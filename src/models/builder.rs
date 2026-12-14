//! The builders: a zone, where it applies and what it charges, checked before anything is
//! written or booted.

use laravel_currency::Money;

use crate::{Error, PriceBand, RateRule, ShippingRate, ShippingZone, Weight, WeightBand};

/// The most characters a zone's or a rate's name can have.
const LONGEST_NAME: usize = 255;

/// A zone being made: [`ShippingZone::named`] starts one, `.countries(..)`, `.regions(..)`,
/// `.postcodes(..)` or `.everywhere()` say where it applies, and `.rate(..)` what it charges.
/// Push it onto `ShippingConfig`'s `zones`, or write it with `.create()`.
///
/// ```
/// use laravel_shipping_calculator::prelude::*;
///
/// let gbp = |amount| Money::of(amount, "GBP");
/// let uk = ShippingZone::named("UK")
///     .countries(["GB"])
///     .rate(ShippingRate::flat("Standard", gbp("4.99")?).days(3).free_over(gbp("50.00")?))
///     .rate(ShippingRate::by_weight("Express").up_to(Weight::kg(2)?, gbp("9.99")?).up_to(Weight::kg(10)?, gbp("19.99")?));
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
#[derive(Clone, Debug)]
#[must_use = "a zone applies when it's created, or pushed onto ShippingConfig's zones"]
pub struct PendingZone {
    pub(crate) name: String,
    pub(crate) areas: Vec<Area>,
    pub(crate) rates: Vec<PendingRate>,
    /// Whether `.regions(..)` or `.postcodes(..)` was given a blank one, for the check to refuse
    /// rather than widen the area to the whole country.
    blank: bool,
}

/// A place a pending zone applies, as a [`ShippingZoneArea`](crate::ShippingZoneArea) has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Area {
    pub(crate) country: String,
    pub(crate) region: String,
    pub(crate) postcode: String,
}

impl ShippingZone {
    /// A zone named `name` that applies nowhere and charges nothing yet.
    ///
    /// ```
    /// use laravel_shipping_calculator::ShippingZone;
    ///
    /// let europe = ShippingZone::named("Europe").countries(["FR", "DE", "IE"]);
    /// ```
    pub fn named(name: impl Into<String>) -> PendingZone {
        PendingZone {
            name: name.into(),
            areas: Vec::new(),
            rates: Vec::new(),
            blank: false,
        }
    }
}

impl PendingZone {
    /// Applies it in each of `countries`, ISO 3166-1's two letters, such as `["GB", "IE"]`.
    ///
    /// ```
    /// use laravel_shipping_calculator::ShippingZone;
    ///
    /// let islands = ShippingZone::named("British Isles").countries(["GB", "IE", "IM"]);
    /// ```
    pub fn countries(mut self, countries: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        for country in countries {
            self.add(country.as_ref(), "", "");
        }
        self
    }

    /// Applies it in each of `regions` of `country`, as the country codes them, such as
    /// `("US", ["CA", "NV"])`.
    ///
    /// ```
    /// use laravel_shipping_calculator::ShippingZone;
    ///
    /// let west = ShippingZone::named("US West").regions("US", ["CA", "NV", "OR", "WA"]);
    /// ```
    pub fn regions(
        mut self,
        country: impl AsRef<str>,
        regions: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        for region in regions {
            self.blank |= region.as_ref().trim().is_empty();
            self.add(country.as_ref(), region.as_ref(), "");
        }
        self
    }

    /// Applies it to postcodes of `country` that match one of `patterns`, without case or
    /// spaces: as a prefix ending in `*`, so `"E1*"` takes `E1 6AN` and `E10 5NP`; else whole
    /// or, in the UK's format (`GB`, `GG`, `IM`, `JE`), as the outward code, so `"E1"` takes
    /// `E1 6AN` but not `E10 5NP`.
    ///
    /// ```
    /// use laravel_shipping_calculator::ShippingZone;
    ///
    /// let london = ShippingZone::named("London").postcodes("GB", ["E*", "N*", "SW*", "EC1A 1BB"]);
    /// ```
    pub fn postcodes(
        mut self,
        country: impl AsRef<str>,
        patterns: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> Self {
        for pattern in patterns {
            self.blank |= pattern.as_ref().trim().is_empty();
            self.add(country.as_ref(), "", pattern.as_ref());
        }
        self
    }

    /// Applies it everywhere: the zone of last resort, as more specific zones win.
    ///
    /// ```
    /// use laravel_shipping_calculator::ShippingZone;
    ///
    /// let world = ShippingZone::named("Rest of the world").everywhere();
    /// ```
    pub fn everywhere(mut self) -> Self {
        self.add("", "", "");
        self
    }

    /// Adds a rate it charges. Call it once per rate; each that applies is an option.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let uk = ShippingZone::named("UK")
    ///     .countries(["GB"])
    ///     .rate(ShippingRate::flat("Standard", Money::of("4.99", "GBP")?));
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn rate(mut self, rate: PendingRate) -> Self {
        self.rates.push(rate);
        self
    }

    /// Adds an area, normalized, unless it's there already.
    fn add(&mut self, country: &str, region: &str, postcode: &str) {
        let area = Area {
            country: country.trim().to_ascii_uppercase(),
            region: region.trim().to_ascii_uppercase(),
            postcode: postcode
                .split_whitespace()
                .collect::<String>()
                .to_ascii_uppercase(),
        };
        if !self.areas.contains(&area) {
            self.areas.push(area);
        }
    }

    /// [`Error::Invalid`] for a zone `.create()` and boot refuse: a name of no characters or
    /// over 255, no area, a country that isn't two letters, a blank region or postcode, a `*`
    /// before a pattern's end, or a rate its own check refuses.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let call = format!("ShippingZone::named({:?})", self.name);
        check_name(&self.name, &call, "zone", "UK")?;
        if self.areas.is_empty() {
            return Err(Error::invalid(
                "A zone must say where it applies.",
                format!(
                    "{call} applies nowhere: add .countries([..]), .regions(..), .postcodes(..) or .everywhere()"
                ),
            ));
        }
        if self.blank {
            return Err(Error::invalid(
                "A region or postcode can't be blank.",
                format!(
                    "{call} has a blank region or postcode: take it out, or use .countries([..]) for the whole country"
                ),
            ));
        }
        for area in &self.areas {
            let everywhere =
                area.country.is_empty() && area.region.is_empty() && area.postcode.is_empty();
            if !everywhere
                && (area.country.len() != 2
                    || !area.country.bytes().all(|byte| byte.is_ascii_uppercase()))
            {
                return Err(Error::invalid(
                    "The country must be a two-letter code, such as GB.",
                    format!(
                        "{call} has the country {:?}: give ISO 3166-1's two letters, such as GB",
                        area.country
                    ),
                ));
            }
            if area.postcode.trim_end_matches('*').contains('*') || area.postcode.ends_with("**") {
                return Err(Error::invalid(
                    "A postcode pattern can only end in *.",
                    format!(
                        "{call} has the postcode pattern {:?}: give a postcode, or its start and one *, such as \"SW*\"",
                        area.postcode
                    ),
                ));
            }
        }
        self.rates.iter().try_for_each(PendingRate::check)
    }
}

/// A rate being made: [`ShippingRate::flat`], [`ShippingRate::by_weight`] or
/// [`ShippingRate::by_price`] starts one, and the setters add bands, free over, handling, days
/// and a carrier. It's written with its zone.
///
/// ```
/// use laravel_shipping_calculator::prelude::*;
///
/// let gbp = |amount| Money::of(amount, "GBP");
/// let standard = ShippingRate::by_price("Standard")
///     .up_to(gbp("20.00")?, gbp("4.99")?)
///     .up_to(gbp("1000000.00")?, gbp("2.99")?)
///     .handling(gbp("0.50")?)
///     .days(3)
///     .carrier("Royal Mail");
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Debug)]
#[must_use = "a rate is written with the zone it's added to"]
pub struct PendingRate {
    pub(crate) name: String,
    pub(crate) carrier: Option<String>,
    pub(crate) rule: RateRule,
    pub(crate) free_over: Option<Money>,
    pub(crate) handling: Option<Money>,
    pub(crate) days: Option<u32>,
    /// Whether a band's limit was of the other kind than the rule's, for the check to refuse.
    misplaced: bool,
}

impl ShippingRate {
    /// A rate of `price` for any shipment.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let standard = ShippingRate::flat("Standard", Money::of("4.99", "GBP")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn flat(name: impl Into<String>, price: Money) -> PendingRate {
        PendingRate::new(name.into(), RateRule::Flat { price })
    }

    /// A rate by the shipment's weight: add its bands with `.up_to(Weight, price)`.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let express = ShippingRate::by_weight("Express").up_to(Weight::kg(2)?, Money::of("9.99", "GBP")?);
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    pub fn by_weight(name: impl Into<String>) -> PendingRate {
        PendingRate::new(name.into(), RateRule::ByWeight { bands: Vec::new() })
    }

    /// A rate by the shipment's subtotal: add its bands with `.up_to(Money, price)`.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let standard = ShippingRate::by_price("Standard").up_to(Money::of("20.00", "GBP")?, Money::of("4.99", "GBP")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn by_price(name: impl Into<String>) -> PendingRate {
        PendingRate::new(name.into(), RateRule::ByPrice { bands: Vec::new() })
    }
}

impl PendingRate {
    const fn new(name: String, rule: RateRule) -> Self {
        Self {
            name,
            carrier: None,
            rule,
            free_over: None,
            handling: None,
            days: None,
            misplaced: false,
        }
    }

    /// Adds a band: shipments up to and including `limit` cost `price`. The limit is a
    /// [`Weight`] for `by_weight`, [`Money`] for `by_price`; give the bands in ascending order.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let gbp = |amount| Money::of(amount, "GBP");
    /// let express = ShippingRate::by_weight("Express")
    ///     .up_to(Weight::kg(2)?, gbp("9.99")?)
    ///     .up_to(Weight::kg(10)?, gbp("19.99")?);
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    pub fn up_to(mut self, limit: impl BandLimit, price: Money) -> Self {
        self.misplaced |= !limit.push(price, &mut self.rule);
        self
    }

    /// Makes it free when the subtotal is `amount` or more.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let standard = ShippingRate::flat("Standard", Money::of("4.99", "GBP")?).free_over(Money::of("50.00", "GBP")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub const fn free_over(mut self, amount: Money) -> Self {
        self.free_over = Some(amount);
        self
    }

    /// Adds `fee` to its price, such as for packing.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let standard = ShippingRate::flat("Standard", Money::of("4.99", "GBP")?).handling(Money::of("0.50", "GBP")?);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub const fn handling(mut self, fee: Money) -> Self {
        self.handling = Some(fee);
        self
    }

    /// The days it's estimated to take.
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let standard = ShippingRate::flat("Standard", Money::of("4.99", "GBP")?).days(3);
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub const fn days(mut self, days: u32) -> Self {
        self.days = Some(days);
        self
    }

    /// Who carries it, such as "Royal Mail".
    ///
    /// ```
    /// use laravel_shipping_calculator::prelude::*;
    ///
    /// let standard = ShippingRate::flat("Standard", Money::of("4.99", "GBP")?).carrier("Royal Mail");
    /// # Ok::<_, laravel_currency::Error>(())
    /// ```
    pub fn carrier(mut self, carrier: impl Into<String>) -> Self {
        self.carrier = Some(carrier.into());
        self
    }

    /// The call that started it, for an error to name.
    fn call(&self) -> String {
        match &self.rule {
            RateRule::Flat { .. } => format!("ShippingRate::flat({:?}, ..)", self.name),
            RateRule::ByWeight { .. } => format!("ShippingRate::by_weight({:?})", self.name),
            RateRule::ByPrice { .. } => format!("ShippingRate::by_price({:?})", self.name),
        }
    }

    /// [`Error::Invalid`] for a rate `.create()` and boot refuse: a name of no characters or
    /// over 255, a band of the other kind, no bands, prices in more than one currency, a price
    /// under 0, or limits that don't ascend.
    pub(crate) fn check(&self) -> Result<(), Error> {
        let call = self.call();
        check_name(&self.name, &call, "rate", "Standard")?;
        let (kind, limit) = match &self.rule {
            RateRule::ByWeight { .. } => ("by_weight", "a Weight"),
            _ => ("by_price", "Money"),
        };
        if self.misplaced {
            return Err(Error::invalid(
                "A rate's bands must all be by weight, or all by price.",
                format!(
                    "{call}.up_to(..) takes {limit} as its limit: make a rate of the other kind with ShippingRate::by_weight(..) or ::by_price(..)"
                ),
            ));
        }
        let bands: Vec<(Option<Money>, Money)> = match &self.rule {
            RateRule::Flat { price } => vec![(None, *price)],
            RateRule::ByWeight { bands } => bands.iter().map(|band| (None, band.price)).collect(),
            RateRule::ByPrice { bands } => bands
                .iter()
                .map(|band| (Some(band.up_to), band.price))
                .collect(),
        };
        if bands.is_empty() {
            return Err(Error::invalid(
                "A rate by weight or price needs at least one band.",
                format!(
                    "{call} has no bands: add .up_to(limit, price) after ShippingRate::{kind}(..)"
                ),
            ));
        }
        let prices = bands
            .iter()
            .flat_map(|(limit, price)| [*limit, Some(*price)])
            .chain([self.free_over, self.handling])
            .flatten();
        let currency = bands[0].1.currency;
        for price in prices {
            if price.currency != currency {
                return Err(Error::invalid(
                    "A rate's prices must all be in one currency.",
                    format!(
                        "{call} has prices in {currency} and {}: make a rate per currency",
                        price.currency
                    ),
                ));
            }
            if price.amount < 0 {
                return Err(Error::invalid(
                    "A shipping price can't be under 0.",
                    format!("{call} has the price {price}: give 0 or more"),
                ));
            }
        }
        let ascending = match &self.rule {
            RateRule::Flat { .. } => true,
            RateRule::ByWeight { bands } => {
                bands.windows(2).all(|pair| pair[0].up_to < pair[1].up_to)
            }
            RateRule::ByPrice { bands } => bands
                .windows(2)
                .all(|pair| pair[0].up_to.amount < pair[1].up_to.amount),
        };
        if !ascending {
            return Err(Error::invalid(
                "A rate's bands must go up, each limit over the one before.",
                format!(
                    "{call}'s .up_to(..) limits don't ascend: give the bands smallest first, each once"
                ),
            ));
        }
        Ok(())
    }
}

/// [`Error::Invalid`] for a `what`'s name of no characters, once trimmed, or over 255.
fn check_name(name: &str, call: &str, what: &str, example: &str) -> Result<(), Error> {
    if name.trim().is_empty() || name.chars().count() > LONGEST_NAME {
        return Err(Error::invalid(
            format!("A {what}'s name must be 1 to 255 characters."),
            format!("{call}'s name isn't 1 to 255 characters: give one such as {example:?}"),
        ));
    }
    Ok(())
}

/// A band's limit: a [`Weight`] for [`ShippingRate::by_weight`], [`Money`] for
/// [`ShippingRate::by_price`]. Only those two implement it.
///
/// ```
/// use laravel_shipping_calculator::prelude::*;
///
/// let by_weight = ShippingRate::by_weight("Express").up_to(Weight::kg(2)?, Money::of("9.99", "GBP")?);
/// let by_price = ShippingRate::by_price("Standard").up_to(Money::of("20.00", "GBP")?, Money::of("4.99", "GBP")?);
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
pub trait BandLimit: sealed::Sealed {
    /// Adds the band of this limit and `price` to `rule`; `false` when the rule is of another
    /// kind.
    #[doc(hidden)]
    fn push(self, price: Money, rule: &mut RateRule) -> bool;
}

impl BandLimit for Weight {
    fn push(self, price: Money, rule: &mut RateRule) -> bool {
        let RateRule::ByWeight { bands } = rule else {
            return false;
        };
        bands.push(WeightBand { up_to: self, price });
        true
    }
}

impl BandLimit for Money {
    fn push(self, price: Money, rule: &mut RateRule) -> bool {
        let RateRule::ByPrice { bands } = rule else {
            return false;
        };
        bands.push(PriceBand { up_to: self, price });
        true
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::Weight {}
    impl Sealed for laravel_currency::Money {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::gbp;

    fn zone() -> PendingZone {
        ShippingZone::named("UK").countries(["GB"])
    }

    fn refusal(zone: PendingZone) -> String {
        zone.check().unwrap_err().message()
    }

    #[test]
    fn normalizes_areas_and_keeps_each_once() {
        let zone = ShippingZone::named("London")
            .countries([" gb", "GB"])
            .regions("US", ["ca "])
            .postcodes("GB", ["sw1a 1aa", "e*"])
            .everywhere();
        let areas: Vec<_> = zone
            .areas
            .iter()
            .map(|area| format!("{}/{}/{}", area.country, area.region, area.postcode))
            .collect();
        assert_eq!(areas, ["GB//", "US/CA/", "GB//SW1A1AA", "GB//E*", "//"]);
        assert!(zone.check().is_ok());
    }

    #[test]
    fn refuses_a_zone_with_no_name_or_area_or_a_bad_country() {
        assert_eq!(
            refusal(ShippingZone::named(" ").countries(["GB"])),
            "A zone's name must be 1 to 255 characters."
        );
        assert_eq!(
            refusal(ShippingZone::named("x".repeat(256)).countries(["GB"])),
            "A zone's name must be 1 to 255 characters."
        );
        assert!(
            ShippingZone::named("é".repeat(255))
                .countries(["GB"])
                .check()
                .is_ok()
        );
        let nowhere = ShippingZone::named("UK").check().unwrap_err();
        assert_eq!(nowhere.message(), "A zone must say where it applies.");
        assert!(nowhere.to_string().contains("add .countries([..])"));
        assert_eq!(
            refusal(ShippingZone::named("UK").countries(["GBR"])),
            "The country must be a two-letter code, such as GB."
        );
        assert_eq!(
            refusal(ShippingZone::named("US").regions("", ["CA"])),
            "The country must be a two-letter code, such as GB."
        );
        assert_eq!(
            refusal(ShippingZone::named("US").regions("US", [" "])),
            "A region or postcode can't be blank."
        );
        assert_eq!(
            refusal(ShippingZone::named("UK").postcodes("GB", [""])),
            "A region or postcode can't be blank."
        );
        for pattern in ["S*W", "*", "SW**"] {
            let refused = ShippingZone::named("London")
                .postcodes("GB", [pattern])
                .check();
            assert_eq!(
                refused.map_err(|error| error.message()),
                if pattern == "*" {
                    Ok(())
                } else {
                    Err("A postcode pattern can only end in *.".to_owned())
                },
                "{pattern}"
            );
        }
    }

    #[test]
    fn builds_each_kind_of_rule() {
        let express = ShippingRate::by_weight("Express")
            .up_to(Weight::kg(2).unwrap(), gbp("9.99"))
            .up_to(Weight::lb(10).unwrap(), gbp("19.99"));
        assert_eq!(
            express.rule,
            RateRule::ByWeight {
                bands: vec![
                    WeightBand {
                        up_to: Weight::kg(2).unwrap(),
                        price: gbp("9.99")
                    },
                    WeightBand {
                        up_to: Weight::lb(10).unwrap(),
                        price: gbp("19.99")
                    },
                ]
            }
        );
        let standard = ShippingRate::flat("Standard", gbp("4.99"))
            .free_over(gbp("50.00"))
            .handling(gbp("0.50"))
            .days(3)
            .carrier("Royal Mail");
        assert_eq!(
            (
                standard.free_over,
                standard.handling,
                standard.days,
                standard.carrier.as_deref()
            ),
            (
                Some(gbp("50.00")),
                Some(gbp("0.50")),
                Some(3),
                Some("Royal Mail")
            )
        );
        assert!(zone().rate(express).rate(standard).check().is_ok());

        let json = serde_json::to_value(
            &ShippingRate::by_price("Standard")
                .up_to(gbp("20.00"), gbp("4.99"))
                .rule,
        )
        .unwrap();
        assert_eq!(json["kind"], "by_price");
        assert_eq!(
            serde_json::from_value::<RateRule>(json).unwrap(),
            RateRule::ByPrice {
                bands: vec![PriceBand {
                    up_to: gbp("20.00"),
                    price: gbp("4.99")
                }]
            }
        );
    }

    #[test]
    fn refuses_a_rate_create_would_refuse() {
        let refused = |rate: PendingRate| refusal(zone().rate(rate));
        assert_eq!(
            refused(ShippingRate::flat("", gbp("4.99"))),
            "A rate's name must be 1 to 255 characters."
        );
        assert_eq!(
            refused(ShippingRate::by_weight("Express").up_to(gbp("20.00"), gbp("4.99"))),
            "A rate's bands must all be by weight, or all by price."
        );
        assert_eq!(
            refused(
                ShippingRate::flat("Standard", gbp("4.99"))
                    .up_to(Weight::kg(1).unwrap(), gbp("4.99"))
            ),
            "A rate's bands must all be by weight, or all by price."
        );
        assert_eq!(
            refused(ShippingRate::by_price("Standard")),
            "A rate by weight or price needs at least one band."
        );
        assert_eq!(
            refused(
                ShippingRate::flat("Standard", gbp("4.99"))
                    .handling(Money::of("0.50", "EUR").unwrap())
            ),
            "A rate's prices must all be in one currency."
        );
        assert_eq!(
            refused(
                ShippingRate::by_price("Standard")
                    .up_to(Money::of("20.00", "USD").unwrap(), gbp("4.99"))
            ),
            "A rate's prices must all be in one currency."
        );
        assert_eq!(
            refused(ShippingRate::flat("Standard", gbp("-0.01"))),
            "A shipping price can't be under 0."
        );
        assert_eq!(
            refused(ShippingRate::flat("Standard", gbp("4.99")).free_over(gbp("-1.00"))),
            "A shipping price can't be under 0."
        );
        for descending in [
            ShippingRate::by_weight("Express")
                .up_to(Weight::kg(2).unwrap(), gbp("9.99"))
                .up_to(Weight::g(2000).unwrap(), gbp("19.99")),
            ShippingRate::by_price("Standard")
                .up_to(gbp("20.00"), gbp("4.99"))
                .up_to(gbp("10.00"), gbp("2.99")),
        ] {
            assert_eq!(
                refused(descending),
                "A rate's bands must go up, each limit over the one before."
            );
        }
    }
}
