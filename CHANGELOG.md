# Changelog

## Unreleased

- Your own rates: `ShippingZone::named(..)` with countries, regions, postcode patterns or
  everywhere, and `ShippingRate::flat`, `::by_weight` and `::by_price`, with free over, handling,
  days and a carrier. The most specific zone wins. Zones can be set in code too.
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
- Markup by percent and amount, rounding up to a multiple, and free shipping for live quotes.
- Live quotes are cached for `SHIPPING_CACHE_MINUTES`, and one server at a time asks a driver.
- `Shipping::fake()`, with `respond`, `fail` and assertions on what was quoted.
- Errors that answer 422, 409, 503 or 500, with a customer's message and a code for JSON clients.
- The `organization` feature: zones and rates per laravel-organization organization.
