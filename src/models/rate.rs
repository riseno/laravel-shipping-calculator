use laravel::db;
use laravel::model::{Draft, Hooks, model};
use laravel::time::Timestamp;
use laravel_currency::Money;
use serde::{Deserialize, Serialize};

use crate::integrations::organization::current_organization;
use crate::{OptionalMoney, Weight};

/// What a zone charges for one way to ship: a rule for the price, optionally free over an
/// amount, plus handling. Make one with [`ShippingRate::flat`], [`ShippingRate::by_weight`] or
/// [`ShippingRate::by_price`].
///
/// ```no_run
/// use laravel_shipping_calculator::prelude::*;
///
/// # async fn example(zone: ShippingZone) -> laravel::Result<()> {
/// for rate in zone.rates().get().await? {
///     println!("{}: {:?}, free over {:?}", rate.name, rate.rule, rate.free_over.money());
/// }
/// # Ok(()) }
/// ```
#[model(table = "shipping_rates", hooks)]
#[non_exhaustive]
pub struct ShippingRate {
    pub id: i64,
    pub zone_id: i64,
    /// Its zone's organization.
    #[default]
    pub organization_id: i64,
    /// The service, as the customer sees it, such as "Standard".
    pub name: String,
    /// Who carries it, if the merchant says.
    pub carrier: Option<String>,
    /// How its price is worked out, in a JSON column.
    pub rule: RateRule,
    /// The subtotal at or over which it's free, in `free_over_amount` and `free_over_currency`.
    #[embed]
    pub free_over: OptionalMoney,
    /// Added to the price, in `handling_amount` and `handling_currency`.
    #[embed]
    pub handling: OptionalMoney,
    /// The days it's estimated to take.
    pub days: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A new rate belongs to the current organization, unless the create names one.
impl Hooks for ShippingRate {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        if draft.get(Self::organization_id).is_none() {
            draft.set(Self::organization_id, current_organization());
        }
        Ok(())
    }
}

/// How a rate's price is worked out: one price, or the first band, by limit, that takes the
/// shipment. Above the last band the rate doesn't apply. Its JSON is tagged by `kind`.
///
/// ```
/// use laravel_shipping_calculator::RateRule;
/// use laravel_shipping_calculator::prelude::*;
///
/// let flat = RateRule::Flat { price: Money::of("4.99", "GBP")? };
/// assert_eq!(serde_json::to_value(&flat)?["kind"], "flat");
/// # Ok::<_, Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, db::Json)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RateRule {
    /// The same price for any shipment.
    Flat { price: Money },
    /// By the shipment's weight, its parcels' or its lines'.
    ByWeight { bands: Vec<WeightBand> },
    /// By the shipment's subtotal.
    ByPrice { bands: Vec<PriceBand> },
}

/// A weight band: shipments up to and including `up_to` cost `price`.
///
/// ```
/// use laravel_shipping_calculator::WeightBand;
/// use laravel_shipping_calculator::prelude::*;
///
/// let band = WeightBand { up_to: Weight::kg(2)?, price: Money::of("9.99", "GBP")? };
/// # Ok::<_, laravel_shipping_calculator::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeightBand {
    /// The most it takes, compared by grams.
    pub up_to: Weight,
    /// What it costs.
    pub price: Money,
}

/// A price band: subtotals up to and including `up_to` cost `price`.
///
/// ```
/// use laravel_shipping_calculator::PriceBand;
/// use laravel_shipping_calculator::prelude::*;
///
/// let band = PriceBand { up_to: Money::of("50.00", "GBP")?, price: Money::of("4.99", "GBP")? };
/// # Ok::<_, laravel_currency::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceBand {
    /// The most subtotal it takes.
    pub up_to: Money,
    /// What it costs.
    pub price: Money,
}
