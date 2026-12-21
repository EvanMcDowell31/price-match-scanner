//! The lookup end to end, natively: a fake network, the memory store.

use std::cell::{Cell, RefCell};

use futures::FutureExt;
use futures::executor::block_on;
use futures::future::LocalBoxFuture;
use jiff::{SignedDuration, Timestamp};
use pms_core::{
    Cents, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product, ProductField, ProofForm,
    RetailerId, Seller, SourceId,
};
use pms_policy::{Outcome, table};
use pms_sources::{HttpRequest, SourceError};

use super::ids;
use super::report::{self, Clock, Found};
use super::run::{self, Env, Net, Sink};
use super::words;
use super::*;
use crate::store::memory::MemoryStore;
use crate::store::{
    KeyRecord, KeySource, ProductRecord, RelayAccess, Secret, SourceKey, Store, TypedPriceRecord,
};
use crate::transport::{Purpose, Reply, SendError};

const GADGET: &str = "00012345678905";
const OTHER: &str = "00009800895007";
const RELAY: &str = "https://relay.test.example";

const OFF: &str = "https://world.openfoodfacts.org/";
const OPF: &str = "https://world.openproductsfacts.org/";
const OBF: &str = "https://world.openbeautyfacts.org/";
const PRICES: &str = "https://prices.openfoodfacts.org/";
const SHOPPING: &str = "https://www.searchapi.io/api/v1/search?engine=google_shopping";
const KROGER: &str = "https://www.searchapi.io/api/v1/search?engine=kroger_product";
const BEST_BUY: &str = "https://relay.test.example/v1/bestbuy/";
const UPCITEMDB: &str = "https://relay.test.example/v1/upcitemdb/";
const KEEPA: &str = "https://relay.test.example/v1/keepa/";

const OFF_FOUND: &str = r#"{"status":1,"product":{"product_name":"Example Gadget","brands":"Example Brand","quantity":"1 unit","categories_tags":["en:gadgets"]}}"#;
const OFF_MISSING: &str = r#"{"status":0}"#;
const OPF_FOUND: &str =
    r#"{"status":1,"product":{"product_name":"Example Lamp","brands":"Lamp Co"}}"#;
const PRICES_FOUND: &str = r#"{"items":[
    {"price":19.49,"currency":"USD","date":"2026-12-18","price_per":"UNIT","location":{"osm_brand":"Walmart"}},
    {"price":17.99,"currency":"USD","date":"2026-12-17","price_per":"UNIT","location":{"osm_name":"Corner Shop"}}
]}"#;
const PRICES_EMPTY: &str = r#"{"items":[]}"#;
const SHOPPING_FOUND: &str = r#"{"shopping_results":[
    {"seller":"Amazon.com","price":"$24.99","product_link":"https://www.amazon.com/dp/B000TEST"},
    {"seller":"Gadget Barn","price":"$21.50","product_link":"javascript:alert(1)"}
]}"#;
const BEST_BUY_FOUND: &str = r#"{"source":"best_buy","fetched_at":"2026-12-19T14:00:00Z","cache":"miss","found":true,"product":{"gtin14":"00012345678905","name":"Example Gadget 2000","brand":"Example Brand","model":"EX-100","size":null,"color":null,"category":"Headphones","field_sources":[["name","best_buy"],["brand","best_buy"],["model","best_buy"],["category","best_buy"]]},"offers":[{"merchant_name":"Best Buy","merchant_domain":"bestbuy.com","seller":"first_party","price":2999,"shipping":null,"in_stock":"yes","channel":"online","url":"https://www.bestbuy.com/site/ex-100.p","observed_at":"2026-12-19T14:00:00Z","model":"EX-100","identity":"exact_gtin","deal_flags":[],"source":"best_buy"}],"attribution":"Best Buy"}"#;
const UPCITEMDB_MISSING: &str = r#"{"source":"upc_item_db","fetched_at":"2026-12-19T14:00:00Z","cache":"hit","found":false,"product":null,"offers":[],"attribution":"UPCitemdb"}"#;
const RATE_LIMITED: &str = r#"{"code":"rate_limited","message":"words"}"#;
const KROGER_FOUND: &str = r#"{"search_parameters":{"kroger_domain":"www.kroger.com"},"product":{"title":"Example Gadget","link":"https://www.kroger.com/p/example/0001234567890","price":22.49}}"#;

fn gtin(code: &str) -> Gtin14 {
    Gtin14::parse(code).unwrap()
}

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

fn t0() -> Timestamp {
    at("2026-12-19T15:00:00Z")
}

