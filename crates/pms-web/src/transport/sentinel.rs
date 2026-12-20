//! The SENTINEL test (docs/PLAN.md A2): every request builder in
//! `pms_sources` runs with the key `SENTINEL-KEY-123`. The key may appear
//! only in a request to that provider's own origin, in its URL or headers,
//! never in a body and never in a request to the relay; and the transport's
//! binding refuses each keyed request when its purpose names another source.

use pms_core::{Gtin14, SourceId};
use pms_sources::relay::RelaySource;
use pms_sources::{
    HttpRequest, bestbuy, keepa, off, open_prices, relay, searchapi, serper, upcitemdb,
};

use super::Purpose;
use super::origin::{Refusal, check};

const SENTINEL: &str = "SENTINEL-KEY-123";
const TOKEN: &str = "RELAY-TOKEN-456";
const RELAY_ORIGIN: &str = "https://relay.example.test";

/// Where the key shows up in a request: its URL or a header value.
fn holds_key(request: &HttpRequest) -> bool {
    request.url.contains(SENTINEL)
        || request
            .headers
            .iter()
            .any(|(k, v)| k.contains(SENTINEL) || v.contains(SENTINEL))
}

fn gtins() -> Vec<Gtin14> {
    // UPC-A, EAN-13, a code with no 12-digit spelling, and a GTIN-8.
    [
        "00012345678905",
        "04006381333931",
        "09780306406157",
        "00000096385074",
    ]
    .into_iter()
    .map(|s| Gtin14::parse(s).unwrap())
    .collect()
}

/// A request, who it is for, and whether its builder takes the key.
struct Built {
    request: HttpRequest,
    provider: Option<SourceId>,
    keyed: bool,
}

fn keyless(request: Option<HttpRequest>, provider: SourceId) -> Option<Built> {
    Some(Built {
        request: request?,
        provider: Some(provider),
        keyed: false,
    })
}

fn keyed(request: Option<HttpRequest>, provider: SourceId) -> Option<Built> {
    Some(Built {
        request: request?,
        provider: Some(provider),
        keyed: true,
    })
}

/// Every request every builder can make, for every code above.
fn every_request() -> Vec<Built> {
    let mut all = Vec::new();
    for gtin in gtins() {
        for db in [
            off::Database::Food,
            off::Database::Products,
            off::Database::Beauty,
        ] {
            all.extend(keyless(off::request(db, &gtin), db.source()));
        }
        all.extend(keyless(open_prices::request(&gtin), SourceId::OpenPrices));
        all.extend(keyless(
            upcitemdb::trial_request(&gtin),
            SourceId::UpcItemDb,
        ));
        all.extend(keyed(
            upcitemdb::paid_request(&gtin, SENTINEL),
            SourceId::UpcItemDb,
        ));
        for (brand, model) in [
            (None, None),
            (Some("Acme"), Some("X 100")),
            (Some("Acme"), None),
        ] {
            all.extend(keyed(
                searchapi::shopping_request(SENTINEL, &gtin, brand, model),
                SourceId::SearchApi,
            ));
            all.extend(keyed(
                serper::shopping_request(SENTINEL, &gtin, brand, model),
                SourceId::Serper,
            ));
        }
        all.extend(keyed(
            Some(searchapi::kroger_request(SENTINEL, &gtin)),
            SourceId::SearchApi,
        ));
        all.extend(keyed(keepa::request(SENTINEL, &gtin), SourceId::Keepa));
        all.extend(keyed(bestbuy::request(SENTINEL, &gtin), SourceId::BestBuy));
        for source in [
            RelaySource::UpcItemDb,
            RelaySource::Keepa,
            RelaySource::BestBuy,
        ] {
            all.push(Built {
                request: relay::request(RELAY_ORIGIN, TOKEN, source, &gtin),
                provider: None,
                keyed: false,
            });
        }
    }
    all
}

const SOURCES: [SourceId; 10] = [
    SourceId::OpenFoodFacts,
    SourceId::OpenProductsFacts,
    SourceId::OpenBeautyFacts,
    SourceId::OpenPrices,
    SourceId::UpcItemDb,
    SourceId::SearchApi,
    SourceId::Serper,
    SourceId::Keepa,
    SourceId::BestBuy,
    SourceId::Typed,
];

