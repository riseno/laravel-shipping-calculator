# laravel-shipping-calculator

Shipping costs for [Laravel Rust](https://github.com/laravel/rust-framework): your own rates by
zone, weight or price, and live carrier quotes from Shippo or a provider of your own, combined into
one list, cached across servers, checked again at checkout, and falling back to your own rates when
a carrier is down.

## At a glance

```toml
laravel-shipping-calculator = { git = "https://github.com/riseno/laravel-shipping-calculator" }   # features: organization
```

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example(providers: &mut laravel::foundation::Providers, chosen: ShippingOption) -> laravel::Result<()> {
# let gbp = |amount| Money::of(amount, "GBP");
providers.add(ShippingServiceProvider::new());            // src/app.rs; then `laravel migrate`
// .env: SHIPPING_DRIVER=rates,shippo  SHIPPING_FALLBACK=rates  SHIPPO_API_KEY=...

ShippingZone::named("UK").countries(["GB"])
    .rate(ShippingRate::flat("Standard", gbp("4.99")?).days(3).free_over(gbp("50.00")?))
    .rate(ShippingRate::by_weight("Express").up_to(Weight::kg(2)?, gbp("9.99")?).days(1))
    .await?;
ShippingZone::named("London").postcodes("GB", ["E*", "N*", "SW*"])   // the most specific zone wins
    .rate(ShippingRate::flat("Courier", gbp("6.99")?).days(1))
    .await?;

let shipment = Shipment::to(Address::new("GB").postcode("SW1A 1AA"), gbp("42.00")?)
    .from(Address::new("GB").postcode("M1 1AA"))          // else ShippingConfig's origin
    .parcel(Parcel::new(Weight::kg("1.2")?).dimensions(Dimensions::cm(30, 20, 10)?));
let quotes = Shipping::quote(&shipment).await?;          // every driver at once, by price
let cheapest = quotes.cheapest();                        // and .fastest(), .find(&id)
let shippo = Shipping::driver("shippo").quote(&shipment).await?;   // one driver alone

let option = Shipping::confirm(&shipment, &chosen).await?;   // Err(PriceChanged), Err(OptionGone)
# Ok(()) }
```

Every type, method, error, setting and table is in the [reference](docs/api.md).

## Contents

- [Install](#install)
- [Your own rates](#your-own-rates)
- [Quote a shipment](#quote-a-shipment)
- [Confirm at checkout](#confirm-at-checkout)
- [Shippo](#shippo)
- [A driver of your own](#a-driver-of-your-own)
- [Test your app](#test-your-app)
- [Organizations](#organizations)
- [What the package decided](#what-the-package-decided)
- [Limits](#limits)
- [Many servers at once](#many-servers-at-once)
- [Testing the crate](#testing-the-crate)

## Install

```toml
[dependencies]
laravel-shipping-calculator = { git = "https://github.com/riseno/laravel-shipping-calculator" }
# laravel-shipping-calculator = { git = "https://github.com/riseno/laravel-shipping-calculator", features = ["organization"] }
```

The package isn't on crates.io, so it comes from git. `Money` and `Currency` come with the prelude;
an app that names laravel-currency itself gives it the version this package uses, `"0.1"`, so
there's one `Money`.

```rust,no_run
# use laravel::Application;
// src/app.rs
Application::configure().with_providers(|providers| {
    providers.add(laravel_shipping_calculator::ShippingServiceProvider::new());
});
```

```text
# .env: your own rates, and Shippo's beside them
SHIPPING_DRIVER=rates,shippo
SHIPPO_API_KEY=...
```

Then `laravel migrate`: the package keeps three tables,
`shipping_zones`, `shipping_zone_areas` and `shipping_rates`. It needs Laravel Rust 0.3 with a
database (SQLite, PostgreSQL or MySQL). Live quotes are kept in the framework's cache, so servers
share them with `CACHE_STORE=database` or `redis`.

Booting fails, with an error that names what to fix, for a driver nobody registered, a `shippo`
driver without `SHIPPO_API_KEY`, the `fake` driver in production, a setting out of range, or a
zone in code that `.create()` would refuse. The settings are in the
[reference](docs/api.md#settings).

## Your own rates

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example() -> laravel::Result<()> {
# let gbp = |amount| Money::of(amount, "GBP");
let uk = ShippingZone::named("UK")
    .countries(["GB"])
    .rate(ShippingRate::flat("Standard", gbp("4.99")?).days(3).free_over(gbp("50.00")?))
    .rate(
        ShippingRate::by_weight("Express")                // bands are "up to and including"
            .up_to(Weight::kg(2)?, gbp("9.99")?)
            .up_to(Weight::kg(10)?, gbp("19.99")?)
            .handling(gbp("1.00")?)                       // added to the band's price
            .carrier("Royal Mail")
            .days(1),
    )
    .create().await?;                                     // .create(), or await the builder
uk.add_rate(ShippingRate::by_price("Saver").up_to(gbp("20.00")?, gbp("3.99")?)).await?;

ShippingZone::named("US West").regions("US", ["CA", "NV", "OR", "WA"])
    .rate(ShippingRate::flat("Ground", Money::of("7.99", "USD")?)).await?;
ShippingZone::named("Rest of the world").everywhere()
    .rate(ShippingRate::flat("International", gbp("19.99")?)).await?;
# Ok(()) }
```

- **Which zone**: the most specific area that takes the destination wins: a postcode pattern,
  then a region, then a country, then everywhere. Every rate of that zone that applies is an
  option. A tie goes to the database's zone made first, then to the first zone in code.
- **Postcodes** match without case or spaces. A pattern ending in `*` is a prefix: `E1*` takes
  `E1 6AN`, `E10 5NP` and `E1W 1AA`. Another is the whole postcode or, in the UK's format (`GB`,
  `GG`, `IM`, `JE`), its outward code: `E1` takes `E1 6AN`, not `E10 5NP` or `E1W 1AA`.
- **A rate applies** when it's in the subtotal's currency and its band, if it has bands, takes
  the shipment: a weight band reads `shipment.weight()` (the parcels', else the lines'), a price
  band the subtotal. Above the last band the rate doesn't apply, so a merchant who ships anything
  adds a last band with a big limit.
- **A zone with no rate in the subtotal's currency** still wins, and offers nothing, though a wider
  zone has one: `NoOptions`, whose `Display` names the zone and its currencies. `.create()` can't
  refuse it, as it doesn't know the carts' currencies.
- **Its price** is the flat price or the band's, plus `.handling(..)`; `.free_over(..)`, when the
  subtotal reaches it, makes it 0.
- `.create()` checks before anything is written (`Invalid`, naming the call): a name of 1 to 255
  characters, at least one area, bands for a rate by weight or price, limits that ascend, prices
  of 0 or more, and one currency across a rate's prices.
- Zones and rates are models: change one with `update()`, delete one with `delete()`; a zone's
  areas and rates go with it.

Zones that every organization shares, or that ship with the app, can be set in code instead. They
compete with the database's, and boot checks them:

```rust,no_run
# use laravel::Application;
# use laravel_shipping_calculator::prelude::*;
Application::configure().with_config(|config, _env| {
    let shipping = config.section_mut::<ShippingConfig>();
    shipping.origin = Some(Address::new("GB").postcode("M1 1AA"));   // Shipment::from(..)'s default
    shipping.zones.push(
        ShippingZone::named("Everywhere")
            .everywhere()
            .rate(ShippingRate::flat("Standard", Money::of("9.99", "GBP").expect("a price"))),
    );
});
```

## Quote a shipment

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example() -> laravel::Result<()> {
# let gbp = |amount| Money::of(amount, "GBP");
let shipment = Shipment::to(Address::new("GB").postcode("SW1A 1AA").city("London"), gbp("42.00")?)
    .line(Line::new("TEE", 2, gbp("21.00")?).weight(Weight::g(250)?))   // weight per unit
    .free_shipping(false);                                // laravel-discount's pricing.free_shipping

match Shipping::quote(&shipment).await {
    Ok(quotes) => {
        for option in &quotes.options {                   // by price, then days
            println!("{} {} in {:?} days", option.service, option.price, option.days);
        }
        if quotes.fallback { /* every driver failed, and your own rates answered */ }
    }
    Err(error) if error.is_no_options() => { /* "We don't ship to this address." */ }
    Err(error) => return Err(error),                      // Unavailable: a 503 for the customer
}
# Ok(()) }
```

- **Combining**: every driver in `SHIPPING_DRIVER` is asked at once, each within
  `SHIPPING_TIMEOUT`, and their options make one list. A driver that fails or is too slow is in
  `quotes.failures`, with why, and logged at `warn`, naming it; the others' options still count.
  `Json(quotes)` leaves `failures` out, as a reason can echo the address: give a client the names
  with `quotes.failures.iter().map(|failure| &failure.provider)`.
- **Falling back**: when no driver offered an option and one failed, the `SHIPPING_FALLBACK`
  driver answers (`rates` unless you say), and `quotes.fallback` is `true`. If it fails too, or
  has nothing to offer, the error is `Unavailable`, naming the first driver that failed. Every
  driver answering with nothing is `NoOptions`.
- **Ids**: `option.id` is the same for the same shipment, provider, carrier and service on every
  server, whatever the price or the subtotal, so a cart can keep it and a coupon doesn't change it.
- **Live quotes** are everything but `rates`. They get `SHIPPING_MARKUP_PERCENT`, then
  `SHIPPING_MARKUP_AMOUNT`, each rounded up, then are rounded up to a multiple of
  `SHIPPING_ROUND_TO`; then they're kept in the cache for `SHIPPING_CACHE_MINUTES`.
- **Free shipping** (`.free_shipping(true)`) makes every option 0, your rates and live ones.
- A shipment no quote can take is `Invalid` before any driver is asked: a country that isn't two
  upper-case letters, a line in another currency than the subtotal's, a quantity out of range.
- A country is ISO 3166-1 alpha-2: the United Kingdom is `GB`. `UK` isn't a code, but it's two
  letters, so it passes and finds no zone: `NoOptions`, whose `Display` says to use `GB`.
- `Shipment` and `ShippingOption` are `Serialize` and `Deserialize`, so a cart can keep them in a
  session. Weights and sizes stay in the units given, exact: `Weight::kg("1.2")?`, never floats.
- Build the shipment on the server, from the cart: its subtotal and free shipping set the prices,
  so never take a shipment from the request.
- Throttle the route that quotes, such as `.middleware(Throttle::per_minute(30))`: each new
  address is a call to Shippo, and Shippo's rate limit is your shop's.

## Confirm at checkout

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# fn cart_subtotal() -> laravel::Result<Money> { todo!() }
use laravel::prelude::{Json, Valid};

#[laravel::input]
#[validate(anyone)]
struct Checkout {
    address: Address,                // as the customer typed it
    chosen: ShippingOption,          // as the quote gave it, back from the browser
}

async fn checkout(Valid(input): Valid<Checkout>) -> laravel::Result<Json<ShippingOption>> {
    let shipment = Shipment::to(input.address, cart_subtotal()?);   // the subtotal from the cart
    let option = Shipping::confirm(&shipment, &input.chosen).await?;   // 409: PriceChanged, OptionGone
    // record `option` on the order
    Ok(Json(option))
}
```

- `Address` and `ShippingOption` can be fields of a `#[laravel::input]` struct, as here.
- It asks `chosen.provider` again, alone (the cache answers when it can), finds `chosen.id`, and
  compares the price. The same price returns the fresh option for the order to record.
- `PriceChanged { option, was, now }` and `OptionGone { option }` answer 409, with a message the
  customer can read: "The price of Express changed from £4.99 to £5.49. Please check and confirm."
  `error.is_price_changed()` and `error.is_option_gone()` tell them apart, to handle one yourself.
- There's no fallback in a confirm, so a price the customer didn't see is never charged. A
  provider that isn't one `SHIPPING_DRIVER` names is `OptionGone`, and so is `SHIPPING_FALLBACK`'s
  once the drivers have options again: the option came from the browser, and only a driver the
  quote would offer may price the order.
- `Shipping::driver("shippo").confirm(..)` confirms through one driver by name.

## Shippo

```text
SHIPPING_DRIVER=rates,shippo
SHIPPO_API_KEY=...                                       # a live token, or a shippo_test_ one
```

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example() -> laravel::Result<()> {
let shipment = Shipment::to(Address::new("US").city("San Francisco").region("CA").postcode("94103"), Money::of("50.00", "USD")?)
    .from(Address::new("US").city("San Francisco").region("CA").postcode("94117"))
    .parcel(Parcel::new(Weight::lb(2)?).dimensions(Dimensions::inches(12, 8, 4)?));
let quotes = Shipping::driver("shippo").quote(&shipment).await?;
let cheapest = quotes.cheapest();                         // such as USPS Ground Advantage
# Ok(()) }
```

- The driver posts the shipment to `{SHIPPO_ENDPOINT}/shipments/` and makes each rate an option:
  the carrier, the service level's name and token (`option.code`), and the estimated days.
- Each parcel goes in its own units, so `Weight::lb(2)` is sent as `2 lb`. Shippo needs an
  origin, and every parcel's dimensions: without them it fails with `Invalid`, saying which call
  to add, and sends nothing.
- A rate is an option when Shippo prices it in the subtotal's currency (its local amount, else
  its amount); others are left out, as the package converts no currency.
- A refused key, a rate limit, an outage or no rates is a failure whose reason names Shippo, the
  status and what to do: "Shippo answered 401: check SHIPPO_API_KEY". The key is never in an
  error, a log line or `Debug`.
- A redirect isn't followed, as it would take the addresses elsewhere: "Shippo answered 307:
  check SHIPPO_ENDPOINT".

## A driver of your own

```rust,no_run
# use laravel::Application;
use laravel_shipping_calculator::prelude::*;

struct Pigeon;

impl RateProvider for Pigeon {
    async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        if shipment.destination.country != "GB" {
            return Ok(Vec::new());                        // nothing to offer
        }
        let price = Money::of("3.00", shipment.subtotal.currency)?;
        Ok(vec![ShippingOption::new("Pigeon post", price).carrier("Coo").days(2)])
    }
}

Application::configure().with_providers(|providers| {
    // `_app` is the container, to read your settings from
    providers.add(ShippingServiceProvider::new().extend("pigeon", async |_app| Ok(Pigeon)));
});
// .env: SHIPPING_DRIVER=rates,pigeon
```

- A driver returns its options in the subtotal's currency, as `ShippingOption::new` makes them;
  the manager gives them ids, marks them up, applies free shipping, sorts them, caches them and
  times the driver out. An option under 0 or in another currency fails the driver; a service
  offered twice is offered once, at the cheaper price.
- An error is the driver failing: say why in words that name the provider and never a secret.
  `Ok(vec![])`, or `Err(Error::NoOptions { .. })`, is having nothing to offer.
- The factory runs once per quote. A name of a built-in driver replaces it.

## Test your app

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example(shipment: Shipment) -> laravel::Result<()> {
// with SHIPPING_DRIVER=shippo, and any SHIPPO_API_KEY for boot
let shipping = Shipping::fake().await;                    // no live driver is asked
let usd = |amount| Money::of(amount, "USD").unwrap();
shipping.respond("shippo", [ShippingOption::new("Ground", usd("7.50")).carrier("UPS").days(3)]);

let quotes = Shipping::quote(&shipment).await?;
shipping.assert_quoted(|shipment| shipment.destination.country == "US");
shipping.assert_quoted_times(1);

shipping.fail("shippo", "Shippo answered 503");           // your own rates answer, as the fallback
let quotes = Shipping::quote(&shipment).await?;
assert!(quotes.fallback);
# Ok(()) }
```

- While faked, a live driver answers what `respond` or `fail` says, else two options in the
  subtotal's currency: `Standard`, 5.00 in 5 days, and `Express`, 15.00 in 1 day, carrier `Fake`.
  Markup still applies; nothing is cached, so a `respond` takes effect at once.
- Your own `rates` aren't faked: make zones with the builder, in the test's database.
- `shipping.quoted()` is every shipment quoted or confirmed since the fake, as the drivers got it,
  and `assert_nothing_quoted()` checks there's none. The assertions panic listing what was.
- The `shippo` driver sends through `laravel::http::client`, so `client::fake()` tests it, and its
  failures, with no key that works:

  ```rust,no_run
  # use laravel_shipping_calculator::prelude::*;
  # async fn example(shipment: Shipment) -> laravel::Result<()> {
  // with any SHIPPO_API_KEY: the fake answers before Shippo would
  let http = laravel::http::client::fake().with("api.goshippo.com/*", 401);
  let refused = Shipping::driver("shippo").quote(&shipment).await.unwrap_err();
  assert!(refused.is_unavailable());                    // "Shippo answered 401: check SHIPPO_API_KEY"
  # Ok(()) }
  ```

  A body Shippo would answer with is in [the reference](docs/api.md#testing-your-app).
- `SHIPPING_DRIVER=fake` answers those two options without the fake, for local work without a key.
  Production, `APP_ENV=production` or no `APP_ENV`, has no `fake` driver, unless you extend one
  by that name.

## Organizations

With the `organization` feature, each laravel-organization organization has zones and rates of its
own. The app sets laravel-organization up as its README says:

```toml
laravel-organization = "0.2"
```

```rust,ignore
// src/app.rs
providers.add(OrganizationServiceProvider::<User>::new());
providers.add(ShippingServiceProvider::new());
// src/models/user.rs
impl HasOrganizations for User {}
// src/routes.rs: IdentifyOrganization makes the request's organization current
route.middleware((Authenticate, IdentifyOrganization)).group(|route| { /* the shop's admin */ });
```

```rust,no_run
# #[cfg(feature = "organization")]
# mod example {
# use laravel_shipping_calculator::prelude::*;
use laravel_organization::{BelongsToTenant, Organization};   // BelongsToTenant has scoped()

# async fn example(shop: Organization, shipment: Shipment) -> laravel::Result<()> {
// In a request IdentifyOrganization resolved: the current organization's zones
ShippingZone::named("UK").countries(["GB"])
    .rate(ShippingRate::flat("Standard", Money::of("4.99", "GBP")?)).await?;
for zone in ShippingZone::scoped().get().await? {
    let rates = zone.rates().filter(ShippingRate::tenant_scope()).get().await?;
}

// A guest in the shop's storefront, with no organization current
let quotes = shop.execute(|| Shipping::quote(&shipment)).await?;
# Ok(()) }
# }
```

- Zones, areas and rates get the current organization's id when they're made, and a rate added
  with `zone.add_rate(..)` its zone's. Outside any organization it's 0, as without the feature, so
  turning it on needs no migration.
- Your own rates look only at the current organization's zones and rates, plus the zones in
  code, which serve every organization: a rate or area made with `create()` in another
  organization's zone is never offered to it. Check a zone id from a request with
  `Scoped<ShippingZone>`. Live quotes are cached by organization, so two shops never share one.
- The three models are laravel-organization's scoped models. A read without its scope is
  refused, inside an organization or not: `ShippingZone::query()`, `find` and `zone.rates()` with
  `UnscopedQuery`. Inside one, a change to another organization's zone, area or rate is refused
  with `CrossTenantWrite`. Read with `ShippingZone::scoped()`, a relation with
  `.filter(ShippingRate::tenant_scope())`, the zones of no organization with
  `.filter(ShippingZone::organization_id.eq(0))`, and across organizations, on purpose, with
  `ShippingZone::without_organization_scope()` or `without_organization_scope(async { .. })`.

## What the package decided

These are the defaults the package chose. Most can be set.

- **Your own rates are the fallback**, `SHIPPING_FALLBACK=rates`, so checkout doesn't break when a
  carrier is down; `none` turns it off. A fallback with nothing to offer leaves the failure
  standing (`Unavailable`), as the driver that failed might ship there.
- **Free shipping zeroes every option**, your rates and live ones.
- **Nothing to offer is an error**, `NoOptions`, a 422 with "We don't ship to this address.", not
  an empty list.
- **Live quotes are kept 10 minutes**, by where and what is shipped and the currency, not the
  subtotal: free shipping applies after the cache, and your own rates aren't cached. A postcode
  is written one way first, so `m11ae` and `M1 1AE` share the entry and the options' ids.
- **Markup rounds up**, so a merchant's markup is never short by a fraction of a cent.
- **A named driver answers alone**: `Shipping::driver(..)` and `Shipping::confirm(..)` have no
  fallback.
- **Drivers are registered on the provider**, `ShippingServiceProvider::new().extend(..)`, so boot
  knows every one and refuses a `SHIPPING_DRIVER` nobody registered.
- **No events.** Quoting changes no state and runs on every cart view; the order records the
  option `confirm` returned.
- **Refusals answer HTTP 422** (the shipment), **409** (the chosen option changed) **or 503**
  (every provider down), and a wrong setting 500. A JSON request refused with a 4xx or a 503
  gets `{"message", "error", ..}`, with the plain `message` for a customer, even with
  `APP_DEBUG=false`; see [Errors](docs/api.md#errors).

## Limits

- Labels, tracking, returns, customs for international parcels, address validation, carrier
  accounts and packing items into parcels aren't in this version: the app says what the parcels
  are.
- **No currency conversion.** Your rates apply in their own currency, and a Shippo rate in another
  currency than the subtotal's is left out.
- **The cache doesn't know the subtotal.** A driver of yours that prices by the subtotal gets the
  answer cached for another subtotal; set `SHIPPING_CACHE_MINUTES=0` if you have one.
- **A quote doesn't hold a price.** Between the quote and the order a carrier can change it, and
  `confirm` says `PriceChanged`.

## Many servers at once

```rust,no_run
# use laravel_shipping_calculator::prelude::*;
# async fn example(shipment: Shipment) -> laravel::Result<()> {
// CACHE_STORE=database: carts on every server quote the same shipment at once, and Shippo is asked once
let (one, two) = tokio::join!(Shipping::quote(&shipment), Shipping::quote(&shipment));
assert_eq!(one?.options, two?.options);                   // the same options, under the same ids
# Ok(()) }
```

- A live driver's answer is kept under `shipping:quotes:{driver}:{currency}:{fingerprint}`. The
  first server to miss it takes the cache lock `{key}:lock` and asks the driver; the others wait
  for its answer, for up to `SHIPPING_TIMEOUT`, then count the driver as failed and log it at
  `debug`, as the server that asked logs the `warn`. A failure is never kept, and a cache that
  fails only costs the driver a call.
- Ids don't depend on the server or the price, so an option quoted on one server confirms on
  another.
- With the default `memory` store each server has its own cache, and asks once per window itself.
- `tests/distributed.rs` runs three servers on one database, with the database cache: twelve
  quotes at once get the same options under the same ids, and Shippo is asked once per cache
  window. `tests/checkout.rs` quotes on one server and confirms on another, around a price change
  and a rate deleted in between.

## Testing the crate

`cargo test --all-features --features laravel/database-sqlite` runs everything on SQLite.
[docs/api.md](docs/api.md#testing-the-crate) says how to run it on PostgreSQL and MySQL, as CI
does, and how to ask Shippo's test API.

## License

MIT.
