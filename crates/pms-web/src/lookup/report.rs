//! From what a lookup has found to what the product screen shows
//! (docs/PLAN.md 1.3 steps 6–8): every offer with the engine's verdict,
//! sorted as plan 4.1 says; sellers with no policy on file kept apart; one
//! status per source; check-live links; and notes in plain words.
//!
//! [`build`] is a pure function of the found data, the options and the
//! clock, so the screen can rebuild it whenever the options change.

use jiff::Timestamp;
use jiff::civil::Date;
use pms_core::{Channel, Gtin14, Offer, Product, ProofForm, RetailerId, SourceId};
use pms_policy::{Ctx, Outcome, SearchLink, SearchQuery, Table, Target, Verdict, evaluate};
use pms_sources::{RawOffer, attribution, upcitemdb};

use super::LookupOptions;
use super::ids;
use super::merge;
use super::words::{self, SourceState};
use crate::route::OfferId;
use crate::store::TypedPriceRecord;

/// What kind of code was scanned, and so what is looked up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeKind {
    /// A product: looked up.
    Retail,
    /// An ISBN or ISSN: no lookup, check-live links only.
    Book,
    /// A store's own, coupon, sample or case-pack code: nothing is looked
    /// up, and this is why (pms-core's words).
    Refused(&'static str),
}

impl CodeKind {
    pub fn of(gtin: &Gtin14) -> CodeKind {
        match pms_core::classify(gtin).lookup() {
            pms_core::Lookup::Retail => CodeKind::Retail,
            pms_core::Lookup::BookOnly => CodeKind::Book,
            pms_core::Lookup::Refuse(why) => CodeKind::Refused(why),
        }
    }
}

/// When saved data was fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved {
    /// When the source answered.
    pub fetched_at: Timestamp,
    /// That day where the shopper is.
    pub day: Date,
    /// Past its source's time to live: shown, but it may be out of date.
    pub stale: bool,
}

/// The product as the sources (and the user) describe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// The merged product; `field_sources` names each field's source
    /// (`Typed` for what the user corrected).
    pub product: Product,
    /// Set when it came from this device's saved data, not from a source
    /// in this lookup.
    pub saved: Option<Saved>,
    /// The credit lines of the sources its fields came from, in field
    /// order, to show with it.
    pub credits: Vec<&'static str>,
}

/// One offer at a retailer the app knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferLine {
    /// Opens its cashier card: `Route::Card(id)`. Stable across reloads.
    pub id: OfferId,
    pub offer: Offer,
    /// The competitor's name ("Amazon").
    pub competitor_name: String,
    /// The engine's verdict at the store you're at; `None` until a store
    /// is picked.
    pub verdict: Option<Verdict>,
    /// The source's credit line, to show with the price ("" for a price
    /// the user typed).
    pub attribution: &'static str,
    /// Set when the price came from this device's saved data.
    pub saved: Option<Saved>,
    /// UPCitemdb last updated this price more than 30 days ago.
    pub outdated: bool,
    /// For a price the user typed: the proof they will show.
    pub typed_proof: Option<ProofForm>,
}

/// An offer whose seller isn't a retailer with a policy on file: shown
/// apart, with no verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownSeller {
    /// As the source gave it; a link that isn't a web address is dropped.
    pub offer: RawOffer,
    pub attribution: &'static str,
    pub saved: Option<Saved>,
}

/// One source's state in this lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceStatus {
    pub source: SourceId,
    /// Its name ("Open Food Facts", "SearchApi").
    pub name: &'static str,
    /// [`SourceState::words`] says it in plain words.
    pub state: SourceState,
    /// Its credit line.
    pub attribution: &'static str,
    /// Set when what it shows came from this device's saved data.
    pub saved: Option<Saved>,
    /// Its own notes, as given ("a price … was rounded to cents").
    pub notes: Vec<String>,
}

/// Check-live links for one retailer: its own search, by model (or name
/// words) and by UPC. Open them with `target="_blank" rel="noopener
/// noreferrer"`; the app never loads them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckLive {
    pub retailer: RetailerId,
    pub name: String,
    /// The store you're at (its own site), not a competitor.
    pub own_site: bool,
    pub links: Vec<SearchLink>,
}

/// What a book or magazine number gets, on the scan screen and the product
/// screen alike: "book, not looked up" (plan A4), then what to do.
pub const BOOK: &str = "Book, not looked up: this is a book or magazine number (ISBN or ISSN). \
                        Check the stores' own sites instead.";