fn later(hours: i64) -> Timestamp {
    t0().checked_add(SignedDuration::from_hours(hours)).unwrap()
}

fn day_of(instant: Timestamp) -> jiff::civil::Date {
    report::local_day(instant, 0)
}

fn ok(body: &str) -> Result<Reply, SendError> {
    Ok(Reply {
        status: 200,
        headers: Vec::new(),
        body: body.to_owned(),
    })
}

fn status(status: u16, headers: &[(&str, &str)], body: &str) -> Result<Reply, SendError> {
    Ok(Reply {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        body: body.to_owned(),
    })
}

type Routes = Vec<(&'static str, Result<Reply, SendError>)>;

/// A network that answers by URL prefix (404 for anything else) and
/// records what was sent.
struct FakeNet {
    online: bool,
    routes: Routes,
    sent: RefCell<Vec<(String, Purpose)>>,
    scans: RefCell<Vec<u32>>,
}

impl FakeNet {
    fn new(routes: Routes) -> FakeNet {
        FakeNet {
            online: true,
            routes,
            sent: RefCell::new(Vec::new()),
            scans: RefCell::new(Vec::new()),
        }
    }

    fn offline() -> FakeNet {
        FakeNet {
            online: false,
            ..FakeNet::new(Vec::new())
        }
    }

    fn urls(&self) -> Vec<String> {
        self.sent
            .borrow()
            .iter()
            .map(|(url, _)| url.clone())
            .collect()
    }

    fn asked(&self, prefix: &str) -> bool {
        self.urls().iter().any(|url| url.starts_with(prefix))
    }
}

impl Net for FakeNet {
    fn online(&self) -> bool {
        self.online
    }

    fn begin_scan(&self, searchapi_calls: u32) {
        self.scans.borrow_mut().push(searchapi_calls);
    }

    fn send<'a>(
        &'a self,
        request: &'a HttpRequest,
        purpose: &'a Purpose,
    ) -> LocalBoxFuture<'a, Result<Reply, SendError>> {
        self.sent
            .borrow_mut()
            .push((request.url.clone(), purpose.clone()));
        let answer = self
            .routes
            .iter()
            .find(|(prefix, _)| request.url.starts_with(prefix))
            .map_or_else(|| status(404, &[], ""), |(_, answer)| answer.clone());
        async move { answer }.boxed_local()
    }
}

/// Found data in a cell, counting the updates.
struct CellSink {
    found: RefCell<Found>,
    updates: Cell<usize>,
    alive: bool,
}

impl CellSink {
    fn new(gtin: &Gtin14) -> CellSink {
        CellSink {
            found: RefCell::new(Found::new(gtin)),
            updates: Cell::new(0),
            alive: true,
        }
    }
}

impl Sink for CellSink {
    fn update(&self, change: &mut dyn FnMut(&mut Found)) {
        change(&mut self.found.borrow_mut());
        self.updates.set(self.updates.get() + 1);
    }

    fn alive(&self) -> bool {
        self.alive
    }
}

fn store_at(id: &str) -> LookupOptions {
    LookupOptions {
        store: Some(RetailerId::new(id).unwrap()),
        ..LookupOptions::default()
    }
}

fn clock(now: Timestamp) -> Clock {
    Clock {
        today: day_of(now),
        now,
        utc_offset_mins: 0,
    }
}

/// Runs one lookup and builds its report.
fn look_up(
    net: &FakeNet,
    store: &dyn Store,
    code: &str,
    options: &LookupOptions,
    now: Timestamp,
) -> (Report, CellSink) {
    let gtin = gtin(code);
    let sink = CellSink::new(&gtin);
    let env = Env {
        net,
        store,
        table: table(),
        now,
    };
    block_on(run::run(&env, &gtin, options, &sink));
    let report = report::build(&sink.found.borrow(), options, table(), &clock(now));
    (report, sink)
}

fn status_of(report: &Report, source: SourceId) -> &SourceStatus {
    report
        .sources
        .iter()
        .find(|status| status.source == source)
        .unwrap()
}

fn state(report: &Report, source: SourceId) -> SourceState {
    status_of(report, source).state.clone()
}

fn put_relay(store: &dyn Store) {
    block_on(store.put(&KeyRecord::Relay(RelayAccess {
        origin: RELAY.to_owned(),
        token: Secret::new("SENTINEL-TOKEN-123"),
    })))
    .unwrap();
}

fn put_key(store: &dyn Store, source: KeySource) {
    block_on(store.put(&KeyRecord::Source(SourceKey {
        source,
        key: Secret::new("SENTINEL-KEY-123"),
    })))
    .unwrap();
}