#[test]
fn the_builders_made_requests() {
    let all = every_request();
    for source in [
        SourceId::OpenFoodFacts,
        SourceId::OpenProductsFacts,
        SourceId::OpenBeautyFacts,
        SourceId::OpenPrices,
        SourceId::UpcItemDb,
        SourceId::SearchApi,
        SourceId::Serper,
        SourceId::Keepa,
        SourceId::BestBuy,
    ] {
        assert!(all.iter().any(|b| b.provider == Some(source)), "{source:?}");
    }
    assert!(all.iter().any(|b| b.provider.is_none()), "no relay request");
    assert!(all.iter().filter(|b| b.keyed).count() >= 10);
}

#[test]
fn a_key_is_where_its_builder_puts_it_and_never_in_a_body() {
    for built in every_request() {
        assert_eq!(
            holds_key(&built.request),
            built.keyed,
            "{:?}",
            built.provider
        );
        if let Some(body) = &built.request.body {
            assert!(!body.contains(SENTINEL), "{:?}", built.provider);
        }
    }
}

#[test]
fn the_key_only_goes_with_requests_to_its_providers_origin() {
    for built in every_request().iter().filter(|b| holds_key(&b.request)) {
        let provider = built.provider.unwrap();
        // The provider's own origin, by the same parse the transport uses.
        let own = Purpose::Source(provider);
        let request = &built.request;
        if super::origin::source_origin(provider).is_some() {
            assert_eq!(check(request, &own), Ok(()), "{provider:?}");
        }
        // Whatever the purpose says, no other source's or the relay's.
        for other in SOURCES.into_iter().filter(|s| *s != provider) {
            assert!(
                check(request, &Purpose::Source(other)).is_err(),
                "{provider:?} as {other:?}"
            );
        }
        for origin in [
            RELAY_ORIGIN,
            "https://api.upcitemdb.com",
            "https://www.searchapi.io",
            "https://google.serper.dev",
        ] {
            let relay = Purpose::Relay {
                origin: origin.to_owned(),
            };
            assert!(
                check(request, &relay).is_err(),
                "{provider:?} to the relay at {origin}"
            );
        }
    }
}

#[test]
fn keepa_and_best_buy_keys_never_leave_through_the_browser() {
    for built in every_request() {
        if matches!(built.provider, Some(SourceId::Keepa | SourceId::BestBuy)) {
            for purpose in SOURCES.into_iter().map(Purpose::Source) {
                assert!(check(&built.request, &purpose).is_err(), "{purpose:?}");
            }
        }
    }
}

#[test]
fn relay_requests_carry_no_provider_key_and_pass_only_to_the_relay() {
    let relay = Purpose::Relay {
        origin: RELAY_ORIGIN.to_owned(),
    };
    for built in every_request().iter().filter(|b| b.provider.is_none()) {
        let request = &built.request;
        assert!(!holds_key(request));
        assert!(request.url.starts_with(RELAY_ORIGIN));
        assert_eq!(check(request, &relay), Ok(()));
        for source in SOURCES {
            assert!(check(request, &Purpose::Source(source)).is_err());
        }
    }
}

#[test]
fn a_keyed_request_aimed_at_the_relay_is_refused_for_its_key() {
    // Even when the origin matches, a provider key in a relay request is refused.
    let relay = Purpose::Relay {
        origin: RELAY_ORIGIN.to_owned(),
    };
    for url in [
        format!("{RELAY_ORIGIN}/v1/keepa/product?key={SENTINEL}"),
        format!("{RELAY_ORIGIN}/v1/x?apiKey={SENTINEL}"),
        format!("{RELAY_ORIGIN}/v1/x?api_key={SENTINEL}&gtin=1"),
    ] {
        let request = HttpRequest {
            method: pms_sources::Method::Get,
            url,
            headers: Vec::new(),
            body: None,
        };
        assert_eq!(check(&request, &relay), Err(Refusal::ProviderKeyToRelay));
    }
    for (name, value) in [("X-API-KEY", SENTINEL), ("user_key", SENTINEL)] {
        let request = HttpRequest {
            method: pms_sources::Method::Get,
            url: format!("{RELAY_ORIGIN}/v1/x"),
            headers: vec![(name.to_owned(), value.to_owned())],
            body: None,
        };
        assert_eq!(check(&request, &relay), Err(Refusal::ProviderKeyToRelay));
    }
}