/// Something the screen must say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// No store is picked, so there are no verdicts.
    PickStore,
    /// A book or magazine number: not looked up.
    Book,
    /// A code that is never looked up, with pms-core's words.
    Refused(&'static str),
    /// Offline, and this item was never looked up on this device.
    NeedsNetwork,
}

impl Note {
    pub fn text(self) -> &'static str {
        match self {
            Note::PickStore => "Pick the store you're at to see which prices it may match.",
            Note::Book => BOOK,
            Note::Refused(why) => why,
            Note::NeedsNetwork => {
                "You're offline, and this item hasn't been looked up on this device: \
                 its lookup needs the network."
            }
        }
    }
}

/// Everything the product screen shows for one barcode. It is rebuilt as
/// each source answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub gtin: Gtin14,
    pub code: CodeKind,
    /// `None` until a source (or saved data) knows more than the barcode.
    pub identity: Option<Identity>,
    /// Offers at retailers the app knows. With a store picked: will match
    /// (lowest ask first), then check first, then won't match. Without:
    /// lowest price first, with no verdicts.
    pub offers: Vec<OfferLine>,
    /// "No policy on file for this seller": no verdict, lowest price first.
    pub unknown_sellers: Vec<UnknownSeller>,
    /// One per source the user could have, in a fixed order.
    pub sources: Vec<SourceStatus>,
    /// The store you're at first, then its listed competitors, then any
    /// other competitor with an offer; only retailers with a search.
    pub check_live: Vec<CheckLive>,
    pub notes: Vec<Note>,
    /// The browser was offline when the lookup ran.
    pub offline: bool,
    /// The day of the oldest data shown, for the offline banner.
    pub saved_from: Option<Date>,
    /// Every source has answered or failed: nothing more is coming.
    pub finished: bool,
}

/// When something saved on the device was fetched, and whether it is past
/// its time to live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub fetched_at: Timestamp,
    pub stale: bool,
}

/// The product record saved on the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SavedProduct {
    pub product: Product,
    pub stamp: Stamp,
}

/// A source's price list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FoundList {
    /// Resolved to a retailer the app knows.
    pub offers: Vec<Offer>,
    /// Not resolved: no policy on file.
    pub unknown: Vec<RawOffer>,
    pub fetched_at: Timestamp,
}

/// One source in a lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FoundSource {
    pub source: SourceId,
    pub state: SourceState,
    pub list: Option<FoundList>,
    /// Set while what it shows came from the device.
    pub saved: Option<Stamp>,
    pub notes: Vec<String>,
}

/// What a lookup has gathered so far: plain data, before any verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub gtin: Gtin14,
    pub code: CodeKind,
    pub offline: bool,
    /// The product record saved on the device, if any.
    pub saved_product: Option<SavedProduct>,
    /// What each identity source said in this lookup (`None`: it doesn't
    /// know the item).
    pub answers: Vec<(SourceId, Option<Product>)>,
    /// One per source, in [`SOURCES`] order.
    pub sources: Vec<FoundSource>,
    pub typed: Vec<TypedPriceRecord>,
    pub finished: bool,
}

/// Every source the user could have: identity first, then prices.
pub(crate) const SOURCES: [SourceId; 9] = [
    SourceId::OpenFoodFacts,
    SourceId::OpenProductsFacts,
    SourceId::OpenBeautyFacts,
    SourceId::UpcItemDb,
    SourceId::BestBuy,
    SourceId::OpenPrices,
    SourceId::SearchApi,
    SourceId::Serper,
    SourceId::Keepa,
];

impl Found {
    /// A lookup that has found nothing yet: every source waiting.
    pub fn new(gtin: &Gtin14) -> Found {
        Found {
            gtin: gtin.clone(),
            code: CodeKind::of(gtin),
            offline: false,
            saved_product: None,
            answers: Vec::new(),
            sources: SOURCES
                .iter()
                .map(|source| FoundSource {
                    source: *source,
                    state: SourceState::Waiting,
                    list: None,
                    saved: None,
                    notes: Vec::new(),
                })
                .collect(),
            typed: Vec::new(),
            finished: false,
        }
    }

    pub fn source_mut(&mut self, source: SourceId) -> Option<&mut FoundSource> {
        self.sources.iter_mut().find(|s| s.source == source)
    }