fn zero_key_routes() -> Routes {
    vec![(OFF, ok(OFF_FOUND)), (PRICES, ok(PRICES_FOUND))]
}

fn relay_routes() -> Routes {
    vec![
        (OFF, ok(OFF_FOUND)),
        (PRICES, ok(PRICES_EMPTY)),
        (SHOPPING, ok(SHOPPING_FOUND)),
        (BEST_BUY, ok(BEST_BUY_FOUND)),
        (UPCITEMDB, ok(UPCITEMDB_MISSING)),
        (KEEPA, status(429, &[("retry-after", "40")], RATE_LIMITED)),
    ]
}

#[test]
fn with_no_keys_it_asks_the_open_sources_and_saves_what_they_say() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let net = FakeNet::new(zero_key_routes());
    let (report, sink) = look_up(&net, store, GADGET, &store_at("best-buy"), t0());

    assert_eq!(net.urls().len(), 2, "{:?}", net.urls());
    assert!(net.asked(OFF) && net.asked(PRICES));
    assert_eq!(*net.scans.borrow(), vec![DEFAULT_SEARCHAPI_CALLS_PER_SCAN]);
    assert!(sink.updates.get() >= 3, "answers pass on one by one");
    assert!(report.finished);
    assert!(!report.offline);

    let cases = [
        (SourceId::OpenFoodFacts, SourceState::Found { offers: 0 }),
        (
            SourceId::OpenProductsFacts,
            SourceState::Skipped(words::OFF_KNEW_IT),
        ),
        (
            SourceId::OpenBeautyFacts,
            SourceState::Skipped(words::OFF_KNEW_IT),
        ),
        (
            SourceId::UpcItemDb,
            SourceState::NotSetUp(words::ADD_RELAY_OR_UPCITEMDB_KEY),
        ),
        (
            SourceId::BestBuy,
            SourceState::NotSetUp(words::ADD_RELAY_FOR_BEST_BUY),
        ),
        (SourceId::OpenPrices, SourceState::Found { offers: 2 }),
        (
            SourceId::SearchApi,
            SourceState::NotSetUp(words::ADD_SEARCHAPI_KEY),
        ),
        (
            SourceId::Serper,
            SourceState::NotSetUp(words::TURN_ON_SERPER),
        ),
        (SourceId::Keepa, SourceState::NotSetUp(words::ADD_RELAY)),
    ];
    assert_eq!(report.sources.len(), cases.len());
    for (source, want) in cases {
        assert_eq!(state(&report, source), want, "{source:?}");
    }
    assert_eq!(
        status_of(&report, SourceId::OpenPrices).attribution,
        pms_sources::attribution(SourceId::OpenPrices)
    );

    let identity = report.identity.as_ref().unwrap();
    assert_eq!(identity.product.name.as_deref(), Some("Example Gadget"));
    assert_eq!(identity.saved, None, "asked just now");
    assert_eq!(
        identity.credits,
        vec![pms_sources::attribution(SourceId::OpenFoodFacts)]
    );

    // Walmart is on Best Buy's list; the corner shop has no policy on file.
    assert_eq!(report.offers.len(), 1);
    let line = &report.offers[0];
    assert_eq!(line.offer.competitor.as_str(), "walmart");
    assert_eq!(line.competitor_name, "Walmart");
    assert!(line.verdict.is_some());
    assert_eq!(line.saved, None);
    assert!(line.id.as_str().starts_with("00012345678905/open_prices/"));
    assert_eq!(report.unknown_sellers.len(), 1);
    assert_eq!(
        report.unknown_sellers[0].offer.merchant_name.as_deref(),
        Some("Corner Shop")
    );
    assert!(report.notes.is_empty(), "{:?}", report.notes);
    assert_eq!(report.saved_from, Some(day_of(t0())));
    assert!(
        report
            .check_live
            .first()
            .is_some_and(|check| check.own_site && check.retailer.as_str() == "best-buy")
    );

    // Saved: the product with the sources asked, and the price list.
    let saved = block_on(store.product(&gtin(GADGET), t0()))
        .unwrap()
        .unwrap();
    assert_eq!(saved.record.sources_asked, vec![SourceId::OpenFoodFacts]);
    assert_eq!(saved.record.product.brand.as_deref(), Some("Example Brand"));
    let list = block_on(store.offers_from(&gtin(GADGET), SourceId::OpenPrices, t0()))
        .unwrap()
        .unwrap();
    assert_eq!(
        list.record.offers.len(),
        1,
        "only resolved offers are saved"
    );
}

