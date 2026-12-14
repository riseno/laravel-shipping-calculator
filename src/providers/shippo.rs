//! The `shippo` driver: Shippo's live rates for a shipment, from `POST /shipments/`.

use laravel::container::Container;
use laravel::http::client;
use laravel::http::client::reqwest::redirect::Policy;
use laravel_currency::{Currency, Money};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::providers::RateProvider;
use crate::{Address, Error, Shipment, ShippingConfig, ShippingOption};

/// Shippo, with the key and endpoint of `ShippingConfig`. It has no `Debug`, so the key can't
/// be printed.
pub(crate) struct Shippo {
    key: String,
    endpoint: String,
}

impl Shippo {
    pub(crate) async fn new(app: Container) -> laravel::Result<Self> {
        let config = app.config().section::<ShippingConfig>();
        let key = config.shippo_key.as_deref().map(str::trim);
        let Some(key) = key.filter(|key| !key.is_empty()) else {
            return Err(Error::NotConfigured {
                driver: "shippo".to_owned(),
                variable: "SHIPPO_API_KEY".to_owned(),
            }
            .into());
        };
        Ok(Self {
            key: key.to_owned(),
            endpoint: config.shippo_endpoint.trim_end_matches('/').to_owned(),
        })
    }
}

impl RateProvider for Shippo {
    async fn rates(&self, shipment: &Shipment) -> Result<Vec<ShippingOption>, Error> {
        let body = body(shipment)?;
        // A 307 would send the addresses on to wherever it points.
        // ponytail: a transport per request, so a connection per uncached quote; a pooled
        // client in the container if Shippo's handshakes ever show.
        let response = client::post(format!("{}/shipments/", self.endpoint))
            .configure_transport(|transport| transport.redirect(Policy::none()))
            .header("Authorization", format!("ShippoToken {}", self.key))
            .accept_json()
            .json(body)
            .await
            // The client's error names the URL and why, never a header.
            .map_err(|error| {
                unavailable(format!(
                    "couldn't reach Shippo ({error}): Shippo is down, or SHIPPO_ENDPOINT is wrong"
                ))
            })?;
        let status = response.status().as_u16();
        if !response.successful() {
            // Not the body: Shippo's errors echo the addresses.
            let next = match status {
                300..=399 => "check SHIPPO_ENDPOINT",
                401 | 403 => "check SHIPPO_API_KEY",
                429 => "that's Shippo's rate limit: try again shortly",
                500.. => "Shippo is down: try again shortly",
                _ => "check the shipment's addresses and parcels",
            };
            return Err(unavailable(format!("Shippo answered {status}: {next}")));
        }
        let answer: Answer = response.json().map_err(|_| {
            unavailable(format!(
                "Shippo answered {status} with a body that isn't a shipment: check SHIPPO_ENDPOINT"
            ))
        })?;
        if answer.rates.is_empty() && !answer.messages.is_empty() {
            let messages: Vec<_> = answer
                .messages
                .iter()
                .map(|message| {
                    let source = message.source.as_deref().unwrap_or("Shippo");
                    format!("{source}: {}", message.text)
                })
                .collect();
            return Err(unavailable(format!(
                "Shippo answered no rates: {}",
                messages.join("; ")
            )));
        }
        let currency = shipment.subtotal.currency;
        answer
            .rates
            .into_iter()
            .filter_map(|rate| rate.option(currency).transpose())
            .collect()
    }
}

