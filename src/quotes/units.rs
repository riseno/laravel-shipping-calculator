//! Weights and dimensions, exactly, in the units they were given.

use std::cmp::Ordering;
use std::iter::Sum;
use std::ops::Add;

use laravel::numeric::Decimal;
use serde::{Deserialize, Serialize};

use crate::Error;

/// An exact amount, for a weight or a length: an integer, decimal text such as `"1.2"`, or a
/// [`Decimal`]. Never a float, as with money.
///
/// ```
/// use laravel_shipping_calculator::IntoDecimal;
///
/// assert_eq!("1.20".into_decimal()?.to_string(), "1.20");
/// assert!("1,2".into_decimal().is_err());
/// # Ok::<_, String>(())
/// ```
pub trait IntoDecimal {
    /// The decimal, or the text given when it isn't one.
    ///
    /// # Errors
    ///
    /// Fails with the text given when it isn't a decimal.
    fn into_decimal(self) -> Result<Decimal, String>;
}

macro_rules! into_decimal {
    ($($kind:ty),*) => {$(
        impl IntoDecimal for $kind {
            fn into_decimal(self) -> Result<Decimal, String> {
                Ok(Decimal::from(self))
            }
        }
    )*};
}

into_decimal!(i32, i64, u32, u64);

impl IntoDecimal for Decimal {
    fn into_decimal(self) -> Result<Decimal, String> {
        Ok(self)
    }
}

impl IntoDecimal for &Decimal {
    fn into_decimal(self) -> Result<Decimal, String> {
        Ok(self.clone())
    }
}

impl IntoDecimal for &str {
    fn into_decimal(self) -> Result<Decimal, String> {
        self.trim().parse().map_err(|_| format!("{self:?}"))
    }
}

impl IntoDecimal for String {
    fn into_decimal(self) -> Result<Decimal, String> {
        self.as_str().into_decimal()
    }
}

/// A unit of weight. Its JSON is `"g"`, `"kg"`, `"oz"` or `"lb"`.
///
/// ```
/// use laravel_shipping_calculator::MassUnit;
///
/// assert_eq!(MassUnit::Lb.as_str(), "lb");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MassUnit {
    /// Grams.
    G,
    /// Kilograms.
    Kg,
    /// Ounces: 28.349523125 g.
    Oz,
    /// Pounds: 453.59237 g.
    Lb,
}

impl MassUnit {
    /// The unit's symbol, as its JSON and carriers' APIs have it.
    ///
    /// ```
    /// use laravel_shipping_calculator::MassUnit;
    ///
    /// assert_eq!(MassUnit::Kg.as_str(), "kg");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::G => "g",
            Self::Kg => "kg",
            Self::Oz => "oz",
            Self::Lb => "lb",
        }
    }

    fn grams(self) -> Decimal {
        match self {
            Self::G => Decimal::from(1),
            Self::Kg => Decimal::from(1000),
            Self::Oz => "28.349523125".parse().expect("a decimal"),
            Self::Lb => "453.59237".parse().expect("a decimal"),
        }
    }
}

/// A weight of 0 or more, exactly, in the unit it was given. Weights compare and add by grams,
/// so `Weight::kg(2)?` equals `Weight::g(2000)?`; a sum keeps the unit its weights share. Its
/// JSON is `{"value": "1.2", "unit": "kg"}`.
///
/// ```
/// use laravel_shipping_calculator::Weight;
///
/// let parcel = Weight::kg("1.2")?;
/// assert_eq!(parcel.grams().to_string(), "1200");
/// assert!(Weight::lb(4)? < Weight::kg(2)?);
/// assert_eq!((Weight::kg(1)? + Weight::g(500)?).grams().to_string(), "1500");
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "RawWeight")]
pub struct Weight {
    value: Decimal,
    unit: MassUnit,
}

#[derive(Deserialize)]
struct RawWeight {
    value: Decimal,
    unit: MassUnit,
}

impl TryFrom<RawWeight> for Weight {
    type Error = Error;

    fn try_from(raw: RawWeight) -> Result<Self, Error> {
        Self::new(Ok(raw.value), raw.unit)
    }
}

impl Weight {
    /// `value` grams.
    ///
    /// ```
    /// use laravel_shipping_calculator::Weight;
    ///
    /// let weight = Weight::g(250)?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when `value` isn't a number, or is under 0.
    pub fn g(value: impl IntoDecimal) -> Result<Self, Error> {
        Self::new(value.into_decimal(), MassUnit::G)
    }

