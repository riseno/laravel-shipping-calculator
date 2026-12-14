# API sketch

**This is the design from before the code, not the API as shipped.** The README and `docs/api.md`
describe what shipped, and they win wherever they differ. The sketch shows the public API on one
screen, the concepts it has and the ones it leaves out, and why.

## The whole package in one screen

```rust,ignore
use laravel_shipping_calculator::prelude::*;

// Setup: src/app.rs and .env
providers.add(ShippingServiceProvider::new());
// SHIPPING_DRIVER=shippo   SHIPPING_FALLBACK=rates   SHIPPO_API_KEY=shippo_live_...

// Own rates: zones, and what each charges
ShippingZone::named("UK").countries(["GB"])
    .rate(ShippingRate::flat("Standard", gbp("4.99")).days(3).free_over(gbp("50.00")))
    .rate(ShippingRate::by_weight("Express").up_to(Weight::kg(2)?, gbp("9.99")).up_to(Weight::kg(10)?, gbp("19.99")))
    .create().await?;
ShippingZone::named("London").postcodes("GB", ["E*", "N*", "SW*"]).rate(..).create().await?;  // the most specific zone wins

// The shipment: where to, what, and what it's worth
let shipment = Shipment::to(Address::new("GB").postcode("SW1A 1AA").city("London"), gbp("42.00"))
    .from(warehouse)                                              // default: ShippingConfig's origin
    .parcel(Parcel::new(Weight::kg("1.2")?).dimensions(Dimensions::cm(30, 20, 10)?))
    .free_shipping(pricing.free_shipping);                        // laravel-discount's free shipping

// Quotes: one line, sorted by price
let quotes = Shipping::quote(&shipment).await?;                  // the configured drivers, else the fallback
quotes.cheapest();  quotes.fastest();  quotes.find(&id);         // Option<&ShippingOption>
let quotes = Shipping::driver("shippo").quote(&shipment).await?;  // one driver by name
quotes.options[0];          // ShippingOption { id, provider, carrier, service, price: Money, days, .. }

// Checkout: is the chosen one still there, at that price?
let option = Shipping::confirm(&shipment, &chosen).await?;       // Err(PriceChanged), Err(OptionGone)

// Your own provider: impl RateProvider, then name it
ShippingServiceProvider::new().extend("easypost", async |_app| Ok(EasyPost::new(key)));

// Tests
let shipping = Shipping::fake().await;                           // live drivers answer from here
shipping.respond("shippo", [ShippingOption::new("Ground", usd("7.50")).carrier("UPS").days(3)]);
shipping.assert_quoted(|shipment| shipment.destination.country == "GB");
```

## Concepts, and only these

| Concept | What it is |
| --- | --- |
| `Shipment` | What the app asks about: a destination, an origin, parcels, lines, a subtotal and a free-shipping flag |
| `Address`, `Parcel`, `Line` | Where, what box, and what's in it |
| `Weight`, `Dimensions` | Exact amounts in named units: `g`, `kg`, `oz`, `lb`; `mm`, `cm`, `m`, `in` |
| `ShippingZone` | A model: where a set of rates applies, made of countries, regions and postcode patterns |
| `ShippingRate` | A model: what a zone charges: flat, by weight or by price, free over an amount, plus handling |
| `RateProvider` | A trait: anything that prices a shipment; the drivers `rates` (own rates), `shippo`, `fake` and yours |
| `Shipping` | The manager: picks the drivers by name or config, combines them, caches, falls back, confirms |
| `ShippingOption` | One way to ship: carrier, service, price as `Money`, estimated days and an opaque id |
| `Quotes` | Every option for a shipment, sorted, with the providers that failed |
| `ShippingConfig` | The settings, from `SHIPPING_*` and `SHIPPO_*` variables, plus zones in code |

Left out of pass 1: labels, tracking, returns, customs for international parcels, address
validation, carrier accounts, and multi-parcel packing (the app says what the parcels are). Where
they would go:

- **Labels**: a `labels/` module and a `shipping_labels` table (shipment, provider, the
  provider's rate reference, tracking number, label URL, status). `ShippingOption` would gain the
  provider's rate reference (Shippo's rate `object_id`), and `RateProvider` a second trait,
  `BuysLabels`, so a driver that only quotes stays as it is.
- **Tracking**: a `tracking/` module, a status column on `shipping_labels`, and a webhook route
  that a provider calls, with an event per status change through an outbox (that is state worth
  publishing).