    /// The product as known now: the saved one with this lookup's answers
    /// merged in.
    pub fn product(&self) -> Product {
        merge::identity(
            &self.gtin,
            self.saved_product.as_ref().map(|saved| &saved.product),
            &self.answers,
        )
    }
}

/// The clock a report is built with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clock {
    pub today: Date,
    pub now: Timestamp,
    /// Minutes east of UTC (UTC−5 is −300).
    pub utc_offset_mins: i32,
}

/// The day `instant` falls on where the shopper is.
pub(crate) fn local_day(instant: Timestamp, utc_offset_mins: i32) -> Date {
    let offset = jiff::tz::Offset::from_seconds(utc_offset_mins.saturating_mul(60))
        .unwrap_or(jiff::tz::Offset::UTC);
    offset.to_datetime(instant).date()
}

fn saved(stamp: Stamp, clock: &Clock) -> Saved {
    Saved {
        fetched_at: stamp.fetched_at,
        day: local_day(stamp.fetched_at, clock.utc_offset_mins),
        stale: stamp.stale,
    }
}

/// The engine's context: in store, the proof given (a typed price's own,
/// else the preference), the member tier, the shelf price and the UTC
/// offset. Built from `Ctx::new`, so a field added later keeps its default.
pub(crate) fn context(options: &LookupOptions, clock: &Clock, proof: ProofForm) -> Ctx {
    let mut ctx = Ctx::new(clock.today, clock.now, Channel::InStore);
    ctx.proof = proof;
    ctx.member_tier = options.member_tier.clone();
    ctx.shelf_price = options.shelf_price;
    ctx.utc_offset_mins = clock.utc_offset_mins;
    ctx
}

fn competitor_name(table: &Table, id: &RetailerId) -> String {
    table
        .retailer(id)
        .map_or_else(|| id.as_str().to_owned(), |r| r.name.clone())
}

/// What a line sorts by: the outcome, then the ask (or the price), then
/// the competitor and the id, so the order never depends on arrival.
fn by_rank(a: &OfferLine, b: &OfferLine) -> std::cmp::Ordering {
    fn outcome(line: &OfferLine) -> Option<Outcome> {
        line.verdict.as_ref().map(|v| v.outcome)
    }
    fn amount(line: &OfferLine) -> pms_core::Cents {
        line.verdict
            .as_ref()
            .and_then(|v| v.ask)
            .unwrap_or(line.offer.price)
    }
    outcome(a)
        .cmp(&outcome(b))
        .then_with(|| amount(a).cmp(&amount(b)))
        .then_with(|| a.competitor_name.cmp(&b.competitor_name))
        .then_with(|| a.id.cmp(&b.id))
}

fn query_text(product: &Product) -> Option<String> {
    let model = product
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())?;
    match product
        .brand
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
    {
        Some(brand) if !model.to_lowercase().starts_with(&brand.to_lowercase()) => {
            Some(format!("{brand} {model}"))
        }
        _ => Some(model.to_owned()),
    }
}

fn check_live(
    table: &Table,
    options: &LookupOptions,
    product: &Product,
    offers: &[OfferLine],
) -> Vec<CheckLive> {
    let text = query_text(product);
    let upc = product.gtin14.gtin12().or_else(|| product.gtin14.gtin13());
    let query = SearchQuery {
        text: text.as_deref(),
        upc,
    };
    let mut ids: Vec<RetailerId> = Vec::new();
    if let Some(store) = &options.store {
        ids.push(store.clone());
        if let Some(policy) = table.policy(store) {
            for rule in &policy.competitors {
                if let Target::Named(id) = &rule.target {
                    ids.push(id.clone());
                }
            }
        }
    }
    ids.extend(offers.iter().map(|line| line.offer.competitor.clone()));
    let mut seen: Vec<&RetailerId> = Vec::new();
    let mut out = Vec::new();
    for id in &ids {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let links = table.search_links(id, &query);
        if links.is_empty() {
            continue;
        }
        out.push(CheckLive {
            retailer: id.clone(),
            name: competitor_name(table, id),
            own_site: options.store.as_ref() == Some(id),
            links,
        });
    }
    out
}

