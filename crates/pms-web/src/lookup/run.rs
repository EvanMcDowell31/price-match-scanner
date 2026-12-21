//! The lookup's async glue (docs/PLAN.md 1.3 steps 4–6, 1.6): read what the
//! device has saved, ask each configured source that has nothing fresh
//! saved, save each answer, and pass each one on as it arrives.
//!
//! Identity: Open Food Facts; on a miss, Open Products Facts and Open
//! Beauty Facts in parallel; UPCitemdb and Best Buy alongside. Prices:
//! Open Prices and Keepa at once; SearchApi and Serper once the identity
//! has settled, since they search by brand and model. Nothing here decides
//! how a request is sent: that is the transport's job (and the relay's).

use std::cell::RefCell;
use std::collections::HashMap;

use futures::future::{LocalBoxFuture, join, join_all, join3};
use jiff::Timestamp;
use pms_core::{Cents, Gtin14, Offer, Product, RetailerId, SourceId};
use pms_policy::{Table, Target};
use pms_sources::relay::RelaySource;
use pms_sources::{
    HttpRequest, RawOffer, RelayReply, SourceError, SourceReply, off, open_prices, relay,
    searchapi, serper, upcitemdb,
};

use super::LookupOptions;
use super::merge;
use super::report::{CodeKind, Found, FoundList, SavedProduct, Stamp};
use super::words::{self, SourceState};
use crate::store::{
    Cached, KeySource, OfferRecord, ProductRecord, RelayAccess, Secret, Store, StoreError,
    TypedPriceRecord, is_web_url,
};
use crate::transport::{self, Purpose, Reply, SendError};

/// The network as the lookup sees it: the transport in the app, a fake in
/// tests.
pub(crate) trait Net {
    /// Whether the browser says it is online.
    fn online(&self) -> bool;
    /// Starts a scan's call caps ([`transport::begin_scan`]).
    fn begin_scan(&self, searchapi_calls: u32);
    /// Sends one request ([`transport::send`]).
    fn send<'a>(
        &'a self,
        request: &'a HttpRequest,
        purpose: &'a Purpose,
    ) -> LocalBoxFuture<'a, Result<Reply, SendError>>;
}

/// The app's network: [`transport::send`].
pub(crate) struct Browser;

impl Net for Browser {
    fn online(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            web_sys::window().is_none_or(|window| window.navigator().on_line())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            true
        }
    }

    fn begin_scan(&self, searchapi_calls: u32) {
        transport::begin_scan(searchapi_calls);
    }

    fn send<'a>(
        &'a self,
        request: &'a HttpRequest,
        purpose: &'a Purpose,
    ) -> LocalBoxFuture<'a, Result<Reply, SendError>> {
        Box::pin(transport::send(request, purpose))
    }
}

/// Where the found data goes as it changes: a signal in the app.
pub(crate) trait Sink {
    /// Applies `change` to the found data and passes it on.
    fn update(&self, change: &mut dyn FnMut(&mut Found));
    /// Whether anyone still listens. Calls that cost the user (their own
    /// keys' searches) aren't started for nobody.
    fn alive(&self) -> bool;
}

/// What a lookup works with.
pub(crate) struct Env<'a> {
    pub net: &'a dyn Net,
    pub store: &'a dyn Store,
    pub table: &'a Table,
    /// The lookup's clock: what is fresh, and when answers came.
    pub now: Timestamp,
}

/// Why a source gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Failure {
    Source(SourceError),
    Offline,
    Refused,
    /// The code has no spelling the source takes.
    NotAskable,
}

impl From<SendError> for Failure {
    fn from(err: SendError) -> Self {
        match err {
            SendError::Source(err) => Failure::Source(err),
            SendError::Offline => Failure::Offline,
            SendError::Refused(_) => Failure::Refused,
        }
    }
}

impl From<SourceError> for Failure {
    fn from(err: SourceError) -> Self {
        Failure::Source(err)
    }
}

impl Failure {
    fn state(&self) -> SourceState {
        match self {
            Failure::Source(err) => SourceState::Failed(err.clone()),
            Failure::Offline => SourceState::Offline,
            Failure::Refused => SourceState::Refused,
            Failure::NotAskable => SourceState::Skipped(words::NO_SEARCH_TEXT),
        }
    }
}