- **Returns**: a label with the addresses swapped and a `return_of` column.

## Names, and why

- **`Shipping::quote(&shipment)`**: the owner's line. A *rate* is what the merchant charges in a
  zone; a *quote* is a price for one shipment. `Quotes` is sorted by price, so `options[0]` is
  the cheapest.
- **`Shipping::driver("shippo")`, `SHIPPING_DRIVER`**: Laravel's manager words, as
  `Mail::mailer(..)` and `MAIL_MAILER`. The own rates are a driver too, `rates`, so "own rates
  or Shippo or both" is one setting: `SHIPPING_DRIVER=rates,shippo`.
- **`SHIPPING_FALLBACK=rates`**: checkout never breaks on a provider's outage. When every driver
  failed (timed out, refused, answered with nothing), the fallback answers and
  `quotes.fallback` is `true`; the failures say which provider failed and why.
- **`RateProvider`**, with one method, `rates(&shipment)`: the owner's name. A driver returns its
  options; the manager does the rest (ids, markup, free shipping, sorting, the cache, the
  timeout), so a driver is a few lines.
- **`Shipment::to(destination, subtotal)`**: the two things every quote needs are the
  constructor's, so there's nothing to forget; the rest are setters. `.free_shipping(bool)`
  takes a bool so a cart passes `pricing.free_shipping` straight through.
- **`ShippingZone::named(..)`**, **`ShippingRate::flat(..)`, `::by_weight(..)`,
  `::by_price(..)`**: the three kinds Shopify and WooCommerce have, each with one constructor.
  `.free_over(money)` and `.handling(money)` go on any of them. The builder ends in `.create()`,
  and is awaitable too.
- **`.up_to(limit, price)`**: a band is "up to and including"; above the last band the rate
  doesn't apply, so a merchant who ships anything adds a last band with a big limit.
- **`Shipping::confirm(&shipment, &chosen)`**: the re-check at checkout. It returns the fresh
  option, which the order records; the one passed in may have come back from a browser.
