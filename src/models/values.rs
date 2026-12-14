//! Money a rate may not have, in two nullable columns.

use laravel::db;
use laravel::model::FillValue;
use laravel_currency::{Currency, Money};
use serde::{Serialize, Serializer};

/// Money a rate may not have, such as its `free_over`, in two nullable columns:
/// `{field}_amount` and `{field}_currency`. Read it with [`money`](Self::money); its JSON is the
/// money, or `null`.
///
/// ```
/// use laravel_shipping_calculator::OptionalMoney;
/// use laravel_shipping_calculator::prelude::*;
///
/// let fifty = OptionalMoney::from(Some(Money::of("50.00", "GBP")?));
/// assert_eq!(fifty.money(), Some(Money::of("50.00", "GBP")?));
/// assert_eq!(OptionalMoney::default().money(), None);
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, db::Embed)]
pub struct OptionalMoney {
    pub(crate) amount: Option<i64>,
    pub(crate) currency: Option<Currency>,
}

impl OptionalMoney {
    /// The money, or `None`.
    ///
    /// ```
    /// use laravel_shipping_calculator::OptionalMoney;
    ///
    /// assert_eq!(OptionalMoney::default().money(), None);
    /// ```
    #[must_use]
    pub fn money(self) -> Option<Money> {
        Some(Money {
            amount: self.amount?,
            currency: self.currency?,
        })
    }
}

impl From<Option<Money>> for OptionalMoney {
    fn from(money: Option<Money>) -> Self {
        Self {
            amount: money.map(|money| money.amount),
            currency: money.map(|money| money.currency),
        }
    }
}

impl Serialize for OptionalMoney {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.money().serialize(serializer)
    }
}

impl FillValue<OptionalMoney> for Money {
    async fn fill(self) -> laravel::Result<OptionalMoney> {
        Ok(Some(self).into())
    }
}

impl FillValue<OptionalMoney> for Option<Money> {
    async fn fill(self) -> laravel::Result<OptionalMoney> {
        Ok(self.into())
    }
}