/// The shipment Shippo prices, or `Invalid` for one it can't.
fn body(shipment: &Shipment) -> Result<Value, Error> {
    let Some(origin) = &shipment.origin else {
        return Err(Error::invalid(
            "Shipping needs the address the order ships from.",
            "Shippo needs where the shipment leaves from: call Shipment::from(..), or set ShippingConfig::origin in with_config",
        ));
    };
    if shipment.parcels.is_empty() {
        return Err(Error::invalid(
            "Shipping needs the order's parcels.",
            "Shippo prices parcels, and the shipment has none: call Shipment::parcel(Parcel::new(..).dimensions(..))",
        ));
    }
    let parcels = shipment
        .parcels
        .iter()
        .enumerate()
        .map(|(i, parcel)| {
            let Some(size) = &parcel.dimensions else {
                return Err(Error::invalid(
                    "Shipping needs every parcel's size.",
                    format!(
                        "Shippo needs every parcel's size, and parcel {} has none: call Parcel::dimensions(..)",
                        i + 1
                    ),
                ));
            };
            Ok(json!({
                "length": size.length().to_string(),
                "width": size.width().to_string(),
                "height": size.height().to_string(),
                "distance_unit": size.unit().as_str(),
                "weight": parcel.weight.value().to_string(),
                "mass_unit": parcel.weight.unit().as_str(),
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({
        "address_from": address(origin),
        "address_to": address(&shipment.destination),
        "parcels": parcels,
        "async": false,
    }))
}

/// Shippo's address object, with the fields `address` has.
fn address(address: &Address) -> Value {
    let fields = [
        ("name", address.name.as_ref()),
        ("company", address.company.as_ref()),
        ("street1", address.line1.as_ref()),
        ("street2", address.line2.as_ref()),
        ("city", address.city.as_ref()),
        ("state", address.region.as_ref()),
        ("zip", address.postcode.as_ref()),
        ("country", Some(&address.country)),
        ("phone", address.phone.as_ref()),
        ("email", address.email.as_ref()),
    ];
    let fields: Map<_, _> = fields
        .into_iter()
        .filter_map(|(field, value)| Some((field.to_owned(), Value::from(value?.as_str()))))
        .collect();
    Value::Object(fields)
}

fn unavailable(reason: impl Into<String>) -> Error {
    Error::Unavailable {
        provider: "shippo".to_owned(),
        reason: reason.into(),
    }
}

/// What the driver reads of Shippo's shipment.
#[derive(Deserialize)]
struct Answer {
    rates: Vec<Rate>,
    #[serde(default)]
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Message {
    source: Option<String>,
    text: String,
}

#[derive(Deserialize)]
struct Rate {
    provider: String,
    servicelevel: ServiceLevel,
    estimated_days: Option<u32>,
    amount: String,
    currency: String,
    amount_local: Option<String>,
    currency_local: Option<String>,
}

#[derive(Deserialize)]
struct ServiceLevel {
    name: String,
    token: Option<String>,
}

impl Rate {
    /// The option at the price in `currency`: the local amount when it's in `currency`, else the
    /// amount, else none.
    fn option(self, currency: Currency) -> Result<Option<ShippingOption>, Error> {
        let code = currency.code();
        let amount = match (self.amount_local, self.currency_local) {
            (Some(amount), Some(local)) if local == code => amount,
            _ if self.currency == code => self.amount,
            _ => return Ok(None),
        };
        let price = Money::of(amount.as_str(), currency).map_err(|error| {
            unavailable(format!(
                "Shippo priced {} at {amount} {code}, which isn't money: {error}",
                self.servicelevel.name
            ))
        })?;
        let mut option = ShippingOption::new(self.servicelevel.name, price).carrier(self.provider);
        if let Some(token) = self.servicelevel.token {
            option = option.code(token);
        }
        option.days = self.estimated_days;
        Ok(Some(option))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    use laravel::Application;
    use laravel::container::resolve;
    use laravel::http::client::{self, FakeHandler, Request};
    use serde_json::{Value, json};

    use super::Shippo;
    use crate::common::{Logs, error};
    use crate::prelude::*;

    const KEY: &str = "shippo_test_s3cret";
    const ENDPOINT: &str = "https://shippo.test/";

    /// An application with Shippo's `key` and `endpoint`, which makes the driver as `Drivers`
    /// does.
    fn app(key: &str, endpoint: &str) -> Application {
        Application::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_envs([("SHIPPO_API_KEY", key), ("SHIPPO_ENDPOINT", endpoint)])
            .with_providers(|providers| {
                providers.add(ShippingServiceProvider::new());
            })
            .with_services(|services| {
                services.bind(Shippo::new);
            })
            .create()
    }

    fn money(amount: &str, currency: &str) -> Money {
        Money::of(amount, currency).unwrap()
    }

    /// Shippo's example: San Francisco 94117 to 94103, a 12 x 8 x 4 in, 2 lb parcel.
    fn shipment(subtotal: Money) -> Shipment {
        let to = Address::new("US")
            .name("Mrs. Hippo")
            .line1("965 Mission St")
            .line2("Ste 572")
            .city("San Francisco")
            .region("CA")
            .postcode("94103");
        let from = Address::new("US")
            .name("Mr. Hippo")
            .company("Shippo")
            .line1("215 Clayton St.")
            .city("San Francisco")
            .region("CA")
            .postcode("94117")
            .phone("+1 555 341 9393")
            .email("support@goshippo.com");
        let parcel =
            Parcel::new(Weight::lb(2).unwrap()).dimensions(Dimensions::inches(12, 8, 4).unwrap());
        Shipment::to(to, subtotal).from(from).parcel(parcel)
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/shippo/rates.json")).unwrap()
    }

    /// The driver's answer to `shipment` with Shippo faked by `shippo`, the requests it sent,
    /// and what it logged.
    async fn quote(
        shipment: &Shipment,
        shippo: impl Into<FakeHandler>,
    ) -> (Result<Vec<ShippingOption>, Error>, Vec<Request>, String) {
        let (logs, _capturing) = Logs::capture();
        let (answer, sent) = app(KEY, ENDPOINT)
            .scope(async || {
                let http = client::fake()
                    .prevent_stray_requests()
                    .with("https://shippo.test/*", shippo);
                let driver = resolve::<Shippo>().await.unwrap();
                (driver.rates(shipment).await, http.sent())
            })
            .await;
        (answer, sent, logs.text())
    }

    #[tokio::test]
    async fn sends_the_shipment_with_the_key() {
        let (answer, sent, _) = quote(&shipment(money("50.00", "USD")), fixture()).await;
        answer.unwrap();
        let [request] = sent.as_slice() else {
            panic!("one request, not {}", sent.len());
        };
        assert_eq!(request.method(), "POST");
        assert_eq!(request.url(), "https://shippo.test/shipments/");
        assert!(request.has_header("Authorization", "ShippoToken shippo_test_s3cret"));
        assert_eq!(
            request.data(),
            json!({
                "address_from": {
                    "name": "Mr. Hippo",
                    "company": "Shippo",
                    "street1": "215 Clayton St.",
                    "city": "San Francisco",
                    "state": "CA",
                    "zip": "94117",
                    "country": "US",
                    "phone": "+1 555 341 9393",
                    "email": "support@goshippo.com",
                },
                "address_to": {
                    "name": "Mrs. Hippo",
                    "street1": "965 Mission St",
                    "street2": "Ste 572",
                    "city": "San Francisco",
                    "state": "CA",
                    "zip": "94103",
                    "country": "US",
                },
                "parcels": [{
                    "length": "12",
                    "width": "8",
                    "height": "4",
                    "distance_unit": "in",
                    "weight": "2",
                    "mass_unit": "lb",
                }],
                "async": false,
            })
        );
    }

    #[tokio::test]
    async fn maps_the_rates_in_the_subtotals_currency() {
        let options = async |currency| {
            let shipment = shipment(money("50", currency));
            quote(&shipment, fixture()).await.0.unwrap()
        };
        let option = |service, price, carrier, code| {
            ShippingOption::new(service, price)
                .carrier(carrier)
                .code(code)
        };
        assert_eq!(
            options("USD").await,
            [
                option(
                    "Priority Mail",
                    money("7.58", "USD"),
                    "USPS",
                    "usps_priority"
                )
                .days(2),
                option(
                    "Ground Advantage",
                    money("5.35", "USD"),
                    "USPS",
                    "usps_ground_advantage"
                )
                .days(4),
                option("Ground", money("12.35", "USD"), "UPS", "ups_ground"),
            ]
        );
        assert_eq!(
            options("GBP").await,
            [option("Ground", money("9.80", "GBP"), "UPS", "ups_ground")],
            "the local amount, when it's in the subtotal's currency"
        );
        assert_eq!(options("JPY").await, [], "no rate in yen is no option");
    }

    #[tokio::test]
    async fn failures_name_shippo_and_the_status_never_the_key() {
        let mut too_precise = fixture();
        too_precise["rates"][0]["amount_local"] = json!("7.585");
        let no_rates = json!({
            "rates": [],
            "messages": [{ "source": "USPS", "code": "", "text": "The ZIP code isn't valid." }],
        });
        let failures: [(FakeHandler, &str); 7] = [
            (
                client::response()
                    .status(401)
                    .json(json!({ "detail": "Invalid token." }))
                    .into(),
                "Shippo answered 401: check SHIPPO_API_KEY",
            ),
            (
                429.into(),
                "Shippo answered 429: that's Shippo's rate limit",
            ),
            (500.into(), "Shippo answered 500: Shippo is down"),
            (client::failed_connection(), "couldn't reach Shippo"),
            (
                "<html>".into(),
                "Shippo answered 200 with a body that isn't a shipment",
            ),
            (
                too_precise.into(),
                "Shippo priced Priority Mail at 7.585 USD, which isn't money",
            ),
            (
                no_rates.into(),
                "Shippo answered no rates: USPS: The ZIP code isn't valid.",
            ),
        ];
        for (shippo, expected) in failures {
            let (answer, _, logs) = quote(&shipment(money("50.00", "USD")), shippo).await;
            let refusal = answer.unwrap_err();
            let Error::Unavailable { provider, reason } = &refusal else {
                panic!("not Unavailable: {refusal:?}");
            };
            assert_eq!(provider, "shippo");
            assert!(reason.contains(expected), "{reason}");
            assert!(
                logs.contains("shippo.test"),
                "the logs weren't captured: {logs}"
            );
            let said = format!("{refusal} {refusal:?} {} {logs}", refusal.message());
            assert!(!said.contains(KEY), "the key leaked: {said}");
        }
    }

    #[tokio::test]
    async fn refuses_a_shipment_it_cant_price_and_sends_nothing() {
        let quoted = shipment(money("50.00", "USD"));
        let mut no_origin = quoted.clone();
        no_origin.origin = None;
        let mut no_parcels = quoted.clone();
        no_parcels.parcels.clear();
        let mut no_size = quoted;
        no_size.parcels[0].dimensions = None;
        for (shipment, call) in [
            (no_origin, "call Shipment::from(..)"),
            (no_parcels, "call Shipment::parcel("),
            (no_size, "parcel 1 has none: call Parcel::dimensions(..)"),
        ] {
            let (answer, sent, _) = quote(&shipment, fixture()).await;
            let refusal = answer.unwrap_err();
            assert!(
                matches!(refusal, Error::Invalid { .. }) && refusal.to_string().contains(call),
                "{refusal:?}"
            );
            assert!(sent.is_empty(), "sent {sent:?}");
        }
    }

    /// Answers one request on `listener` with `response`, and sends on the request's head.
    fn serve(listener: TcpListener, response: String) -> mpsc::Receiver<String> {
        let (heard, head) = mpsc::channel();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut request = BufReader::new(&stream);
            let (mut lines, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
                lines += &line;
            }
            request.read_exact(&mut vec![0; length]).unwrap();
            heard.send(lines).unwrap();
            (&stream).write_all(response.as_bytes()).unwrap();
        });
        head
    }

    #[tokio::test]
    async fn doesnt_follow_a_redirect_with_the_addresses() {
        let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
        let location = format!("http://{}/", elsewhere.local_addr().unwrap());
        let rates = fixture().to_string();
        let followed = serve(
            elsewhere,
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{rates}",
                rates.len()
            ),
        );
        let shippo = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}", shippo.local_addr().unwrap());
        let asked = serve(
            shippo,
            format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        );
        let answer = app(KEY, &endpoint)
            .scope(async || {
                let driver = resolve::<Shippo>().await.unwrap();
                driver.rates(&shipment(money("50.00", "USD"))).await
            })
            .await;
        assert!(asked.try_recv().unwrap().starts_with("POST /shipments/"));
        assert!(followed.try_recv().is_err(), "it sent the shipment on");
        assert_eq!(
            answer.unwrap_err(),
            Error::Unavailable {
                provider: "shippo".to_owned(),
                reason: "Shippo answered 307: check SHIPPO_ENDPOINT".to_owned(),
            }
        );
    }

    #[tokio::test]
    async fn a_blank_key_isnt_configured() {
        let refused = app(" ", ENDPOINT)
            .scope(async || resolve::<Shippo>().await.err())
            .await
            .expect("a blank key is refused");
        assert_eq!(
            error(&refused),
            Error::NotConfigured {
                driver: "shippo".to_owned(),
                variable: "SHIPPO_API_KEY".to_owned(),
            }
        );
    }
}