- **`ShippingServiceProvider::new().extend(name, factory)`**, not `Shipping::extend(..)`
  (owner's decision 1 below): laravel-rust 0.3 has no hook for a package to collect drivers
  from other providers, and it asks that shared services be set up in their factories, not
  changed in `boot`. On the provider, every driver is known before boot, so boot can refuse a
  `SHIPPING_DRIVER` that names one nobody registered.
- **`Weight::kg("1.2")?`**: exact decimals, as `Money::of("4.99", "GBP")?`, never floats.

## Every public item

`✓` is in the foundation already; the rest is each later step's to build, with this signature.

### Setup

```rust,ignore
ShippingServiceProvider::new() -> Self                       // ✓ migrations, error rendering, boot check
    .extend(name, factory: async |Container| -> laravel::Result<impl RateProvider>) -> Self   // ✓
```

### Settings (`ShippingConfig`, ✓)

| Variable | Default | What it sets |
| --- | --- | --- |
| `SHIPPING_DRIVER` | `rates` | The drivers quotes come from: `rates`, `shippo`, `fake` or your own; a comma list is combined into one list |
| `SHIPPING_FALLBACK` | `rates` | The driver that answers when every one above failed; `none` for none |
| `SHIPPING_TIMEOUT` | `10` | Seconds each driver gets before it counts as failed: 1 to 60 |
| `SHIPPING_CACHE_MINUTES` | `10` | How long live quotes are kept, in the framework's cache; `0` turns it off; up to 1,440 |
| `SHIPPING_MARKUP_PERCENT` | none | Added to every live quote: 0 to 1,000 |
| `SHIPPING_MARKUP_AMOUNT` | none | Added after the percent, in the quote's currency: 0 or more |
| `SHIPPING_ROUND_TO` | none | Live quotes are rounded up to a multiple of it, such as `0.50` |
| `SHIPPO_API_KEY` | none | Shippo's API token; required when a driver is `shippo` |
| `SHIPPO_ENDPOINT` | `https://api.goshippo.com` | Shippo's origin, for a proxy or a test |

```rust,ignore
Application::configure().with_config(|config, _env| {      // src/app.rs
    let shipping = config.section_mut::<ShippingConfig>();  // already read from the variables
    shipping.origin = Some(Address::new("GB").postcode("M1 1AA"));   // the default Shipment::from(..)
    shipping.zones.push(ShippingZone::named("Everywhere").everywhere()
        .rate(ShippingRate::flat("Standard", Money::of("9.99", "GBP").expect("a price"))));
})
```

- Boot refuses settings out of range, a zone or rate that `.create()` would refuse, and a driver
  name nobody registered, each with an error that names the variable or the call to fix.
- `Debug` of the config prints `SHIPPO_API_KEY` as `[redacted]`. No error, log line or event
  carries it.
- Markup, rounding and the cache apply to live drivers: everything but `rates`, whose prices are
  the merchant's own already.

### Shipments (✓)

```rust,ignore
Shipment::to(destination: Address, subtotal: Money) -> Shipment
    .from(Address)  .parcel(Parcel)  .line(Line)  .free_shipping(bool)      // .parcel and .line repeat
Shipment fields: destination, origin: Option<Address>, parcels: Vec<Parcel>, lines: Vec<Line>,
    subtotal: Money, free_shipping: bool
shipment.weight() -> Option<Weight>                       // the parcels', else the lines' × quantity

Address::new(country) -> Address                          // ISO 3166-1 alpha-2, upper-cased
    .name(..) .company(..) .line1(..) .line2(..) .city(..) .region(..) .postcode(..) .phone(..) .email(..)
Address fields: country, name, company, line1, line2, city, region, postcode, phone, email   // Option<String> but country

Parcel::new(Weight) -> Parcel  .dimensions(Dimensions)
Line::new(id, quantity: impl TryInto<i64>, unit: Money) -> Line  .weight(Weight)   // quantity 1 to 1,000,000,000; weight per unit

Weight::g(v)  ::kg(v)  ::oz(v)  ::lb(v) -> Result<Weight>  // v: an integer, "1.2" or a Decimal; 0 or more
weight.value() -> &Decimal  .unit() -> MassUnit  .grams() -> Decimal       // exact: 1 lb = 453.59237 g
MassUnit::{G, Kg, Oz, Lb}                                  // compared and summed by grams
Dimensions::mm(l, w, h)  ::cm(..)  ::m(..)  ::inches(..) -> Result<Dimensions>   // over 0
dimensions.length() .width() .height() -> &Decimal  .unit() -> LengthUnit
LengthUnit::{Mm, Cm, M, In}
```

- Every type is `Serialize` and `Deserialize`, so a cart can keep a shipment in a session.
- A quote checks the shipment first (`Err(Invalid)`): a country that isn't two letters, a line
  in another currency than the subtotal's, a quantity out of range.
- Units stay as given: Shippo gets each parcel in its own units, so `Weight::lb(2)` is sent as
  `2 lb`. Bands compare by grams, so a band of `Weight::kg(2)` takes a parcel of `4 lb`.

### Own rates (✓ the models and builders, step 2 the rest)

```rust,ignore
ShippingZone::named(name) -> PendingZone                                       // ✓
PendingZone
    .countries(impl IntoIterator<Item = &str>)                                 // ["GB", "IE"]
    .regions(country, regions)                                                 // ("US", ["CA", "NV"])
    .postcodes(country, patterns)                                              // ("GB", ["SW*", "E1 6AN"])
    .everywhere()
    .rate(PendingRate)                                                         // repeatable
    .create() -> ShippingZone                                                  // or await it; Err(Invalid)
zone.add_rate(PendingRate) -> ShippingRate                                     // Err(Invalid)

ShippingRate::flat(name, price: Money) -> PendingRate                          // ✓
ShippingRate::by_weight(name) -> PendingRate  .up_to(Weight, Money)            // ✓ repeatable, ascending
ShippingRate::by_price(name) -> PendingRate  .up_to(Money, Money)              // ✓ on the subtotal
PendingRate .free_over(Money)  .handling(Money)  .days(u32)  .carrier(name)    // ✓

ShippingZone fields: id, organization_id, name, created_at, updated_at        // ✓
zone.areas: HasMany<ShippingZoneArea>  zone.rates: HasMany<ShippingRate>        // ✓
ShippingZoneArea fields: id, zone_id, organization_id, country, region, postcode   // ✓ "" is any
ShippingRate fields: id, zone_id, organization_id, name, carrier, rule: RateRule,
    free_over: OptionalMoney, handling: OptionalMoney, days, created_at, updated_at   // ✓
RateRule::{Flat { price }, ByWeight { bands: Vec<WeightBand> }, ByPrice { bands: Vec<PriceBand> }}   // ✓ JSON column
```

- **Checked at `.create()` and at boot** (`Err(Invalid)`): a name of 1 to 255 characters, at
  least one area, at least one band, ascending band limits, every price zero or more, and one
  currency across a rate's prices.
- **Which zone**: the most specific area that matches the destination wins: a postcode pattern,
  then a region, then a country, then everywhere. Zones in the database and in config compete
  together; a tie goes to the database, then the oldest (config: the first). Every rate of the
  winning zone that applies is an option.
- **Postcodes** match without case or spaces: exactly, or as a prefix ending in `*`
  (`SW*` takes `SW1A 1AA`).
- **A rate applies** when its currency is the subtotal's, and its band, if any, takes the
  shipment: a weight band needs a weight (`shipment.weight()`), a price band reads the subtotal.
  Its price is the band's or the flat price, plus handling; `free_over` (the subtotal at or over
  it) or `shipment.free_shipping` makes it 0.