    /// `value` kilograms.
    ///
    /// ```
    /// use laravel_shipping_calculator::Weight;
    ///
    /// let weight = Weight::kg("1.2")?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when `value` isn't a number, or is under 0.
    pub fn kg(value: impl IntoDecimal) -> Result<Self, Error> {
        Self::new(value.into_decimal(), MassUnit::Kg)
    }

    /// `value` ounces.
    ///
    /// ```
    /// use laravel_shipping_calculator::Weight;
    ///
    /// let weight = Weight::oz(12)?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when `value` isn't a number, or is under 0.
    pub fn oz(value: impl IntoDecimal) -> Result<Self, Error> {
        Self::new(value.into_decimal(), MassUnit::Oz)
    }

    /// `value` pounds.
    ///
    /// ```
    /// use laravel_shipping_calculator::Weight;
    ///
    /// let weight = Weight::lb("2.5")?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when `value` isn't a number, or is under 0.
    pub fn lb(value: impl IntoDecimal) -> Result<Self, Error> {
        Self::new(value.into_decimal(), MassUnit::Lb)
    }

    fn new(value: Result<Decimal, String>, unit: MassUnit) -> Result<Self, Error> {
        let call = |given: &dyn std::fmt::Display| format!("Weight::{}({given})", unit.as_str());
        let value = value.map_err(|given| {
            Error::invalid(
                "A weight must be a number, such as 1.2.",
                format!(
                    "{} isn't a number: give an integer, decimal text such as \"1.2\", or a Decimal",
                    call(&given)
                ),
            )
        })?;
        if value < Decimal::from(0) {
            return Err(Error::invalid(
                "A weight must be 0 or more.",
                format!("{} is under 0: give a weight of 0 or more", call(&value)),
            ));
        }
        Ok(Self {
            value: value.normalized(),
            unit,
        })
    }

    /// The amount, in [`unit`](Self::unit)s.
    ///
    /// ```
    /// use laravel_shipping_calculator::Weight;
    ///
    /// assert_eq!(Weight::kg("1.50")?.value().to_string(), "1.5");
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub const fn value(&self) -> &Decimal {
        &self.value
    }

    /// The unit it was given in.
    ///
    /// ```
    /// use laravel_shipping_calculator::{MassUnit, Weight};
    ///
    /// assert_eq!(Weight::oz(3)?.unit(), MassUnit::Oz);
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub const fn unit(&self) -> MassUnit {
        self.unit
    }

    /// The weight in grams, exactly.
    ///
    /// ```
    /// use laravel_shipping_calculator::Weight;
    ///
    /// assert_eq!(Weight::lb(1)?.grams().to_string(), "453.59237");
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub fn grams(&self) -> Decimal {
        (&self.value * self.unit.grams()).normalized()
    }

    /// The weight of `count` of it, in its unit.
    pub(crate) fn times(&self, count: i64) -> Self {
        Self {
            value: (&self.value * Decimal::from(count)).normalized(),
            unit: self.unit,
        }
    }
}

impl PartialEq for Weight {
    fn eq(&self, other: &Self) -> bool {
        self.grams() == other.grams()
    }
}

impl Eq for Weight {}

impl PartialOrd for Weight {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Weight {
    fn cmp(&self, other: &Self) -> Ordering {
        self.grams().cmp(&other.grams())
    }
}

impl Add for Weight {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        if self.unit == other.unit {
            Self {
                value: (self.value + other.value).normalized(),
                unit: self.unit,
            }
        } else {
            Self {
                value: (self.grams() + other.grams()).normalized(),
                unit: MassUnit::G,
            }
        }
    }
}

impl Sum for Weight {
    fn sum<I: Iterator<Item = Self>>(weights: I) -> Self {
        weights.reduce(Add::add).unwrap_or(Self {
            value: Decimal::from(0),
            unit: MassUnit::G,
        })
    }
}

/// A unit of length. Its JSON is `"mm"`, `"cm"`, `"m"` or `"in"`.
///
/// ```
/// use laravel_shipping_calculator::LengthUnit;
///
/// assert_eq!(LengthUnit::In.as_str(), "in");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LengthUnit {
    /// Millimetres.
    Mm,
    /// Centimetres.
    Cm,
    /// Metres.
    M,
    /// Inches: 25.4 mm.
    In,
}

