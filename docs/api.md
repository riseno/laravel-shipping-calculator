# Reference

Everything laravel-shipping-calculator makes public, by task. The [README](../README.md) shows each
task with an example; this page has the tables. `cargo doc --open` has every item with an example
of its own.

- [The prelude](#the-prelude)
- [Setup](#setup)
- [Settings](#settings)
- [Shipments](#shipments)
- [Your own rates](#your-own-rates)
- [Quotes](#quotes)
- [Drivers](#drivers)
- [Testing your app](#testing-your-app)
- [Errors](#errors)
- [The cache](#the-cache)
- [Tables](#tables)
- [Testing the crate](#testing-the-crate)

## The prelude

`use laravel_shipping_calculator::prelude::*;` brings `Address`, `Dimensions`, `Error`, `Line`,
`Parcel`, `Quotes`, `RateProvider`, `Shipment`, `Shipping`, `ShippingConfig`, `ShippingError`,
`ShippingOption`, `ShippingRate`, `ShippingServiceProvider`, `ShippingZone`, `ShippingZoneArea`
and `Weight`, plus laravel-currency's `Money` and `Currency`, and `ToSpan` for `5.seconds()`.
Everything else is at the crate's root: `RateRule`, `WeightBand`, `PriceBand`, `PendingZone`,
`PendingRate`, `ShippingZoneUpdate`, `ShippingZoneAreaUpdate`, `ShippingRateUpdate`,
`OptionalMoney`, `BandLimit`, `Driver`, `Failure`, `FakeShipping`, `IntoDecimal`, `MassUnit` and
`LengthUnit`.

## Setup

| Call | What it does |
| --- | --- |
| `ShippingServiceProvider::new()` | The provider: the settings, the drivers, the manager and the migration |
| `.extend(name, async \|app\| Ok(driver))` | Registers a driver of yours as `name`; a built-in name replaces that driver |

`providers.add(ShippingServiceProvider::new())` goes in `with_providers`, then `laravel migrate`
makes the [tables](#tables). Boot fails with `UnknownDriver`, `NotConfigured`, `Config` or
`Invalid` for a driver nobody registered, a `shippo` driver without `SHIPPO_API_KEY`, the `fake`
driver in production (`APP_ENV=production`, or no `APP_ENV`), a setting out of range, or a zone
in code that `.create()` would refuse. Shipping without the provider is `Config`, naming `ShippingServiceProvider`.

## Settings

| Variable | Field | Default | What it sets |
| --- | --- | --- | --- |
| `SHIPPING_DRIVER` | `drivers` | `rates` | The drivers quotes come from, a comma list combined into one list |
| `SHIPPING_FALLBACK` | `fallback` | `rates` | The driver that answers when every one above failed; `none` for none |
| `SHIPPING_TIMEOUT` | `timeout` | `10` | Seconds each driver gets before it counts as failed: 1 to 60 |
| `SHIPPING_CACHE_MINUTES` | `cache_for` | `10` | How long live quotes are kept; `0` turns it off; up to 1,440 |
| `SHIPPING_MARKUP_PERCENT` | `markup_percent` | none | Added to every live quote: 0 to 1,000 |
| `SHIPPING_MARKUP_AMOUNT` | `markup_amount` | none | Added after the percent, in the quote's currency: 0 or more |
| `SHIPPING_ROUND_TO` | `round_to` | none | Live quotes are rounded up to a multiple of it, such as `0.50` |
| `SHIPPO_API_KEY` | `shippo_key` | none | Shippo's API token; required when a driver is `shippo` |
| `SHIPPO_ENDPOINT` | `shippo_endpoint` | `https://api.goshippo.com` | Shippo's origin, for a proxy or a test |
| | `origin` | none | Where a shipment leaves from when it doesn't call `.from(..)` |
| | `zones` | none | Zones of your own rates set in code, for every organization |

Every field of `ShippingConfig` can be set in code, after the variables are read. Its `Debug`
prints the key as `[redacted]`.

```rust
use laravel::Application;
use laravel_shipping_calculator::prelude::*;

Application::configure().with_config(|config, _env| {
    let shipping = config.section_mut::<ShippingConfig>();
    shipping.drivers = vec!["rates".into(), "shippo".into()];
    shipping.origin = Some(Address::new("GB").postcode("M1 1AA"));
    shipping.zones.push(
        ShippingZone::named("Everywhere")
            .everywhere()
            .rate(ShippingRate::flat("Standard", Money::of("9.99", "GBP").expect("a price"))),
    );
});
```

## Shipments

| Call | What it does |
| --- | --- |
| `Shipment::to(address, subtotal)` | A shipment to `address`, of goods worth `subtotal` |
| `.from(address)` | Where it leaves from; else `ShippingConfig`'s `origin` |
| `.parcel(Parcel)` | Adds a parcel |
| `.line(Line)` | Adds an order line |
| `.free_shipping(bool)` | Makes every option 0 |
| `.weight()` | The parcels' weight, else the lines' weight times quantity, else `None` |
| `Address::new(country)` | An address in `country`, ISO 3166-1 alpha-2, upper-cased: `GB`, not `UK` |
| `.name` `.company` `.line1` `.line2` `.city` `.region` `.postcode` `.phone` `.email` | Its fields, each `(impl Into<String>)` |
| `Parcel::new(Weight)` | A parcel of that weight |
| `.dimensions(Dimensions)` | Its size; Shippo needs it |
| `Line::new(id, quantity, unit)` | An order line: `quantity` items at `unit` each |
| `.weight(Weight)` | One item's weight |
| `Weight::g` `::kg` `::oz` `::lb` | An exact weight, from an integer, a `Decimal` or a string: `Weight::kg("1.2")?` |
| `Dimensions::mm` `::cm` `::m` `::inches` | An exact length, width and height |

Weights and sizes keep the unit given, and compare by grams. A weight under 0, or a size of 0 or
less, is `Invalid`. Before any driver is asked a shipment is `Invalid` for a country that isn't
two upper-case letters (the destination's or the origin's), a subtotal under 0, a line in another
currency than the subtotal's, or a quantity outside 1 to 1,000,000,000. `UK` is two letters, so
it passes, finds no zone and is `NoOptions`, saying to use `GB`. A quote and a confirm upper-case
the countries and write each postcode one way, upper case with single spaces and, in the UK's
format, one space before the inward code, so `m11ae` and `M1 1AE` get the same options' ids and
one cache entry. `Shipment`, `Address`, `Parcel`, `Line`, `Weight` and `Dimensions` are
`Serialize` and `Deserialize`, and `Address` and `ShippingOption` can be fields of a
`#[laravel::input]` struct.

## Your own rates

The `rates` driver prices a shipment from the zones in the database and in `ShippingConfig`'s
`zones`.

| Call | What it does |
| --- | --- |
| `ShippingZone::named(name)` | A zone being made: a `PendingZone` |
| `.countries([..])` | Applies in these countries |
| `.regions(country, [..])` | Applies in these regions of `country`, such as `"CA"` |
| `.postcodes(country, [..])` | Applies at these postcodes of `country`: whole, an outward code, or a prefix ending in `*` |
| `.everywhere()` | Applies anywhere |
| `.rate(PendingRate)` | Adds a rate |
| `.create().await`, or `.await` | Checks it, then writes the zone, its areas and its rates in one transaction |
| `zone.add_rate(PendingRate).await` | Adds a rate to a saved zone |
| `ShippingRate::flat(name, price)` | One price for any shipment |
| `ShippingRate::by_weight(name)` | By the shipment's weight, in bands |
| `ShippingRate::by_price(name)` | By the subtotal, in bands |
| `.up_to(limit, price)` | A band: up to and including `limit` (a `Weight`, or `Money`) costs `price` |
| `.free_over(Money)` | 0 when the subtotal reaches it |
| `.handling(Money)` | Added to the price |
| `.days(u32)` | The days it takes |
| `.carrier(name)` | Who carries it |

**Which zone.** The most specific area that takes the destination wins: a postcode pattern, then a
region, then a country, then everywhere. A tie goes to the database's zone made first, then the
first zone in code. Postcodes match without case or spaces. A pattern ending in `*` is a prefix:
`E1*` takes `E1 6AN`, `E10 5NP` and `E1W 1AA`. Another is the whole postcode or, in the UK's
format (`GB`, `GG`, `IM` and `JE`), its outward code: `E1` takes `E1 6AN`, not `E10 5NP` or
`E1W 1AA`, and `750` doesn't take France's `75001`.

**Which rates.** Every rate of that zone in the subtotal's currency whose band, if it has bands,
takes the shipment. Above the last band a rate doesn't apply. The price is the flat price or the
band's, plus handling, then 0 when the subtotal reaches `free_over`. A zone with rates in other
currencies alone still wins, and offers nothing: `NoOptions`, naming the zone and its currencies.

**What `.create()` refuses**, as `Invalid`, naming the call: a name, once trimmed, of no
characters or over 255; no area; a country that isn't two letters; a blank region or postcode; a
`*` before a pattern's end; a band of the other kind, such as a `Weight` for `by_price`; a rate
by weight or price with no bands; prices in more than one currency; a price under 0; limits that
don't ascend. Boot checks the zones in code the same way. It can't refuse a zone whose rates
aren't in the carts' currency, as it doesn't know the carts.

The models are Laravel Rust models, with `update()`, whose `ShippingZoneUpdate`,
`ShippingZoneAreaUpdate` and `ShippingRateUpdate` have a setter per field, and `delete()`;
deleting a zone deletes its areas and rates.

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example(mut rate: ShippingRate) -> laravel::Result<()> {
rate.update().handling(Some(Money::of("1.50", "GBP")?)).days(Some(2)).await?;
# Ok(()) }
```

With the `organization` feature, a read without its scope is refused, inside an organization or
not: `ShippingZone::query()`, `find` and `zone.rates()` with `UnscopedQuery`. Inside one, a change
to another organization's zone, area or rate is refused with `CrossTenantWrite`. Read with
`ShippingZone::scoped()`, a relation with `.filter(ShippingRate::tenant_scope())`, the zones of
no organization with `.filter(ShippingZone::organization_id.eq(0))`, and across organizations
with `without_organization_scope(async { .. })`.

| Model | Fields |
| --- | --- |
| `ShippingZone` | `id`, `organization_id`, `name`, `created_at`, `updated_at`; `areas`, `rates` |
| `ShippingZoneArea` | `id`, `zone_id`, `organization_id`, `country`, `region`, `postcode`: upper case, `""` for any |
| `ShippingRate` | `id`, `zone_id`, `organization_id`, `name`, `carrier`, `rule: RateRule`, `free_over`, `handling` (`OptionalMoney`), `days: Option<i64>`, `created_at`, `updated_at` |
| `RateRule` | `Flat { price }`, `ByWeight { bands: Vec<WeightBand> }`, `ByPrice { bands: Vec<PriceBand> }`; JSON tagged by `kind` |
| `WeightBand`, `PriceBand` | `up_to`, `price` |

## Quotes

| Call | Returns | What it does |
| --- | --- | --- |
| `Shipping::quote(&shipment)` | `Quotes` | Every driver in `SHIPPING_DRIVER` at once, combined, else the fallback |
| `Shipping::driver(name)` | `Driver` | One driver by name |
| `Shipping::confirm(&shipment, &chosen)` | `ShippingOption` | Asks `chosen.provider` again, and checks the option is there at its price |
| `driver.quote(&shipment)` | `Quotes` | That driver alone, with no fallback |
| `driver.confirm(&shipment, &chosen)` | `ShippingOption` | Confirms through that driver |

| `Quotes` | |
| --- | --- |
| `options` | Every option, by price, then known days before unknown, then days, then provider, carrier and service |
| `failures` | The drivers that failed, as `Failure { provider, reason }`; not serialized, as a reason can echo the address |
| `fallback` | Whether the fallback answered |
| `.cheapest()`, `.fastest()`, `.find(&id)` | `Option<&ShippingOption>` |

| `ShippingOption` | |
| --- | --- |
| `id` | The same for the same shipment, provider, carrier and service, whatever the price or subtotal |
| `provider` | The driver's name |
| `carrier` | Who carries it, if the driver says |
| `service` | Its name, such as `Express` |
| `code` | The provider's own name for the service, such as Shippo's service level token |
| `price` | `Money`, in the subtotal's currency |
| `days` | The days it takes, if known |
| `ShippingOption::new(service, price)` | An option, for a driver to return; `.carrier(..)`, `.code(..)`, `.days(..)` |

A quote asks each driver within `SHIPPING_TIMEOUT`. Live drivers' options, everything but
`rates`, get `SHIPPING_MARKUP_PERCENT`, then `SHIPPING_MARKUP_AMOUNT`, each rounded up, then are
rounded up to a multiple of `SHIPPING_ROUND_TO`. Free shipping then makes every option 0. A
driver that fails is logged at `warn`, naming it, and kept in `failures`. When none offered an option and one
failed, the fallback answers; when it fails too, or has nothing, the quote is `Unavailable`.
Every driver answering with nothing is `NoOptions`.

Build the shipment on the server, from the cart, as its subtotal and free shipping set the prices.
Throttle the route that quotes: each new address is a call to Shippo.

A confirm has no fallback. A `chosen.provider` that isn't in `SHIPPING_DRIVER` is `OptionGone`,
since the option came from the browser, and so is `SHIPPING_FALLBACK`'s while a driver has
options: the confirm asks the drivers first, as a quote would.

## Drivers

| Driver | Prices from | Needs |
| --- | --- | --- |
| `rates` | Your zones and rates, in the database and in code | The tables |
| `shippo` | Shippo's `POST /shipments/`, its rates in the subtotal's currency | `SHIPPO_API_KEY`; an origin, and every parcel's dimensions |
| `fake` | `Standard`, 5.00 in 5 days, and `Express`, 15.00 in 1 day, carrier `Fake`, in the subtotal's currency | An `APP_ENV` other than `production`, which is the default |
| yours | `impl RateProvider`, named with `.extend(name, ..)` | What its factory reads |

```rust
use laravel_shipping_calculator::prelude::*;

struct Pigeon;

impl RateProvider for Pigeon {
    async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        let price = Money::of("3.00", shipment.subtotal.currency)?;
        Ok(vec![ShippingOption::new("Pigeon post", price).carrier("Coo").days(2)])
    }
}
```

A driver returns its options in the subtotal's currency; `Ok(vec![])`, or `Err(Error::NoOptions
{ .. })` with its reason, is having nothing to offer, and any other error is the driver failing. Its reason is logged and kept in `Failure`, so it names the
provider and never a secret. An option under 0 or in another currency fails the driver too, and a
service offered twice is offered once, at the cheaper price. The factory runs once per quote.

Shippo's failures say what to do, such as "Shippo answered 401: check SHIPPO_API_KEY": a refused
key (401, 403), Shippo's rate limit (429), Shippo down (5xx) or unreachable, a redirect (3xx,
which it doesn't follow), a body that isn't a shipment, or no rates, with the carriers' messages.
The key is never in a message, a log line or `Debug`.

## Testing your app

`Shipping::fake().await` fakes every live driver for the rest of the test, and returns a
`FakeShipping`; a second fake starts a new record. Your own `rates` stay real.

| Call | What it does |
| --- | --- |
| `.respond(driver, [ShippingOption, ..])` | `driver` answers these options |
| `.fail(driver, reason)` | `driver` fails, with `reason` |
| `.quoted()` | Every shipment quoted or confirmed since the fake, as the drivers got it |
| `.assert_quoted(\|shipment\| ..)` | Panics, listing what was quoted, unless one matches |
| `.assert_quoted_times(n)` | Panics unless `n` were |
| `.assert_nothing_quoted()` | Panics unless none was |

A faked driver that wasn't told answers as the `fake` driver does. Markup still applies; nothing is
cached.

The `shippo` driver sends through `laravel::http::client`, so `client::fake()` tests the driver
itself, with any `SHIPPO_API_KEY`. A body Shippo answers with, in the subtotal's currency:

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example(shipment: Shipment) -> laravel::Result<()> {
let http = laravel::http::client::fake().with(
    "api.goshippo.com/*",
    serde_json::json!({ "rates": [{
        "provider": "USPS",
        "servicelevel": { "name": "Ground Advantage", "token": "usps_ground_advantage" },
        "estimated_days": 5,
        "amount": "7.50",
        "currency": "USD",
    }] }),
);
let quotes = Shipping::driver("shippo").quote(&shipment).await?;
assert_eq!(quotes.options[0].code.as_deref(), Some("usps_ground_advantage"));
# Ok(()) }
```

## Errors

The async calls return a `laravel::Error` that carries the package's `Error`.
`error.is_price_changed()` and the other checks of `ShippingError`, in the prelude, say which it
is; `Error::from_laravel(&error)` gets it back to match on its fields. `Display` is the
developer's message, which says what to do next; `message()` is the customer's; `code()` is the
name a client gets.

| Variant | Status | `code` | Customer's `message()` | When |
| --- | --- | --- | --- | --- |
| `Unavailable { provider, reason }` | 503 | `unavailable` | Shipping can't be worked out right now. Please try again in a few minutes. | No driver answered, nor the fallback |
| `NoOptions { country, reason }` | 422 | `no_options` | We don't ship to this address. | Every driver answered, with nothing |
| `PriceChanged { option, was, now }` | 409 | `price_changed` | The price of Express changed from £4.99 to £5.49. Please check and confirm. | A confirm found another price |
| `OptionGone { option }` | 409 | `option_gone` | That shipping option is no longer available. Please choose another. | A confirm didn't find the option |
| `UnknownDriver { name, advice }` | 500 | `unknown_driver` | Shipping isn't set up yet. | No driver is registered by the name |
| `NotConfigured { driver, variable }` | 500 | `not_configured` | Shipping isn't set up yet. | A driver lacks a setting, such as `SHIPPO_API_KEY` |
| `Invalid { reason, message }` | 422 | `invalid` | `reason`, such as "The country must be a two-letter code, such as GB." | A shipment, zone or rate the call can't take |
| `Config { setting, message }` | 500 | `config` | Shipping isn't set up yet. | A setting out of range, or no provider |
| `Money(laravel_currency::Error)` | 422 | `money` | laravel-currency's message | Money laravel-currency refused |

Returned from a handler with `?`, an error answers its status. A request that expects JSON and is
refused with a 4xx or a 503 gets the customer's message, the code and the error's fields, even
with `APP_DEBUG=false`, as the customer can fix the shipment or try again; the developer's message
is logged at `debug`, and the framework logs a 503's at `error` too. A 500 gets the framework's
own answer, as it's the app's to fix. Every provider down answers
`{"message": "Shipping can't be worked out right now. Please try again in a few minutes.", "error": "unavailable"}`.

```json
{
  "message": "The price of Express changed from £4.99 to £5.49. Please check and confirm.",
  "error": "price_changed",
  "option": "Express",
  "was": { "amount": 499, "currency": "GBP" },
  "now": { "amount": 549, "currency": "GBP" }
}
```

`Unavailable`'s `provider` and `reason`, `NoOptions`' `reason`, `UnknownDriver`'s `advice` and
`Invalid`'s developer's `message` are left out of the body, as they may echo the customer's
address or the app's setup.

## The cache

A live driver's options are kept in the framework's cache under
`shipping:quotes:{driver}:{currency}:{fingerprint}` for `SHIPPING_CACHE_MINUTES`. The fingerprint
is the SHA-256 of the organization, the origin, the destination, the parcels and the lines, not
the subtotal or free shipping, so markup and free shipping apply after the cache. Your own `rates`,
which read the subtotal, aren't cached.

The first server to miss takes the lock `{key}:lock` and asks the driver; the others wait for its
answer, up to `SHIPPING_TIMEOUT`, then count the driver as failed and log it at `debug`, as the
server that asked logs the `warn`. A failure is never kept, and a
cache that fails is logged at `warn` and costs a call to the driver. With `CACHE_STORE=database`
or `redis` the servers share it; with `memory`, each has its own.

## Tables

| `shipping_zones` | |
| --- | --- |
| `id` | |
| `organization_id` | `0` without the `organization` feature; indexed |
| `name` | |
| `created_at`, `updated_at` | |

| `shipping_zone_areas` | |
| --- | --- |
| `id` | |
| `zone_id` | `shipping_zones.id`, deleted with it |
| `organization_id` | The zone's |
| `country` | Two letters, upper case; `""` for any |
| `region` | Up to 64, upper case; `""` for any |
| `postcode` | Up to 32, upper case without spaces, maybe ending in `*`; `""` for any |
| | Unique on zone, country, region and postcode; indexed on organization and country |

| `shipping_rates` | |
| --- | --- |
| `id` | |
| `zone_id` | `shipping_zones.id`, deleted with it; indexed |
| `organization_id` | The zone's |
| `name`, `carrier` | `carrier` nullable |
| `rule` | `RateRule`'s JSON |
| `free_over_amount`, `free_over_currency` | Nullable: minor units and the currency |
| `handling_amount`, `handling_currency` | Nullable: minor units and the currency |
| `days` | Nullable |
| `created_at`, `updated_at` | |

## Testing the crate

Laravel Rust 0.4 builds with a database driver, so every command names one. On SQLite:

```sh
cargo test --all-features --features laravel/database-sqlite
```

CI also runs the suite on PostgreSQL 16 and MySQL 8.4. Each test makes a database of its own, so
the user needs permission to create one:

```sh
docker run -d --rm --name shipping-pg -e POSTGRES_PASSWORD=password -e POSTGRES_DB=shipping -p 5432:5432 postgres:16
TEST_DATABASE_URL=postgres://postgres:password@127.0.0.1:5432/shipping \
  cargo test --all-features --features laravel/database-postgres --lib --tests

docker run -d --rm --name shipping-mysql -e MYSQL_ROOT_PASSWORD=password -e MYSQL_DATABASE=shipping -p 3306:3306 mysql:8.4
TEST_DATABASE_URL=mysql://root:password@127.0.0.1:3306/shipping \
  cargo test --all-features --features laravel/database-mysql --lib --tests
```

`tests/shippo_live.rs` asks Shippo's test API with a test token, and passes saying so without
one, as CI has none:

```sh
SHIPPO_TEST_API_KEY=shippo_test_... cargo test --features laravel/database-sqlite --test shippo_live
```