- Config zones serve every organization; database zones serve their own.

### Quotes (✓ the types, step 4 the manager)

```rust,ignore
Shipping::quote(&Shipment) -> Quotes                     // the configured drivers, else the fallback
Shipping::driver(name) -> Driver  .quote(&Shipment) -> Quotes  .confirm(&Shipment, &ShippingOption) -> ShippingOption
Shipping::confirm(&Shipment, &ShippingOption) -> ShippingOption   // through the option's own provider
    // Err(PriceChanged { option, was, now }), Err(OptionGone { option }), Err(Unavailable { .. })

#[non_exhaustive] pub struct Quotes {                     // ✓
    pub options: Vec<ShippingOption>,                     // by price, then days (unknown last)
    pub failures: Vec<Failure>,                           // the drivers that didn't answer; not serialized
    pub fallback: bool,                                   // the fallback answered
}
quotes.cheapest()  .fastest()  .find(id) -> Option<&ShippingOption>                   // ✓
Failure { provider, reason }                              // ✓ the developer's words, never a secret

#[non_exhaustive] pub struct ShippingOption {             // ✓ Serialize and Deserialize
    pub id: String,                                       // set by the manager: same shipment, same id
    pub provider: String,                                 // the driver: "rates", "shippo", ..
    pub carrier: Option<String>,  pub service: String,  pub code: Option<String>,
    pub price: Money,  pub days: Option<u32>,
}
ShippingOption::new(service, price: Money) -> ShippingOption  .carrier(..)  .code(..)  .days(n)   // ✓ for drivers

pub trait RateProvider: Send + Sync + 'static {           // ✓
    fn rates(&self, shipment: &Shipment) -> impl Future<Output = Result<Vec<ShippingOption>, Error>> + Send;
}
```

- **Combining**: each driver in `SHIPPING_DRIVER` is asked at once, each within
  `SHIPPING_TIMEOUT`. Their options make one list. A driver that fails is a `Failure`, logged at
  `warn` with its reason, and the others' options still count.
- **Falling back**: when the list is empty and a driver failed, the fallback driver answers
  (unless it was one of them), and `quotes.fallback` is `true`. If it fails too, or there's none,
  `Err(Unavailable { provider, reason })` names the first provider that failed. Every driver
  answering with nothing is `Err(NoOptions)`.
- **Ids**: `option.id` is a hash of the shipment's fingerprint, the provider, the carrier and the
  code (else the service). The price isn't in it, so `confirm` can tell a price change from a
  gone option.
- **The fingerprint** is a SHA-256 of the organization, origin, destination, parcels and lines,
  not the subtotal or the free-shipping flag, so a coupon at checkout doesn't change the ids.
- **The cache**: a live driver's options are kept under `shipping:quotes:{driver}:{fingerprint}`
  for `SHIPPING_CACHE_MINUTES`, in the framework's cache (`CACHE_STORE=redis` or `database`
  shares it across servers). Only answers are cached, never failures. Live quotes are therefore
  keyed by where and what is shipped, not by the subtotal; free-over and free shipping apply
  after the cache.