#[test]
fn when_open_food_facts_misses_the_other_open_databases_are_asked() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let net = FakeNet::new(vec![
        (OFF, status(404, &[], OFF_MISSING)),
        (OPF, ok(OPF_FOUND)),
        (OBF, ok(OFF_MISSING)),
        (PRICES, ok(PRICES_EMPTY)),
    ]);
    let (report, _) = look_up(&net, store, GADGET, &LookupOptions::default(), t0());
    assert!(net.asked(OFF) && net.asked(OPF) && net.asked(OBF));
    assert_eq!(
        state(&report, SourceId::OpenFoodFacts),
        SourceState::NotFound
    );
    assert_eq!(
        state(&report, SourceId::OpenProductsFacts),
        SourceState::Found { offers: 0 }
    );
    assert_eq!(
        state(&report, SourceId::OpenBeautyFacts),
        SourceState::NotFound
    );
    assert_eq!(state(&report, SourceId::OpenPrices), SourceState::NotFound);
    let product = &report.identity.as_ref().unwrap().product;
    assert_eq!(product.name.as_deref(), Some("Example Lamp"));
    assert_eq!(
        product.field_sources,
        vec![
            (ProductField::Name, SourceId::OpenProductsFacts),
            (ProductField::Brand, SourceId::OpenProductsFacts),
        ]
    );
    // No store picked: no verdicts, and the report says so.
    assert_eq!(report.notes, vec![Note::PickStore]);

    // Asked once, not again while the product is saved.
    let net = FakeNet::new(Vec::new());
    let (again, _) = look_up(&net, store, GADGET, &LookupOptions::default(), later(1));
    assert!(!net.asked(OFF) && !net.asked(OPF) && !net.asked(OBF));
    assert_eq!(
        state(&again, SourceId::OpenProductsFacts),
        SourceState::Found { offers: 0 }
    );
    assert_eq!(
        state(&again, SourceId::OpenFoodFacts),
        SourceState::NotFound
    );
}

#[test]
fn fresh_saved_data_shows_with_its_age_and_is_not_asked_again() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let options = store_at("best-buy");
    look_up(
        &FakeNet::new(zero_key_routes()),
        store,
        GADGET,
        &options,
        t0(),
    );

    let net = FakeNet::new(Vec::new());
    let (report, _) = look_up(&net, store, GADGET, &options, later(1));
    assert!(net.urls().is_empty(), "{:?}", net.urls());
    let saved = report.identity.as_ref().unwrap().saved.unwrap();
    assert_eq!(saved.fetched_at, t0());
    assert!(!saved.stale);
    assert_eq!(
        state(&report, SourceId::OpenPrices),
        SourceState::Found { offers: 2 }
    );
    let status = status_of(&report, SourceId::OpenPrices);
    assert_eq!(status.saved.map(|saved| saved.stale), Some(false));
    assert_eq!(report.offers.len(), 1);
    assert_eq!(
        report.offers[0].saved.map(|saved| saved.fetched_at),
        Some(t0())
    );
    // The unknown seller isn't saved, but this session still remembers it.
    assert_eq!(report.unknown_sellers.len(), 1);
    assert!(report.finished);
}

#[test]
fn offline_shows_saved_data_marked_stale_and_new_items_need_the_network() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let options = store_at("best-buy");
    let (online, _) = look_up(
        &FakeNet::new(zero_key_routes()),
        store,
        GADGET,
        &options,
        t0(),
    );
    let id = online.offers[0].id.clone();

    // Seven hours on, Open Prices' six hours are up: stale, still shown.
    let net = FakeNet::offline();
    let (report, _) = look_up(&net, store, GADGET, &options, later(7));
    assert!(net.urls().is_empty());
    assert!(net.scans.borrow().is_empty());
    assert!(report.offline);
    assert!(report.finished);
    assert_eq!(state(&report, SourceId::OpenPrices), SourceState::Offline);
    assert_eq!(
        state(&report, SourceId::OpenFoodFacts),
        SourceState::Found { offers: 0 }
    );
    let line = &report.offers[0];
    assert_eq!(line.id, id, "ids hold across lookups");
    let saved = line.saved.unwrap();
    assert!(saved.stale);
    assert_eq!(saved.fetched_at, t0());
    assert!(line.verdict.is_some(), "verdicts work offline");
    assert!(!report.identity.as_ref().unwrap().saved.unwrap().stale);
    assert_eq!(report.saved_from, Some(day_of(t0())));
    assert_eq!(
        offline_banner(report.saved_from),
        "Offline — showing saved data from 2026-12-19"
    );
    assert!(!report.notes.contains(&Note::NeedsNetwork));

    let (new, _) = look_up(&net, store, OTHER, &options, later(7));
    assert!(net.urls().is_empty());
    assert_eq!(new.identity, None);
    assert!(new.offers.is_empty());
    assert_eq!(new.notes, vec![Note::NeedsNetwork]);
    assert_eq!(new.saved_from, None);
    assert_eq!(offline_banner(new.saved_from), crate::app::OFFLINE);
    assert_eq!(state(&new, SourceId::OpenFoodFacts), SourceState::Offline);
}