/// A source's answer and when it was given.
struct Got {
    reply: SourceReply,
    fetched_at: Timestamp,
}

type Answer = Result<Got, Failure>;

/// What to do about a source in this lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// Not set up: what turns it on.
    NotSetUp(&'static str),
    /// Not asked, and why.
    Skip(&'static str),
    /// What is saved is fresh: not asked again.
    Keep,
    /// Ask it.
    Ask,
    /// Open Products Facts and Open Beauty Facts: ask only if Open Food
    /// Facts doesn't know the item.
    AfterOffMiss,
}

/// The user's keys and relay.
#[derive(Default)]
struct Setup {
    relay: Option<RelayAccess>,
    searchapi: Option<Secret>,
    serper: Option<Secret>,
    upcitemdb: Option<Secret>,
}

/// What the device has saved for the item.
#[derive(Default)]
struct OnDevice {
    product: Option<Cached<ProductRecord>>,
    lists: Vec<Cached<OfferRecord>>,
    typed: Vec<TypedPriceRecord>,
}

impl OnDevice {
    fn list(&self, source: SourceId) -> Option<&Cached<OfferRecord>> {
        self.lists.iter().find(|list| list.record.source == source)
    }

    /// Whether the saved product has fields from `source`, shown or typed
    /// over.
    fn knew(&self, source: SourceId) -> bool {
        self.product
            .as_ref()
            .is_some_and(|product| product.record.has_fields_from(source))
    }

    fn asked(&self, source: SourceId) -> bool {
        self.product
            .as_ref()
            .is_some_and(|product| product.record.sources_asked.contains(&source))
    }
}

/// The sources that say what the item is.
fn is_identity(source: SourceId) -> bool {
    matches!(
        source,
        SourceId::OpenFoodFacts
            | SourceId::OpenProductsFacts
            | SourceId::OpenBeautyFacts
            | SourceId::UpcItemDb
            | SourceId::BestBuy
    )
}

/// The sources that give prices, each kept as a saved price list.
fn has_list(source: SourceId) -> bool {
    !matches!(
        source,
        SourceId::OpenFoodFacts
            | SourceId::OpenProductsFacts
            | SourceId::OpenBeautyFacts
            | SourceId::Typed
    )
}

fn warned<T: Default>(result: Result<T, StoreError>, what: &str) -> T {
    result.unwrap_or_else(|err| {
        leptos::logging::warn!("{what} could not be read: {err}");
        T::default()
    })
}

/// Makes an offer fit to show and to save: a link that isn't a web address
/// goes, a shipping charge below zero is unknown, a price below zero drops
/// the offer, and the offer is marked as its list's.
fn cleaned(mut offer: RawOffer, source: SourceId) -> Option<RawOffer> {
    if offer.price < Cents::ZERO {
        return None;
    }
    if offer
        .shipping
        .is_some_and(|shipping| shipping < Cents::ZERO)
    {
        offer.shipping = None;
    }
    if offer.url.as_deref().is_some_and(|url| !is_web_url(url)) {
        offer.url = None;
    }
    offer.source = source;
    Some(offer)
}

/// Splits a source's offers into those at retailers the app knows and
/// those it doesn't ("no policy on file for this seller").
pub(crate) fn resolve_offers(
    table: &Table,
    source: SourceId,
    offers: Vec<RawOffer>,
) -> (Vec<Offer>, Vec<RawOffer>) {
    let mut known = Vec::new();
    let mut unknown = Vec::new();
    for offer in offers {
        let Some(offer) = cleaned(offer, source) else {
            continue;
        };
        match offer.resolve(|name, domain| table.resolve_merchant(name, domain)) {
            Ok(offer) => known.push(offer),
            Err(offer) => unknown.push(offer),
        }
    }
    (known, unknown)
}

thread_local! {
    /// Offers with no policy on file aren't saved (the offers store keeps
    /// resolved offers only), so they are kept for the session, by list
    /// and answer, to show again while that answer is fresh.
    static UNKNOWN: RefCell<HashMap<String, (Timestamp, Vec<RawOffer>)>> =
        RefCell::new(HashMap::new());
}

fn remember_unknown(gtin: &Gtin14, source: SourceId, fetched_at: Timestamp, offers: &[RawOffer]) {
    UNKNOWN.with_borrow_mut(|unknown| {
        unknown.insert(
            OfferRecord::key_for(gtin, source),
            (fetched_at, offers.to_vec()),
        );
    });
}

fn recall_unknown(gtin: &Gtin14, source: SourceId, fetched_at: Timestamp) -> Vec<RawOffer> {
    UNKNOWN.with_borrow(|unknown| {
        unknown
            .get(&OfferRecord::key_for(gtin, source))
            .filter(|(at, _)| *at == fetched_at)
            .map(|(_, offers)| offers.clone())
            .unwrap_or_default()
    })
}

/// Whether to ask Kroger's own listing too: the switch is on and Kroger is
/// the store you're at or on its list.
fn kroger_wanted(table: &Table, options: &LookupOptions) -> bool {
    let Ok(kroger) = RetailerId::new("kroger") else {
        return false;
    };
    options.kroger_search
        && options.searchapi_calls_per_scan >= 2
        && options.store.as_ref().is_some_and(|store| {
            *store == kroger
                || table.policy(store).is_some_and(|policy| {
                    policy
                        .competitors
                        .iter()
                        .any(|rule| rule.target == Target::Named(kroger.clone()))
                })
        })
}

fn plan_of(plans: &[(SourceId, Plan)], source: SourceId) -> Plan {
    plans
        .iter()
        .find(|(s, _)| *s == source)
        .map_or(Plan::Skip(words::NO_SEARCH_TEXT), |(_, plan)| *plan)
}

/// One lookup in progress.
struct Run<'a> {
    env: &'a Env<'a>,
    gtin: &'a Gtin14,
    options: &'a LookupOptions,
    sink: &'a dyn Sink,
    setup: Setup,
    /// What the identity sources said in this lookup, and when.
    answers: RefCell<Vec<(SourceId, Option<Product>, Timestamp)>>,
}