/// The report for what has been found so far.
pub(crate) fn build(
    found: &Found,
    options: &LookupOptions,
    table: &Table,
    clock: &Clock,
) -> Report {
    let product = found.product();
    let known = merge::is_known(&product);
    let from_device = found.answers.is_empty();
    let identity = known.then(|| Identity {
        product: product.clone(),
        saved: found
            .saved_product
            .as_ref()
            .filter(|_| from_device)
            .map(|saved_product| saved(saved_product.stamp, clock)),
        credits: credits(&product),
    });

    let verdict = |offer: &Offer, proof: ProofForm| {
        options.store.as_ref().map(|store| {
            evaluate(
                table,
                store,
                offer,
                &product,
                &context(options, clock, proof),
            )
        })
    };

    let mut offers: Vec<OfferLine> = Vec::new();
    let mut unknown_sellers = Vec::new();
    let mut oldest: Option<Timestamp> = None;
    let mut note_age = |at: Timestamp| oldest = Some(oldest.map_or(at, |o| o.min(at)));
    if known && let Some(saved_product) = &found.saved_product {
        note_age(saved_product.stamp.fetched_at);
    }
    for source in &found.sources {
        let Some(list) = &source.list else { continue };
        let saved_at = source.saved.map(|stamp| saved(stamp, clock));
        if !list.offers.is_empty() || !list.unknown.is_empty() {
            note_age(list.fetched_at);
        }
        for offer in &list.offers {
            let Some(id) = ids::offer_id(&found.gtin, source.source, offer) else {
                continue;
            };
            // The same offer twice in a list (competitor, price, link and
            // time alike) is one line: ids stay unique.
            if offers.iter().any(|line| line.id == id) {
                continue;
            }
            offers.push(OfferLine {
                id,
                offer: offer.clone(),
                competitor_name: competitor_name(table, &offer.competitor),
                verdict: verdict(offer, options.proof),
                attribution: attribution(source.source),
                saved: saved_at,
                outdated: source.source == SourceId::UpcItemDb
                    && upcitemdb::is_stale(offer.observed_at, clock.now),
                typed_proof: None,
            });
        }
        unknown_sellers.extend(list.unknown.iter().map(|offer| UnknownSeller {
            offer: offer.clone(),
            attribution: attribution(source.source),
            saved: saved_at,
        }));
    }
    for typed in &found.typed {
        let Some(id) = ids::typed_id(&found.gtin, &typed.id) else {
            continue;
        };
        offers.push(OfferLine {
            id,
            offer: typed.offer.clone(),
            competitor_name: competitor_name(table, &typed.offer.competitor),
            verdict: verdict(&typed.offer, typed.proof),
            attribution: attribution(SourceId::Typed),
            saved: None,
            outdated: false,
            typed_proof: Some(typed.proof),
        });
    }
    offers.sort_by(by_rank);
    unknown_sellers.sort_by(|a, b| {
        a.offer
            .price
            .cmp(&b.offer.price)
            .then_with(|| a.offer.merchant_name.cmp(&b.offer.merchant_name))
    });

    let sources = found
        .sources
        .iter()
        .map(|source| SourceStatus {
            source: source.source,
            name: words::name(source.source),
            state: source.state.clone(),
            attribution: attribution(source.source),
            saved: source.saved.map(|stamp| saved(stamp, clock)),
            notes: source.notes.clone(),
        })
        .collect();

    let check_live = match found.code {
        CodeKind::Refused(_) => Vec::new(),
        CodeKind::Retail | CodeKind::Book => check_live(table, options, &product, &offers),
    };

    let mut notes = Vec::new();
    match found.code {
        CodeKind::Refused(why) => notes.push(Note::Refused(why)),
        CodeKind::Book => notes.push(Note::Book),
        CodeKind::Retail => {}
    }
    if options.store.is_none() && !matches!(found.code, CodeKind::Refused(_)) {
        notes.push(Note::PickStore);
    }
    if found.code == CodeKind::Retail
        && found.offline
        && found.saved_product.is_none()
        && found.answers.is_empty()
    {
        notes.push(Note::NeedsNetwork);
    }

    Report {
        gtin: found.gtin.clone(),
        code: found.code,
        identity,
        offers,
        unknown_sellers,
        sources,
        check_live,
        notes,
        offline: found.offline,
        saved_from: oldest.map(|at| local_day(at, clock.utc_offset_mins)),
        finished: found.finished,
    }
}

/// The credit lines of the sources `product`'s fields came from.
fn credits(product: &Product) -> Vec<&'static str> {
    let mut credits: Vec<&'static str> = Vec::new();
    for (_, source) in &product.field_sources {
        let credit = attribution(*source);
        if !credit.is_empty() && !credits.contains(&credit) {
            credits.push(credit);
        }
    }
    credits
}