#[test]
fn a_failed_source_leaves_its_saved_prices_on_show() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let options = store_at("best-buy");
    look_up(
        &FakeNet::new(zero_key_routes()),
        store,
        GADGET,
        &options,
        t0(),
    );
    let net = FakeNet::new(vec![(PRICES, status(503, &[], ""))]);
    let (report, _) = look_up(&net, store, GADGET, &options, later(7));
    assert!(net.asked(PRICES));
    assert!(!net.asked(OFF), "the product is fresh");
    assert_eq!(
        state(&report, SourceId::OpenPrices),
        SourceState::Failed(SourceError::Unavailable)
    );
    assert_eq!(report.offers.len(), 1);
    assert!(report.offers[0].saved.unwrap().stale);
    assert!(report.finished);
}

#[test]
fn the_relay_and_the_users_keys_are_asked_when_set_up() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    put_relay(store);
    put_key(store, KeySource::SearchApi);
    let options = LookupOptions {
        best_buy: true,
        ..store_at("best-buy")
    };
    let net = FakeNet::new(relay_routes());
    let (report, _) = look_up(&net, store, GADGET, &options, t0());

    // Model from Best Buy; the rest from Open Food Facts, first in order.
    let product = &report.identity.as_ref().unwrap().product;
    assert_eq!(product.name.as_deref(), Some("Example Gadget"));
    assert_eq!(product.model.as_deref(), Some("EX-100"));
    assert!(
        product
            .field_sources
            .contains(&(ProductField::Model, SourceId::BestBuy))
    );
    assert!(
        product
            .field_sources
            .contains(&(ProductField::Name, SourceId::OpenFoodFacts))
    );

    // SearchApi searched by brand and model once the identity settled.
    let shopping = net
        .urls()
        .into_iter()
        .find(|url| url.starts_with(SHOPPING))
        .unwrap();
    assert!(shopping.contains("EX-100"), "{shopping}");
    for (url, purpose) in net.sent.borrow().iter() {
        let want = if url.starts_with(RELAY) {
            Purpose::Relay {
                origin: RELAY.to_owned(),
            }
        } else if url.starts_with(SHOPPING) {
            Purpose::Source(SourceId::SearchApi)
        } else if url.starts_with(PRICES) {
            Purpose::Source(SourceId::OpenPrices)
        } else {
            Purpose::Source(SourceId::OpenFoodFacts)
        };
        assert_eq!(*purpose, want, "{url}");
    }
    assert!(!net.asked(KROGER), "Kroger isn't the store or on its list");

    assert_eq!(
        state(&report, SourceId::Keepa),
        SourceState::Failed(SourceError::RateLimited {
            retry_after: Some(40)
        })
    );
    assert_eq!(
        state(&report, SourceId::Keepa).words(),
        "rate limited, try again in 40 s"
    );
    assert_eq!(state(&report, SourceId::UpcItemDb), SourceState::NotFound);
    assert_eq!(
        state(&report, SourceId::BestBuy),
        SourceState::Found { offers: 1 }
    );
    assert_eq!(
        state(&report, SourceId::SearchApi),
        SourceState::Found { offers: 2 }
    );
    assert_eq!(
        state(&report, SourceId::Serper),
        SourceState::NotSetUp(words::TURN_ON_SERPER)
    );
    assert!(report.finished);

    // Amazon has a verdict; the barn has none, and its bad link is gone.
    let amazon = report
        .offers
        .iter()
        .find(|line| line.offer.competitor.as_str() == "amazon")
        .unwrap();
    assert!(amazon.verdict.is_some());
    assert_eq!(amazon.offer.source, SourceId::SearchApi);
    let barn = &report.unknown_sellers[0];
    assert_eq!(barn.offer.merchant_name.as_deref(), Some("Gadget Barn"));
    assert_eq!(barn.offer.url, None);

    // The product's time is Best Buy's answer's, so its fields go in 72 h.
    let saved = block_on(store.product(&gtin(GADGET), t0()))
        .unwrap()
        .unwrap();
    assert_eq!(saved.record.fetched_at, at("2026-12-19T14:00:00Z"));
    for source in [
        SourceId::OpenFoodFacts,
        SourceId::UpcItemDb,
        SourceId::BestBuy,
    ] {
        assert!(saved.record.sources_asked.contains(&source), "{source:?}");
    }
    let best_buy = block_on(store.offers_from(&gtin(GADGET), SourceId::BestBuy, t0()))
        .unwrap()
        .unwrap();
    assert_eq!(best_buy.record.fetched_at, at("2026-12-19T14:00:00Z"));
    assert!(
        block_on(store.offers_from(&gtin(GADGET), SourceId::Keepa, t0()))
            .unwrap()
            .is_none(),
        "a failure saves nothing"
    );

    // Best Buy switched off: what it said before is no longer shown.
    let net = FakeNet::new(relay_routes());
    let (report, _) = look_up(&net, store, GADGET, &store_at("best-buy"), later(1));
    assert!(!net.asked(BEST_BUY));
    assert_eq!(
        state(&report, SourceId::BestBuy),
        SourceState::NotSetUp(words::TURN_ON_BEST_BUY)
    );
    assert!(
        report
            .offers
            .iter()
            .all(|line| line.offer.source != SourceId::BestBuy)
    );
}

