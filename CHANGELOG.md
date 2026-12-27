# Changelog

## 0.4.0

Released on 2026-12-27.

Laravel Rust 0.7.0 support. 0.3 is for Laravel Rust 0.5.

- Builds on `laravel-rust =0.7.0`, `laravel-currency` 0.4 and, with the `organization` feature,
  `laravel-organization` 0.6. Forced changes: none; the public API is the same as 0.3.0.

## 0.3.0

Released on 2026-12-23.

Laravel Rust 0.5.0 support. 0.2 is for Laravel Rust 0.4.

- Builds on `laravel-rust =0.5.0`, `laravel-currency` 0.3 and, with the `organization` feature,
  `laravel-organization` 0.5. Forced changes: none; the public API is the same as 0.2.0.
- Laravel Rust 0.5 runs a write outside a transaction again after a dropped connection.
  `ShippingZone::add_rate` is the one such write, and a rate has no unique index (two rates may
  share a name), so a repeat after a connection that dropped past the commit adds the rate twice:
  look for the rate in `shipping_rates` before calling it again after a connection error. `ShippingZone::create`
  writes the zone, its areas and its rates in one transaction, so it is unaffected.

## 0.2.0

2026-12-20

Laravel Rust 0.4.0 support. 0.1 is for Laravel Rust 0.3.

- Builds on `laravel-rust =0.4.0`, `laravel-currency` 0.2 and, with the `organization` feature,
  `laravel-organization` 0.3.
- Forced changes: none. No code changed; the public API is the same as 0.1.
- `Registrar::builder` (new in Laravel Rust 0.4) isn't used: `ShippingServiceProvider::extend`
  stays, as the drivers depend on whether the app is in production.
- The package has no remember-me login, `RequestGuard` or `insert_or_ignore` call.

## 0.1.0

2026-12-14

Shipping costs for Laravel Rust: your own rates by zone, weight or price, and live carrier quotes
from Shippo or a provider of your own, combined into one list with ids that are the same on every
server, cached, checked again at checkout, and falling back to your own rates when a carrier is
down.

- Your own rates: `ShippingZone::named(..)` with countries, regions, postcode patterns (a whole
  postcode, a UK outward code such as `E1`, or a prefix such as `E1*`) or everywhere, and
  `ShippingRate::flat`, `::by_weight` and `::by_price`, with free over, handling, days and a
  carrier. The most specific zone wins. Zones can be set in code too.
- `Shipping::quote(&shipment)` asks every driver in `SHIPPING_DRIVER` at once, within
  `SHIPPING_TIMEOUT`, and combines their options into one list by price, with ids that are the
  same on every server. Your own rates answer when every driver fails.
- `Shipping::confirm(&shipment, &chosen)` checks the option at checkout: `PriceChanged` or
  `OptionGone`, answering 409. The fallback's option is confirmed only while the drivers have none.
- The `shippo` driver, from `SHIPPO_API_KEY`, which follows no redirect, and the `fake` driver,
  outside production.
- A driver's option under 0 or in another currency fails the driver; a service offered twice is
  offered once, at the cheaper price.
- Drivers of your own: `impl RateProvider`, named with `ShippingServiceProvider::new().extend(..)`.
  A driver's `NoOptions` is no option, not a failure.
- Markup by percent and amount, rounding up to a multiple, and free shipping for live quotes.
- Live quotes are cached for `SHIPPING_CACHE_MINUTES`, and one server at a time asks a driver.
- `Shipping::fake()`, with `respond`, `fail` and assertions on what was quoted.
- Errors that answer 422, 409, 503 or 500, with a customer's message and a code for JSON clients
  but on a 500, and a developer's message that says what to do: the zone and currencies of a
  zone with no rate in the basket's, `GB` for `UK`, the driver a name is a typo of.
- `Address` and `ShippingOption` can be fields of a `#[laravel::input]` struct, and a quote
  upper-cases a deserialized address's country, as `Address::new` does, and writes a postcode one
  way, so `m11ae` and `M1 1AE` share the options' ids and the cache.
- The `organization` feature: zones and rates per laravel-organization organization, as its
  scoped models, so a read or a write outside the organization's scope is refused.