impl LengthUnit {
    /// The unit's symbol, as its JSON and carriers' APIs have it.
    ///
    /// ```
    /// use laravel_shipping_calculator::LengthUnit;
    ///
    /// assert_eq!(LengthUnit::Cm.as_str(), "cm");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mm => "mm",
            Self::Cm => "cm",
            Self::M => "m",
            Self::In => "in",
        }
    }
}

/// A parcel's length, width and height, each over 0, exactly, in one unit. Its JSON is
/// `{"length": "30", "width": "20", "height": "10", "unit": "cm"}`.
///
/// ```
/// use laravel_shipping_calculator::{Dimensions, LengthUnit};
///
/// let box_ = Dimensions::cm(30, 20, "10.5")?;
/// assert_eq!(box_.height().to_string(), "10.5");
/// assert_eq!(box_.unit(), LengthUnit::Cm);
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawDimensions")]
pub struct Dimensions {
    length: Decimal,
    width: Decimal,
    height: Decimal,
    unit: LengthUnit,
}

#[derive(Deserialize)]
struct RawDimensions {
    length: Decimal,
    width: Decimal,
    height: Decimal,
    unit: LengthUnit,
}

impl TryFrom<RawDimensions> for Dimensions {
    type Error = Error;

    fn try_from(raw: RawDimensions) -> Result<Self, Error> {
        Self::new([Ok(raw.length), Ok(raw.width), Ok(raw.height)], raw.unit)
    }
}

impl Dimensions {
    /// In millimetres.
    ///
    /// ```
    /// use laravel_shipping_calculator::Dimensions;
    ///
    /// let box_ = Dimensions::mm(300, 200, 100)?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when a side isn't a number, or isn't over 0.
    pub fn mm(
        length: impl IntoDecimal,
        width: impl IntoDecimal,
        height: impl IntoDecimal,
    ) -> Result<Self, Error> {
        Self::of(length, width, height, LengthUnit::Mm)
    }

    /// In centimetres.
    ///
    /// ```
    /// use laravel_shipping_calculator::Dimensions;
    ///
    /// let box_ = Dimensions::cm(30, 20, 10)?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when a side isn't a number, or isn't over 0.
    pub fn cm(
        length: impl IntoDecimal,
        width: impl IntoDecimal,
        height: impl IntoDecimal,
    ) -> Result<Self, Error> {
        Self::of(length, width, height, LengthUnit::Cm)
    }

    /// In metres.
    ///
    /// ```
    /// use laravel_shipping_calculator::Dimensions;
    ///
    /// let crate_ = Dimensions::m("1.2", 1, "0.8")?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when a side isn't a number, or isn't over 0.
    pub fn m(
        length: impl IntoDecimal,
        width: impl IntoDecimal,
        height: impl IntoDecimal,
    ) -> Result<Self, Error> {
        Self::of(length, width, height, LengthUnit::M)
    }

    /// In inches.
    ///
    /// ```
    /// use laravel_shipping_calculator::Dimensions;
    ///
    /// let box_ = Dimensions::inches(12, 8, 4)?;
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Invalid`] when a side isn't a number, or isn't over 0.
    pub fn inches(
        length: impl IntoDecimal,
        width: impl IntoDecimal,
        height: impl IntoDecimal,
    ) -> Result<Self, Error> {
        Self::of(length, width, height, LengthUnit::In)
    }

    fn of(
        length: impl IntoDecimal,
        width: impl IntoDecimal,
        height: impl IntoDecimal,
        unit: LengthUnit,
    ) -> Result<Self, Error> {
        Self::new(
            [
                length.into_decimal(),
                width.into_decimal(),
                height.into_decimal(),
            ],
            unit,
        )
    }

    fn new(sides: [Result<Decimal, String>; 3], unit: LengthUnit) -> Result<Self, Error> {
        let name = match unit {
            LengthUnit::In => "inches",
            unit => unit.as_str(),
        };
        let [length, width, height] = sides.map(|side| match side {
            Ok(side) if side > Decimal::from(0) => Ok(side.normalized()),
            Ok(side) => Err(side.to_string()),
            Err(given) => Err(given),
        });
        match (length, width, height) {
            (Ok(length), Ok(width), Ok(height)) => Ok(Self {
                length,
                width,
                height,
                unit,
            }),
            (Err(given), ..) | (_, Err(given), _) | (.., Err(given)) => Err(Error::invalid(
                "A parcel's length, width and height must each be over 0.",
                format!(
                    "Dimensions::{name}(..) has a side of {given}: give each side over 0, as an integer, decimal text such as \"10.5\", or a Decimal"
                ),
            )),
        }
    }

    /// The length, in [`unit`](Self::unit)s.
    ///
    /// ```
    /// use laravel_shipping_calculator::Dimensions;
    ///
    /// assert_eq!(Dimensions::cm(30, 20, 10)?.length().to_string(), "30");
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub const fn length(&self) -> &Decimal {
        &self.length
    }