#[test]
fn kroger_is_searched_only_where_it_matters() {
    let run_with = |options: LookupOptions| {
        let memory = MemoryStore::new();
        let store: &dyn Store = &memory;
        put_key(store, KeySource::SearchApi);
        let mut routes = zero_key_routes();
        routes.push((SHOPPING, ok(SHOPPING_FOUND)));
        routes.push((KROGER, ok(KROGER_FOUND)));
        let net = FakeNet::new(routes);
        let (report, _) = look_up(&net, store, GADGET, &options, t0());
        (net.asked(KROGER), report)
    };
    let kroger = LookupOptions {
        kroger_search: true,
        ..store_at("kroger")
    };
    let (asked, report) = run_with(kroger.clone());
    assert!(asked);
    assert!(
        matches!(state(&report, SourceId::SearchApi), SourceState::Found { offers } if offers >= 2)
    );
    let off = LookupOptions {
        kroger_search: false,
        ..kroger.clone()
    };
    assert!(!run_with(off).0);
    let one_call = LookupOptions {
        searchapi_calls_per_scan: 1,
        ..kroger.clone()
    };
    assert!(!run_with(one_call).0);
    let (asked, report) = run_with(LookupOptions {
        searchapi_calls_per_scan: 0,
        ..kroger
    });
    assert!(!asked);
    assert_eq!(
        state(&report, SourceId::SearchApi),
        SourceState::NotSetUp(words::ALLOW_SEARCHAPI_CALLS)
    );
}

#[test]
fn searches_that_cost_the_user_wait_for_someone_to_listen() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    put_key(store, KeySource::SearchApi);
    let mut routes = zero_key_routes();
    routes.push((SHOPPING, ok(SHOPPING_FOUND)));
    let net = FakeNet::new(routes);
    let gtin = gtin(GADGET);
    let sink = CellSink {
        alive: false,
        ..CellSink::new(&gtin)
    };
    let env = Env {
        net: &net,
        store,
        table: table(),
        now: t0(),
    };
    block_on(run::run(&env, &gtin, &LookupOptions::default(), &sink));
    assert!(net.asked(OFF));
    assert!(!net.asked(SHOPPING));
}

#[test]
fn a_field_the_user_typed_survives_a_new_lookup() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let mut product = Product::bare(gtin(GADGET));
    product.name = Some("My gadget".to_owned());
    product.field_sources = vec![(ProductField::Name, SourceId::Typed)];
    block_on(store.put(&ProductRecord::new(product, t0(), Vec::new()))).unwrap();

    let net = FakeNet::new(zero_key_routes());
    let (report, _) = look_up(&net, store, GADGET, &LookupOptions::default(), t0());
    assert!(net.asked(OFF), "Open Food Facts was never asked");
    let product = &report.identity.as_ref().unwrap().product;
    assert_eq!(product.name.as_deref(), Some("My gadget"));
    assert_eq!(product.brand.as_deref(), Some("Example Brand"));
    let saved = block_on(store.product(&gtin(GADGET), t0()))
        .unwrap()
        .unwrap();
    assert_eq!(saved.record.product.name.as_deref(), Some("My gadget"));
    assert!(
        saved
            .record
            .product
            .field_sources
            .contains(&(ProductField::Name, SourceId::Typed))
    );
}