/// Looks `gtin` up, passing what is found to `sink` as each source answers.
pub(crate) async fn run(env: &Env<'_>, gtin: &Gtin14, options: &LookupOptions, sink: &dyn Sink) {
    let code = CodeKind::of(gtin);
    let skipped = match code {
        CodeKind::Retail => None,
        CodeKind::Book => Some(words::NOT_FOR_BOOKS),
        CodeKind::Refused(_) => Some(words::NOT_FOR_THIS_CODE),
    };
    if let Some(why) = skipped {
        let typed = match code {
            CodeKind::Book => warned(env.store.typed_prices(gtin).await, "Typed prices"),
            _ => Vec::new(),
        };
        sink.update(&mut |found| {
            found.typed = typed.clone();
            for source in &mut found.sources {
                source.state = SourceState::Skipped(why);
            }
            found.finished = true;
        });
        return;
    }

    let run = &Run {
        env,
        gtin,
        options,
        sink,
        setup: read_setup(env.store).await,
        answers: RefCell::new(Vec::new()),
    };
    let device = OnDevice {
        product: warned(env.store.product(gtin, env.now).await, "The saved product"),
        lists: warned(env.store.offers(gtin, env.now).await, "The saved prices"),
        typed: warned(env.store.typed_prices(gtin).await, "Typed prices"),
    };
    let plans: Vec<(SourceId, Plan)> = super::report::SOURCES
        .iter()
        .map(|source| (*source, run.plan(*source, &device)))
        .collect();
    let plan = |source: SourceId| plan_of(&plans, source);
    let online = env.net.online();
    run.show_saved(&device, &plans, online);
    if !online {
        return;
    }

    env.net.begin_scan(options.searchapi_calls_per_scan);
    let identity = async {
        let off_chain = async {
            let off_knew = match plan(SourceId::OpenFoodFacts) {
                Plan::Ask => {
                    let answer = run.ask_off(off::Database::Food).await;
                    run.settle(SourceId::OpenFoodFacts, answer).await
                }
                _ => device.knew(SourceId::OpenFoodFacts),
            };
            let more = [
                (SourceId::OpenProductsFacts, off::Database::Products),
                (SourceId::OpenBeautyFacts, off::Database::Beauty),
            ]
            .into_iter()
            .filter(|(source, _)| plan(*source) == Plan::AfterOffMiss);
            if off_knew {
                for (source, _) in more {
                    run.set_state(source, SourceState::Skipped(words::OFF_KNEW_IT));
                }
            } else {
                join_all(more.map(|(source, db)| async move {
                    let answer = run.ask_off(db).await;
                    run.settle(source, answer).await;
                }))
                .await;
            }
        };
        let upcitemdb = async {
            if plan(SourceId::UpcItemDb) == Plan::Ask {
                let answer = run.ask_upcitemdb().await;
                run.settle(SourceId::UpcItemDb, answer).await;
            }
        };
        let best_buy = async {
            if plan(SourceId::BestBuy) == Plan::Ask {
                let answer = run.via_relay(RelaySource::BestBuy).await;
                run.settle(SourceId::BestBuy, answer).await;
            }
        };
        join3(off_chain, upcitemdb, best_buy).await;
        run.save_product(&device).await
    };
    let searches = async {
        let product = identity.await;
        let wanted = |source| plan(source) == Plan::Ask && sink.alive();
        let searchapi = async {
            if wanted(SourceId::SearchApi) {
                let answer = run.ask_searchapi(&product).await;
                run.settle(SourceId::SearchApi, answer).await;
            }
        };
        let serper = async {
            if wanted(SourceId::Serper) {
                let answer = run.ask_serper(&product).await;
                run.settle(SourceId::Serper, answer).await;
            }
        };
        join(searchapi, serper).await;
    };
    let by_gtin = async {
        let open_prices = async {
            if plan(SourceId::OpenPrices) == Plan::Ask {
                let answer = run
                    .direct(SourceId::OpenPrices, open_prices::request(gtin), |r| {
                        open_prices::parse(gtin, env.now, r.status, &r.headers, &r.body)
                    })
                    .await;
                run.settle(SourceId::OpenPrices, answer).await;
            }
        };
        let keepa = async {
            if plan(SourceId::Keepa) == Plan::Ask {
                let answer = run.via_relay(RelaySource::Keepa).await;
                run.settle(SourceId::Keepa, answer).await;
            }
        };
        join(open_prices, keepa).await;
    };
    join(searches, by_gtin).await;
    sink.update(&mut |found| found.finished = true);
}