    /// The width, in [`unit`](Self::unit)s.
    ///
    /// ```
    /// use laravel_shipping_calculator::Dimensions;
    ///
    /// assert_eq!(Dimensions::cm(30, 20, 10)?.width().to_string(), "20");
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub const fn width(&self) -> &Decimal {
        &self.width
    }

    /// The height, in [`unit`](Self::unit)s.
    ///
    /// ```
    /// use laravel_shipping_calculator::Dimensions;
    ///
    /// assert_eq!(Dimensions::cm(30, 20, 10)?.height().to_string(), "10");
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub const fn height(&self) -> &Decimal {
        &self.height
    }

    /// The unit of the three sides.
    ///
    /// ```
    /// use laravel_shipping_calculator::{Dimensions, LengthUnit};
    ///
    /// assert_eq!(Dimensions::inches(12, 8, 4)?.unit(), LengthUnit::In);
    /// # Ok::<_, laravel_shipping_calculator::Error>(())
    /// ```
    #[must_use]
    pub const fn unit(&self) -> LengthUnit {
        self.unit
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn converts_exactly_and_compares_by_grams() {
        assert_eq!(Weight::oz(16).unwrap(), Weight::lb(1).unwrap());
        assert_eq!(Weight::kg("0.5").unwrap(), Weight::g(500).unwrap());
        assert!(
            Weight::lb(4).unwrap() < Weight::kg(2).unwrap(),
            "4 lb is 1814.36948 g"
        );
        assert_eq!(Weight::oz(1).unwrap().grams().to_string(), "28.349523125");

        let same: Weight = [Weight::kg(1).unwrap(), Weight::kg("0.25").unwrap()]
            .into_iter()
            .sum();
        assert_eq!(
            (same.value().to_string(), same.unit()),
            ("1.25".into(), MassUnit::Kg)
        );
        let mixed = Weight::kg(1).unwrap() + Weight::lb(1).unwrap();
        assert_eq!(
            (mixed.value().to_string(), mixed.unit()),
            ("1453.59237".into(), MassUnit::G)
        );
        assert_eq!(
            std::iter::empty::<Weight>().sum::<Weight>(),
            Weight::g(0).unwrap()
        );
    }

    #[test]
    fn refuses_what_isnt_a_weight_or_a_side() {
        let negative = Weight::kg(-1).unwrap_err();
        assert_eq!(negative.message(), "A weight must be 0 or more.");
        assert!(
            negative.to_string().contains("Weight::kg(-1)"),
            "{negative}"
        );
        let text = Weight::lb("1,2").unwrap_err();
        assert!(
            text.to_string()
                .contains(r#"Weight::lb("1,2") isn't a number"#),
            "{text}"
        );
        assert!(
            Weight::g(0).is_ok(),
            "an envelope may weigh nothing worth counting"
        );

        let flat = Dimensions::inches(12, 0, 4).unwrap_err();
        assert!(
            flat.to_string()
                .contains("Dimensions::inches(..) has a side of 0"),
            "{flat}"
        );
        assert!(Dimensions::cm(30, 20, "x").is_err());
    }

    #[test]
    fn keeps_its_units_in_json_and_checks_what_it_reads() {
        let weight = Weight::kg("1.20").unwrap();
        assert_eq!(
            serde_json::to_value(&weight).unwrap(),
            json!({ "value": "1.2", "unit": "kg" })
        );
        let back: Weight = serde_json::from_value(json!({ "value": "1.2", "unit": "kg" })).unwrap();
        assert_eq!(back.unit(), MassUnit::Kg);
        assert!(serde_json::from_value::<Weight>(json!({ "value": "-1", "unit": "g" })).is_err());

        let sides = Dimensions::cm(30, 20, 10).unwrap();
        let json = json!({ "length": "30", "width": "20", "height": "10", "unit": "cm" });
        assert_eq!(serde_json::to_value(&sides).unwrap(), json);
        assert_eq!(serde_json::from_value::<Dimensions>(json).unwrap(), sides);
        assert!(
            serde_json::from_value::<Dimensions>(
                json!({ "length": "0", "width": "1", "height": "1", "unit": "in" })
            )
            .is_err()
        );
    }
}