- **Markup, then free shipping**: a live option's price gets `SHIPPING_MARKUP_PERCENT` (rounded
  up to the minor unit), then `SHIPPING_MARKUP_AMOUNT`, then is rounded up to a multiple of
  `SHIPPING_ROUND_TO`. `shipment.free_shipping` then makes every option 0 (owner's decision 2).
- **Confirm** re-quotes through `chosen.provider` (the cache answers when it can), finds
  `chosen.id`, and compares the price. The same price returns the fresh option; another is
  `Err(PriceChanged)`; no such id is `Err(OptionGone)`; the provider failing is
  `Err(Unavailable)`. There's no fallback in a confirm: a price the customer didn't see is never
  charged.

### Shippo (step 3)

The `shippo` driver posts the shipment to `POST {SHIPPO_ENDPOINT}/shipments/` with
`Authorization: ShippoToken {SHIPPO_API_KEY}` and `"async": false`, and makes each rate an option:
`provider` is the carrier ("USPS"), `servicelevel.name` the service, `servicelevel.token` the code,
`estimated_days` the days. It needs an origin, and parcels with dimensions; without them it fails
(`Invalid`, saying which call to add), and the fallback answers. A rate in the subtotal's currency
(`amount_local` or `amount`) is an option; others are left out. No rates, a refused key (401),
a rate limit (429) or Shippo's outage is a `Failure` whose reason names Shippo and the status, never
the key.

### Errors (✓)

`laravel_shipping_calculator::Error`, each saying what to do next, with a `message()` a customer
can read:

| Variant | Status | Customer message |
| --- | --- | --- |
| `Unavailable { provider, reason }` | 503 | Shipping can't be worked out right now. Please try again in a few minutes. |
| `NoOptions { country }` | 422 | We don't ship to this address. |
| `PriceChanged { option, was, now }` | 409 | The price of Express changed from £4.99 to £5.49. Please check and confirm. |
| `OptionGone { option }` | 409 | That shipping option is no longer available. Please choose another. |
| `UnknownDriver { name }` | 500 | Shipping isn't set up yet. |
| `NotConfigured { driver, variable }` | 500 | Shipping isn't set up yet. |
| `Invalid { reason, message }` | 422 | the reason, such as "The country must be a two-letter code, such as GB." |
| `Config`, `Money` | 500, 422 | as laravel-discount's |

`error.is_unavailable()` and the like test a `laravel::Error`, through the `ShippingError` trait.
A JSON request gets `{"message", "error", ..fields}`, and the developer's message is logged at
`debug`. The developer's messages name the fix: "set SHIPPING_FALLBACK=rates", "add a zone that
covers GB with ShippingZone::named(..)", "set SHIPPO_API_KEY".

### Events (none in pass 1)

Quoting changes no state, and it runs on every cart view, so a `ShippingQuoted` event would be
noise at volume; the choice is laravel-orders' to record, with the option `confirm` returned.
Without state worth publishing there's no outbox either. Labels and tracking (later) are state,
and get events then.

### Organizations (✓, feature `organization`)

Zones, areas and rates have an `organization_id`, 0 without the feature, set from
`Organization::current()` when they're made. Own rates look only at the current organization's
zones, plus the config zones; the fingerprint carries the organization, so two shops never share
a cached quote.

### Testing (step 4)

```rust,ignore
Shipping::fake() -> FakeShipping                           // this app's live drivers answer from it
fake.respond(driver, impl IntoIterator<Item = ShippingOption>) -> &FakeShipping
fake.fail(driver, reason) -> &FakeShipping                 // that driver fails: the fallback answers
fake.quoted() -> Vec<Shipment>                             // every quote and confirm asked
fake.assert_quoted(|&Shipment| -> bool)  .assert_quoted_times(n)  .assert_nothing_quoted()
```

- While faked, the cache is skipped, so a test's `respond` takes effect at once. `rates` isn't
  faked: a test makes zones with the builder.
- A faked driver with nothing to respond, and the `fake` driver (`SHIPPING_DRIVER=fake`, for
  local work without a key), answer two options in the subtotal's currency: `Standard`, 5.00 in 5
  days, and `Express`, 15.00 in 1 day, carrier `Fake`.
- Live Shippo tests run when `SHIPPO_TEST_API_KEY` is set (a `shippo_test_` key), and skip
  otherwise.

## Owner's decisions

1. **Where `extend` lives**: on `ShippingServiceProvider`, so every driver is registered before
   boot and boot can refuse an unknown `SHIPPING_DRIVER`.
2. **What free shipping zeroes**: every option, own rates and live ones, as Shopify does. The
   rule is one function in the manager.
3. **Events**: none in pass 1, and no outbox or console command.
4. **Nothing to offer**: `Err(NoOptions)`, a 422 with "We don't ship to this address.", not an
   empty list.