async fn read_setup(store: &dyn Store) -> Setup {
    Setup {
        relay: warned(store.relay().await, "The relay's settings"),
        searchapi: warned(store.source_key(KeySource::SearchApi).await, "A key"),
        serper: warned(store.source_key(KeySource::Serper).await, "A key"),
        upcitemdb: warned(store.source_key(KeySource::UpcItemDbPaid).await, "A key"),
    }
}

/// Reads the saved product and typed prices again (after the user saved a
/// typed price or corrected a field) and passes them on.
pub(crate) async fn reload_saved(
    store: &dyn Store,
    gtin: &Gtin14,
    now: Timestamp,
    sink: &dyn Sink,
) {
    let product = warned(store.product(gtin, now).await, "The saved product");
    let typed = warned(store.typed_prices(gtin).await, "Typed prices");
    sink.update(&mut |found| {
        found.saved_product = product.as_ref().map(saved_product);
        found.typed = typed.clone();
    });
}

fn saved_product(cached: &Cached<ProductRecord>) -> SavedProduct {
    SavedProduct {
        product: cached.record.product.clone(),
        stamp: Stamp {
            fetched_at: cached.record.fetched_at,
            stale: !cached.is_fresh(),
        },
    }
}

impl Run<'_> {
    fn plan(&self, source: SourceId, device: &OnDevice) -> Plan {
        let fresh = |source| device.list(source).is_some_and(Cached::is_fresh);
        let options = self.options;
        let setup = &self.setup;
        let keep_or_ask = |source| if fresh(source) { Plan::Keep } else { Plan::Ask };
        match source {
            SourceId::OpenFoodFacts if device.asked(source) => Plan::Keep,
            SourceId::OpenFoodFacts => Plan::Ask,
            SourceId::OpenProductsFacts | SourceId::OpenBeautyFacts if device.asked(source) => {
                Plan::Keep
            }
            SourceId::OpenProductsFacts | SourceId::OpenBeautyFacts => Plan::AfterOffMiss,
            SourceId::UpcItemDb if setup.relay.is_none() && setup.upcitemdb.is_none() => {
                Plan::NotSetUp(words::ADD_RELAY_OR_UPCITEMDB_KEY)
            }
            SourceId::BestBuy => match (&setup.relay, options.best_buy) {
                (None, false) => Plan::NotSetUp(words::ADD_RELAY_FOR_BEST_BUY),
                (None, true) => Plan::NotSetUp(words::ADD_RELAY),
                (Some(_), false) => Plan::NotSetUp(words::TURN_ON_BEST_BUY),
                (Some(_), true) => keep_or_ask(source),
            },
            SourceId::Keepa if setup.relay.is_none() => Plan::NotSetUp(words::ADD_RELAY),
            SourceId::SearchApi if setup.searchapi.is_none() => {
                Plan::NotSetUp(words::ADD_SEARCHAPI_KEY)
            }
            SourceId::SearchApi if options.searchapi_calls_per_scan == 0 => {
                Plan::NotSetUp(words::ALLOW_SEARCHAPI_CALLS)
            }
            SourceId::Serper if !options.serper => Plan::NotSetUp(words::TURN_ON_SERPER),
            SourceId::Serper if setup.serper.is_none() => Plan::NotSetUp(words::ADD_SERPER_KEY),
            _ => keep_or_ask(source),
        }
    }

    /// Shows what the device has saved, and each source's plan. Offline,
    /// every source that would be asked says so, and the lookup ends here.
    fn show_saved(&self, device: &OnDevice, plans: &[(SourceId, Plan)], online: bool) {
        let gtin = self.gtin;
        let off_knew = device.knew(SourceId::OpenFoodFacts);
        let product = device.product.as_ref().map(saved_product);
        let product_stamp = product.as_ref().map(|product| product.stamp);
        self.sink.update(&mut |found| {
            found.offline = !online;
            found.saved_product.clone_from(&product);
            found.typed.clone_from(&device.typed);
            for entry in &mut found.sources {
                let source = entry.source;
                let plan = plan_of(plans, source);
                // A source no longer set up shows nothing it said before.
                let shows = matches!(plan, Plan::Keep | Plan::Ask | Plan::AfterOffMiss);
                if shows && let Some(list) = device.list(source) {
                    let record = &list.record;
                    entry.list = Some(FoundList {
                        offers: record.offers.clone(),
                        unknown: recall_unknown(gtin, source, record.fetched_at),
                        fetched_at: record.fetched_at,
                    });
                    entry.saved = Some(Stamp {
                        fetched_at: record.fetched_at,
                        stale: !list.is_fresh(),
                    });
                    entry.notes.clone_from(&record.notes);
                }
                if plan == Plan::Keep && !has_list(source) {
                    entry.saved = product_stamp;
                }
                entry.state = match plan {
                    Plan::NotSetUp(how) => SourceState::NotSetUp(how),
                    Plan::Skip(why) => SourceState::Skipped(why),
                    Plan::Keep => {
                        let offers = entry
                            .list
                            .as_ref()
                            .map_or(0, |list| list.offers.len() + list.unknown.len());
                        if offers > 0 || device.knew(source) {
                            SourceState::Found { offers }
                        } else {
                            SourceState::NotFound
                        }
                    }
                    Plan::AfterOffMiss if off_knew => SourceState::Skipped(words::OFF_KNEW_IT),
                    Plan::Ask | Plan::AfterOffMiss if !online => SourceState::Offline,
                    Plan::Ask | Plan::AfterOffMiss => SourceState::Waiting,
                };
            }
            if !online {
                found.finished = true;
            }
        });
    }

    fn set_state(&self, source: SourceId, state: SourceState) {
        self.sink.update(&mut |found| {
            if let Some(entry) = found.source_mut(source) {
                entry.state = state.clone();
            }
        });
    }

    /// Takes in `source`'s answer: shows it, saves its prices and keeps
    /// what it says about the item. True when it knows the item.
    async fn settle(&self, source: SourceId, answer: Answer) -> bool {
        let got = match answer {
            Ok(got) => got,
            Err(failure) => {
                // What was saved stays on show, marked with its age.
                self.set_state(source, failure.state());
                return false;
            }
        };
        let Got { reply, fetched_at } = got;
        let (offers, unknown) = resolve_offers(self.env.table, source, reply.offers);
        let count = offers.len() + unknown.len();
        let state = if reply.found {
            SourceState::Found { offers: count }
        } else {
            SourceState::NotFound
        };
        let product = reply.product.filter(|_| reply.found && is_identity(source));
        let knows = product.as_ref().is_some_and(merge::is_known);
        if is_identity(source) {
            let mut answers = self.answers.borrow_mut();
            answers.retain(|(s, _, _)| *s != source);
            answers.push((source, product.clone(), fetched_at));
        }
        let list = has_list(source).then(|| FoundList {
            offers: offers.clone(),
            unknown: unknown.clone(),
            fetched_at,
        });
        self.sink.update(&mut |found| {
            if is_identity(source) {
                found.answers.retain(|(s, _)| *s != source);
                found.answers.push((source, product.clone()));
            }
            if let Some(entry) = found.source_mut(source) {
                entry.state = state.clone();
                entry.notes = reply.notes.clone();
                entry.saved = None;
                if list.is_some() {
                    entry.list = list.clone();
                }
            }
        });
        if has_list(source) {
            remember_unknown(self.gtin, source, fetched_at, &unknown);
            let mut record = OfferRecord::new(self.gtin.clone(), source, offers, fetched_at);
            record.notes = reply.notes;
            if let Err(err) = self.env.store.put(&record).await {
                leptos::logging::warn!(
                    "The prices from {} could not be saved: {err}",
                    words::name(source)
                );
            }
        }
        knows
    }

    /// Saves the merged product once the identity sources have answered,
    /// and returns it. The saved record is read again first, so a field the
    /// user corrected meanwhile is kept.
    ///
    /// Its `fetched_at` is the oldest answer it holds, so nothing in it
    /// outlives its time to live; with fields Best Buy gave in this lookup,
    /// it is Best Buy's answer's time, so those fields go 72 hours after it.
    async fn save_product(&self, device: &OnDevice) -> Product {
        let answers = self.answers.borrow().clone();
        if answers.is_empty() {
            return device.product.as_ref().map_or_else(
                || Product::bare(self.gtin.clone()),
                |p| p.record.product.clone(),
            );
        }
        let now = self.env.now;
        let current = warned(
            self.env.store.product(self.gtin, now).await,
            "The saved product",
        )
        .map(|cached| cached.record);
        let given: Vec<(SourceId, Option<Product>)> = answers
            .iter()
            .map(|(source, product, _)| (*source, product.clone()))
            .collect();
        let saved = current
            .as_ref()
            .map(|record| merge::record_parts(&record.product, &record.covered))
            .unwrap_or_default();
        let (product, covered) = merge::kept(self.gtin, &merge::answered(saved, &given));
        let mut asked = current
            .as_ref()
            .map(|record| record.sources_asked.clone())
            .unwrap_or_default();
        for (source, _, _) in &answers {
            if !asked.contains(source) {
                asked.push(*source);
            }
        }
        let best_buy_now = answers
            .iter()
            .find(|(source, product, _)| *source == SourceId::BestBuy && product.is_some())
            .map(|(_, _, at)| *at);
        let has_best_buy = product
            .field_sources
            .iter()
            .any(|(_, source)| *source == SourceId::BestBuy)
            || covered.iter().any(|c| c.source == SourceId::BestBuy);
        let fetched_at = match (has_best_buy, best_buy_now) {
            (true, Some(at)) => at.min(now),
            _ => answers
                .iter()
                .map(|(_, _, at)| *at)
                .chain(current.as_ref().map(|record| record.fetched_at))
                .fold(now, Timestamp::min),
        };
        let mut record = ProductRecord::new(product.clone(), fetched_at, asked);
        record.covered = covered;
        if let Err(err) = self.env.store.put(&record).await {
            leptos::logging::warn!("The product could not be saved: {err}");
        }
        self.sink.update(&mut |found| {
            found.saved_product = Some(SavedProduct {
                product: product.clone(),
                stamp: Stamp {
                    fetched_at,
                    stale: false,
                },
            });
        });
        product
    }

    /// Asks a source the browser calls itself.
    async fn direct(
        &self,
        source: SourceId,
        request: Option<HttpRequest>,
        parse: impl FnOnce(&Reply) -> Result<SourceReply, SourceError>,
    ) -> Answer {
        let request = request.ok_or(Failure::NotAskable)?;
        let reply = self
            .env
            .net
            .send(&request, &Purpose::Source(source))
            .await?;
        Ok(Got {
            reply: parse(&reply)?,
            fetched_at: self.env.now,
        })
    }

    async fn ask_off(&self, db: off::Database) -> Answer {
        let (gtin, now) = (self.gtin, self.env.now);
        self.direct(db.source(), off::request(db, gtin), |r| {
            off::parse(db, gtin, now, r.status, &r.headers, &r.body)
        })
        .await
    }

    /// The user's own UPCitemdb key, else the relay's free trial.
    async fn ask_upcitemdb(&self) -> Answer {
        let (gtin, now) = (self.gtin, self.env.now);
        match &self.setup.upcitemdb {
            Some(key) => {
                self.direct(
                    SourceId::UpcItemDb,
                    upcitemdb::paid_request(gtin, key.expose()),
                    |r| upcitemdb::parse(gtin, now, r.status, &r.headers, &r.body),
                )
                .await
            }
            None => self.via_relay(RelaySource::UpcItemDb).await,
        }
    }

    /// Asks the relay. The answer's time is the relay's `fetched_at` (never
    /// later than now), so Best Buy's 72 hours count from Best Buy's answer.
    async fn via_relay(&self, source: RelaySource) -> Answer {
        let Some(access) = &self.setup.relay else {
            return Err(Failure::Refused);
        };
        let origin = access.origin.trim_end_matches('/');
        let request = relay::request(origin, access.token.expose(), source, self.gtin);
        let purpose = Purpose::Relay {
            origin: origin.to_owned(),
        };
        let reply = self.env.net.send(&request, &purpose).await?;
        let parsed = relay::parse(source, reply.status, &reply.headers, &reply.body)?;
        let fetched_at = serde_json::from_str::<RelayReply>(&reply.body)
            .map_or(self.env.now, |body| body.fetched_at.min(self.env.now));
        Ok(Got {
            reply: parsed,
            fetched_at,
        })
    }

    /// Google Shopping by brand and model (else the UPC), and Kroger's own
    /// listing when it is wanted, in one SearchApi list.
    async fn ask_searchapi(&self, product: &Product) -> Answer {
        let Some(key) = &self.setup.searchapi else {
            return Err(Failure::Refused);
        };
        let (gtin, now) = (self.gtin, self.env.now);
        let shopping = self.direct(
            SourceId::SearchApi,
            searchapi::shopping_request(
                key.expose(),
                gtin,
                product.brand.as_deref(),
                product.model.as_deref(),
            ),
            |r| searchapi::parse_shopping(gtin, now, r.status, &r.headers, &r.body),
        );
        if !kroger_wanted(self.env.table, self.options) {
            return shopping.await;
        }
        let kroger = self.direct(
            SourceId::SearchApi,
            Some(searchapi::kroger_request(key.expose(), gtin)),
            |r| searchapi::parse_kroger(gtin, now, r.status, &r.headers, &r.body),
        );
        let (shopping, kroger) = join(shopping, kroger).await;
        combine(shopping, kroger)
    }

    async fn ask_serper(&self, product: &Product) -> Answer {
        let Some(key) = &self.setup.serper else {
            return Err(Failure::Refused);
        };
        let (gtin, now) = (self.gtin, self.env.now);
        self.direct(
            SourceId::Serper,
            serper::shopping_request(
                key.expose(),
                gtin,
                product.brand.as_deref(),
                product.model.as_deref(),
            ),
            |r| serper::parse(gtin, now, r.status, &r.headers, &r.body),
        )
        .await
    }
}

/// One SearchApi answer from its Google Shopping and Kroger searches: what
/// either gave; a failure of one becomes a note.
fn combine(shopping: Answer, kroger: Answer) -> Answer {
    let failed = |what: &str, failure: &Failure| format!("{what}: {}", failure.state().words());
    match (shopping, kroger) {
        (Ok(mut a), Ok(b)) => {
            a.reply.found |= b.reply.found;
            a.reply.offers.extend(b.reply.offers);
            a.reply.notes.extend(b.reply.notes);
            a.reply.product = a.reply.product.or(b.reply.product);
            Ok(a)
        }
        (Ok(mut a), Err(failure)) => {
            a.reply.notes.push(failed("Kroger search", &failure));
            Ok(a)
        }
        (Err(failure), Ok(mut b)) => {
            b.reply
                .notes
                .push(failed("Google Shopping search", &failure));
            Ok(b)
        }
        (Err(failure), Err(_)) => Err(failure),
    }
}