#[test]
fn codes_that_get_no_lookup_fetch_nothing_and_say_why() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let cases = [
        (
            "09912345678909",
            CodeKind::Refused("This is a coupon, not a product."),
        ),
        ("09780306406157", CodeKind::Book),
        ("00212345000007", CodeKind::of(&gtin("00212345000007"))),
    ];
    for (code, kind) in cases {
        let net = FakeNet::new(zero_key_routes());
        let (report, _) = look_up(&net, store, code, &store_at("best-buy"), t0());
        assert!(net.urls().is_empty(), "{code}: {:?}", net.urls());
        assert!(net.scans.borrow().is_empty());
        assert_eq!(report.code, kind);
        assert!(report.finished);
        assert!(report.identity.is_none());
        let why = match kind {
            CodeKind::Book => words::NOT_FOR_BOOKS,
            _ => words::NOT_FOR_THIS_CODE,
        };
        assert!(
            report
                .sources
                .iter()
                .all(|status| status.state == SourceState::Skipped(why))
        );
        match kind {
            CodeKind::Book => {
                assert_eq!(report.notes, vec![Note::Book]);
                assert!(!report.check_live.is_empty(), "books get check-live links");
            }
            CodeKind::Refused(why) => {
                assert_eq!(report.notes, vec![Note::Refused(why)]);
                assert!(report.check_live.is_empty());
            }
            CodeKind::Retail => panic!("{code} is looked up"),
        }
    }
}

fn typed(gtin: &Gtin14, id: &str, price: i64, proof: ProofForm) -> TypedPriceRecord {
    TypedPriceRecord {
        id: id.to_owned(),
        gtin14: gtin.clone(),
        offer: Offer {
            competitor: RetailerId::new("target").unwrap(),
            merchant_name: Some("Target".to_owned()),
            seller: Seller::FirstParty,
            price: Cents(price),
            shipping: None,
            in_stock: InStock::Yes,
            channel: OfferChannel::Online,
            url: Some("https://www.target.com/p/example".to_owned()),
            observed_at: t0(),
            model: None,
            identity: IdentityBasis::UserAsserted,
            deal_flags: Vec::new(),
            source: SourceId::Typed,
        },
        proof,
        saved_at: t0(),
    }
}

#[test]
fn typed_prices_get_verdicts_with_their_own_proof() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let gtin = gtin(GADGET);
    block_on(store.put(&typed(&gtin, "t-1", 1500, ProofForm::Screenshot))).unwrap();
    let options = store_at("best-buy");
    let (report, _) = look_up(
        &FakeNet::new(zero_key_routes()),
        store,
        GADGET,
        &options,
        t0(),
    );
    let line = report
        .offers
        .iter()
        .find(|line| line.offer.source == SourceId::Typed)
        .unwrap();
    assert_eq!(line.id.as_str(), "00012345678905/typed/t-1");
    assert_eq!(line.typed_proof, Some(ProofForm::Screenshot));
    assert_eq!(line.attribution, "");
    assert!(line.verdict.is_some());

    // Offline too.
    let (offline, _) = look_up(&FakeNet::offline(), store, GADGET, &options, later(1));
    assert!(offline.offers.iter().any(|line| line.typed_proof.is_some()));
}

#[test]
fn offers_sort_by_verdict_then_ask() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let gtin = gtin(GADGET);
    for (id, price) in [("a", 2500), ("b", 900), ("c", 1800), ("d", 99_999)] {
        block_on(store.put(&typed(&gtin, id, price, ProofForm::LivePage))).unwrap();
    }
    let options = store_at("best-buy");
    let (report, _) = look_up(
        &FakeNet::new(zero_key_routes()),
        store,
        GADGET,
        &options,
        t0(),
    );
    let rank = |line: &OfferLine| {
        let verdict = line.verdict.as_ref().unwrap();
        (verdict.outcome, verdict.ask.unwrap_or(line.offer.price))
    };
    let ranks: Vec<(Outcome, Cents)> = report.offers.iter().map(rank).collect();
    let mut sorted = ranks.clone();
    sorted.sort();
    assert_eq!(ranks, sorted);

    // No store: no verdicts, lowest price first.
    let (report, _) = look_up(
        &FakeNet::new(Vec::new()),
        store,
        GADGET,
        &LookupOptions::default(),
        later(1),
    );
    assert!(report.offers.iter().all(|line| line.verdict.is_none()));
    let prices: Vec<Cents> = report.offers.iter().map(|line| line.offer.price).collect();
    let mut sorted = prices.clone();
    sorted.sort();
    assert_eq!(prices, sorted);
    assert!(report.notes.contains(&Note::PickStore));
}

#[test]
fn the_card_reads_its_offer_back_from_the_store() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let gtin = gtin(GADGET);
    block_on(store.put(&typed(&gtin, "t-1", 1500, ProofForm::Printout))).unwrap();
    let options = store_at("best-buy");
    let (report, _) = look_up(
        &FakeNet::new(zero_key_routes()),
        store,
        GADGET,
        &options,
        t0(),
    );
    let card = |id: &crate::route::OfferId, options: &LookupOptions, now| {
        let key = ids::parse(id)?;
        block_on(card::card_data_in(
            store,
            table(),
            &key,
            options,
            &clock(now),
        ))
    };

    assert_eq!(report.offers.len(), 2);
    for line in &report.offers {
        let data = card(&line.id, &options, t0()).unwrap();
        assert_eq!(data.offer, line.offer);
        assert_eq!(data.store.as_str(), "best-buy");
        assert_eq!(data.product.name.as_deref(), Some("Example Gadget"));
        assert_eq!(Some(&data.verdict), line.verdict.as_ref());
    }
    let walmart = report
        .offers
        .iter()
        .find(|line| line.offer.source == SourceId::OpenPrices)
        .unwrap();
    // A week on, the list is stale but still read.
    assert!(card(&walmart.id, &options, later(24 * 7)).is_some());
    // No store picked: no card.
    assert!(card(&walmart.id, &LookupOptions::default(), later(1)).is_none());

    let missing = [
        "00012345678905/open_prices/0000000000000000",
        "00012345678905/typed/t-2",
        "00012345678905/keepa/0123456789abcdef",
        "00009800895007/open_prices/0123456789abcdef",
    ];
    for id in missing {
        let id = crate::route::OfferId::new(id.to_owned()).unwrap();
        assert!(card(&id, &options, later(1)).is_none(), "{}", id.as_str());
    }
}

#[test]
fn options_read_from_json_with_defaults() {
    let options: LookupOptions =
        serde_json::from_str(r#"{"store":"best-buy","best_buy":true}"#).unwrap();
    assert_eq!(
        options,
        LookupOptions {
            best_buy: true,
            ..store_at("best-buy")
        }
    );
    assert_eq!(options.proof, ProofForm::LivePage);
    assert_eq!(options.searchapi_calls_per_scan, 2);
}

#[test]
fn options_come_from_the_settings() {
    use crate::state::Settings;
    assert_eq!(
        LookupOptions::from_settings(&Settings::default()),
        LookupOptions::default()
    );
    let target = RetailerId::new("target").unwrap();
    let costco = RetailerId::new("costco").unwrap();
    let mut settings = Settings {
        home_store: Some(target.clone()),
        member_tiers: [
            (target.clone(), "circle_card".to_owned()),
            (costco.clone(), "executive".to_owned()),
        ]
        .into(),
        proof: ProofForm::PrintedAd,
        searchapi_calls_per_scan: 3,
        kroger_search: true,
        serper: true,
        best_buy: true,
    };
    assert_eq!(
        LookupOptions::from_settings(&settings),
        LookupOptions {
            store: Some(target),
            member_tier: Some("circle_card".to_owned()),
            proof: ProofForm::PrintedAd,
            shelf_price: None,
            searchapi_calls_per_scan: 3,
            kroger_search: true,
            serper: true,
            best_buy: true,
        }
    );
    // The tier is the one held at the store you're at.
    settings.home_store = Some(RetailerId::new("walmart").unwrap());
    assert_eq!(LookupOptions::from_settings(&settings).member_tier, None);
    settings.home_store = Some(costco);
    assert_eq!(
        LookupOptions::from_settings(&settings)
            .member_tier
            .as_deref(),
        Some("executive")
    );
}

#[test]
fn the_same_offer_twice_in_a_list_is_one_line() {
    let memory = MemoryStore::new();
    let store: &dyn Store = &memory;
    let twice = r#"{"items":[
        {"price":19.49,"currency":"USD","date":"2026-12-18","price_per":"UNIT","location":{"osm_brand":"Walmart"}},
        {"price":19.49,"currency":"USD","date":"2026-12-18","price_per":"UNIT","location":{"osm_name":"Walmart"}}
    ]}"#;
    let net = FakeNet::new(vec![(OFF, ok(OFF_FOUND)), (PRICES, ok(twice))]);
    let (report, _) = look_up(&net, store, GADGET, &store_at("best-buy"), t0());
    assert_eq!(report.offers.len(), 1, "{:?}", report.offers);
}
