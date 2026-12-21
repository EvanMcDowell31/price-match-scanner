//! Storage (T31): the [`Store`] trait over the IndexedDB database `pms`
//! (schema v1) and its records: settings, keys, products, offers, typed
//! prices, purchases and scans (docs/PLAN.md 1.4). `crate::state`'s
//! `load_settings` and `save_settings` read and write settings through it.
//!
//! [`Store`] is object safe and works in JSON text, one object store per
//! [`Kind`] with explicit string keys. It has two implementations that pass
//! the same tests ([`conformance`]): IndexedDB (`idb::IdbStore`, wasm only)
//! and memory ([`memory::MemoryStore`], for native tests).
//!
//! The typed methods are inherent methods of `dyn Store`, so they work on
//! the `Rc<dyn Store>` that [`use_store`] returns: `get`, `put`, `put_all`,
//! `delete` and `list` for any [`Record`]; and `settings`, `source_key`,
//! `relay`, `clear_keys`, `product`, `offers`, `offers_from`,
//! `typed_prices`, `purchases`, `save_purchase`, `record_scan`,
//! `recent_scans`, `prune` and `estimate`.
//!
//! The cache rules (docs/PLAN.md 5) are plain functions and constants:
//! [`ttl`], [`max_age`], [`PRODUCT_MAX_AGE`], [`BEST_BUY_MAX_AGE`],
//! [`SCAN_LIMIT`] and [`scans_to_drop`].

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use futures::future::LocalBoxFuture;
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use leptos::prelude::{GetValue as _, LocalStorage, StoredValue, provide_context, use_context};
use pms_core::{
    Cents, Channel, Gtin14, Offer, Product, ProductField, ProofForm, RetailerId, SourceId,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::state::Settings;

pub mod export;
#[cfg(target_arch = "wasm32")]
pub mod idb;
pub mod memory;
pub mod migrate;

/// The IndexedDB database's name.
pub const DB_NAME: &str = "pms";

/// The key of the one settings record.
pub const SETTINGS_KEY: &str = "settings";

/// The key of the relay's record in the `keys` store.
pub const RELAY_SLOT: &str = "relay";

/// How many scans the app keeps: the last 200 GTINs scanned.
pub const SCAN_LIMIT: usize = 200;

/// How long a product stays saved after it was fetched.
pub const PRODUCT_MAX_AGE: SignedDuration = days(30);

/// How long a stale price list stays saved (for offline use) after it was
/// fetched, unless its source allows less ([`max_age`]).
pub const OFFER_MAX_AGE: SignedDuration = days(30);

/// Best Buy's terms: its data may be kept 72 hours at most, whatever any
/// TTL says (docs/PLAN.md 5).
pub const BEST_BUY_MAX_AGE: SignedDuration = SignedDuration::from_hours(72);

const fn days(n: i64) -> SignedDuration {
    SignedDuration::from_hours(24 * n)
}

/// How long a source's answer counts as fresh (docs/PLAN.md 5). A price
/// list past it is still shown offline, marked stale, until [`max_age`].
///
/// `Typed` has no TTL of its own: typed prices keep until deleted, in their
/// own store; 30 days is given for completeness.
pub fn ttl(source: SourceId) -> SignedDuration {
    match source {
        SourceId::OpenFoodFacts | SourceId::OpenProductsFacts | SourceId::OpenBeautyFacts => {
            days(30)
        }
        SourceId::OpenPrices | SourceId::SearchApi | SourceId::Serper | SourceId::BestBuy => {
            SignedDuration::from_hours(6)
        }
        SourceId::UpcItemDb => SignedDuration::from_hours(24),
        SourceId::Keepa => SignedDuration::from_hours(1),
        SourceId::Typed => days(30),
    }
}

/// How long anything from `source` may stay on the device at all, fresh or
/// stale: 72 hours for Best Buy ([`BEST_BUY_MAX_AGE`]), else
/// [`OFFER_MAX_AGE`].
pub fn max_age(source: SourceId) -> SignedDuration {
    match source {
        SourceId::BestBuy => BEST_BUY_MAX_AGE,
        _ => OFFER_MAX_AGE,
    }
}

/// The kinds of record, one IndexedDB object store each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Settings,
    Keys,
    Products,
    Offers,
    TypedPrices,
    Purchases,
    Scans,
}

impl Kind {
    /// Every kind, in the order schema v1 creates their stores.
    pub const ALL: [Kind; 7] = [
        Kind::Settings,
        Kind::Keys,
        Kind::Products,
        Kind::Offers,
        Kind::TypedPrices,
        Kind::Purchases,
        Kind::Scans,
    ];

    /// The object store's name; also the field's name in a backup.
    pub fn store_name(self) -> &'static str {
        match self {
            Kind::Settings => "settings",
            Kind::Keys => "keys",
            Kind::Products => "products",
            Kind::Offers => "offers",
            Kind::TypedPrices => "typed_prices",
            Kind::Purchases => "purchases",
            Kind::Scans => "scans",
        }
    }

    /// The kind whose object store is `name`.
    pub fn from_store_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.store_name() == name)
    }

    /// One record of this kind, in plain words.
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Settings => "settings",
            Kind::Keys => "key",
            Kind::Products => "product",
            Kind::Offers => "price list",
            Kind::TypedPrices => "typed price",
            Kind::Purchases => "purchase",
            Kind::Scans => "scan",
        }
    }
}

/// Why the store failed. The messages are plain words that read after
/// "… could not be saved: ".
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    /// The browser keeps no data for the app: IndexedDB is missing or
    /// blocked (some private modes), or the database won't open.
    #[error("this browser won't keep data for the app ({0})")]
    Unavailable(String),
    /// The browser's storage for the app is full.
    #[error("the browser's storage for the app is full")]
    Full,
    /// Another tab runs a newer version of the app, which changed the
    /// saved data.
    #[error("a newer version of the app has changed the saved data: reload the page")]
    Outdated,
    /// Reading or writing failed for another reason.
    #[error("the browser's storage failed ({0})")]
    Failed(String),
    /// A saved record can't be read back. For keys the message never
    /// quotes the record.
    #[error("{}", corrupt_text(.kind, .key, .message))]
    Corrupt {
        kind: Kind,
        key: String,
        message: String,
    },
    /// A record was refused before anything was written: it breaks a rule
    /// of its kind ([`Record::validate`]).
    #[error("the {} can't be saved: {message}", .kind.noun())]
    Invalid { kind: Kind, message: String },
}

fn corrupt_text(kind: &Kind, key: &str, message: &str) -> String {
    match kind {
        Kind::Settings => format!("the saved settings are damaged: {message}"),
        _ => format!("a saved {} is damaged ({key}): {message}", kind.noun()),
    }
}

fn corrupt(kind: Kind, key: &str, message: impl Into<String>) -> StoreError {
    StoreError::Corrupt {
        kind,
        key: key.to_owned(),
        message: message.into(),
    }
}

/// A record kind's rules: its object store, its key and what makes it
/// valid. Records are stored as their JSON text.
pub trait Record: Serialize + DeserializeOwned {
    /// The object store it lives in.
    const KIND: Kind;

    /// Its key in that store. Keys are ASCII, so IndexedDB and the memory
    /// store list them in the same order.
    fn key(&self) -> String;

    /// Checks the record before it is written or imported.
    ///
    /// # Errors
    /// The rule it breaks, as a plain phrase ("the price paid is below
    /// zero").
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// One stored record: its kind, key and JSON text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub key: String,
    pub json: String,
}

/// What [`Store`]'s methods return.
pub type StoreFuture<'a, T> = LocalBoxFuture<'a, Result<T, StoreError>>;

/// A key-value store of JSON text, one object store per [`Kind`].
///
/// Object safe, so the app holds an `Rc<dyn Store>`; the typed methods
/// (`get`, `put`, `list`, `product`, `save_purchase`, …) are inherent
/// methods of `dyn Store` built on these. Every call runs in a transaction
/// of its own.
pub trait Store {
    /// The JSON text under `key`, if any.
    fn get_json<'a>(&'a self, kind: Kind, key: &'a str) -> StoreFuture<'a, Option<String>>;

    /// Every record of `kind` whose key starts with `prefix` (`""` for
    /// all), in key order.
    fn list_json<'a>(&'a self, kind: Kind, prefix: &'a str) -> StoreFuture<'a, Vec<Entry>>;

    /// Writes `entries`, replacing records under the same keys, in one
    /// transaction: all are written or none.
    fn put_json(&self, entries: Vec<Entry>) -> StoreFuture<'_, ()>;

    /// Deletes the records of `kind` under `keys`; a missing key is no
    /// error.
    fn delete_json(&self, kind: Kind, keys: Vec<String>) -> StoreFuture<'_, ()>;

    /// Deletes every record of `kind`.
    fn clear_kind(&self, kind: Kind) -> StoreFuture<'_, ()>;

    /// Asks the browser to keep the app's data under storage pressure
    /// (`navigator.storage.persist()`), without waiting for the answer.
    fn request_persistence(&self);

    /// The browser's own estimate of the origin's usage and quota, where it
    /// gives one.
    fn browser_estimate(&self) -> StoreFuture<'_, Option<BrowserEstimate>>;
}

/// A record as read from the cache, and whether it is still fresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cached<T> {
    pub record: T,
    pub freshness: Freshness,
}

impl<T> Cached<T> {
    pub fn is_fresh(&self) -> bool {
        self.freshness == Freshness::Fresh
    }
}

/// Whether cached data may be shown as current. Stale data is shown only
/// marked as such (offline), and fetched again when online.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    Stale,
}

impl Record for Settings {
    const KIND: Kind = Kind::Settings;

    fn key(&self) -> String {
        SETTINGS_KEY.to_owned()
    }
}

/// A key or token, kept as plain text (docs/PLAN.md A2). `Debug` never
/// shows it, there is no `Display`, and [`Secret::masked`] shows only its
/// last 4 characters.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The key itself, for the request that needs it. Never log it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The key for display: `••••` and its last 4 characters. A key of 8
    /// characters or fewer shows none of them, as 4 would be half of it.
    pub fn masked(&self) -> String {
        let count = self.0.chars().count();
        if count <= 8 {
            return "••••".to_owned();
        }
        let tail: String = self.0.chars().skip(count - 4).collect();
        format!("••••{tail}")
    }

    fn check(&self) -> Result<(), String> {
        if self.0.is_empty() {
            return Err("it is empty".to_owned());
        }
        if self.0.chars().count() > 512 {
            return Err("it is longer than 512 characters".to_owned());
        }
        if self.0.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("it has spaces or invisible characters in it".to_owned());
        }
        Ok(())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// A browser-direct source that takes the user's own key (docs/PLAN.md
/// A2), one record each in the `keys` store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    SearchApi,
    Serper,
    /// UPCitemdb's paid plan (the free trial takes no key).
    UpcItemDbPaid,
}

impl KeySource {
    pub const ALL: [KeySource; 3] = [
        KeySource::SearchApi,
        KeySource::Serper,
        KeySource::UpcItemDbPaid,
    ];

    /// The source the key is for.
    pub fn source(self) -> SourceId {
        match self {
            KeySource::SearchApi => SourceId::SearchApi,
            KeySource::Serper => SourceId::Serper,
            KeySource::UpcItemDbPaid => SourceId::UpcItemDb,
        }
    }

    /// Its key in the `keys` store.
    pub fn slot(self) -> &'static str {
        match self {
            KeySource::SearchApi => "search_api",
            KeySource::Serper => "serper",
            KeySource::UpcItemDbPaid => "upc_item_db_paid",
        }
    }
}

/// The user's key for a browser-direct source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceKey {
    pub source: KeySource,
    pub key: Secret,
}

/// How the app reaches the relay: its origin and this device's token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayAccess {
    /// `https://host[:port]` (or `http://` for a local relay), with no
    /// path or trailing slash.
    pub origin: String,
    pub token: Secret,
}

/// A record of the `keys` store: one per [`KeySource`] (key
/// [`KeySource::slot`]) and one for the relay (key [`RELAY_SLOT`]).
/// Never logged, and exported only when the user asks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum KeyRecord {
    Source(SourceKey),
    Relay(RelayAccess),
}

impl Record for KeyRecord {
    const KIND: Kind = Kind::Keys;

    fn key(&self) -> String {
        match self {
            KeyRecord::Source(key) => key.source.slot().to_owned(),
            KeyRecord::Relay(_) => RELAY_SLOT.to_owned(),
        }
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            KeyRecord::Source(key) => key.key.check().map_err(|why| format!("the key: {why}")),
            KeyRecord::Relay(relay) => {
                if !is_origin(&relay.origin) {
                    return Err("the relay's address must be https:// (or http:// for a \
                                local relay) and a host, with no path"
                        .to_owned());
                }
                relay
                    .token
                    .check()
                    .map_err(|why| format!("the device token: {why}"))
            }
        }
    }
}

/// Whether `text` is a bare web origin: `https://` or `http://`, then a
/// host and maybe a port, and nothing after.
fn is_origin(text: &str) -> bool {
    strip_web_scheme(text).is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    })
}

/// `text` after `https://` or `http://`, in any case.
fn strip_web_scheme(text: &str) -> Option<&str> {
    ["https://", "http://"].into_iter().find_map(|scheme| {
        text.get(..scheme.len())
            .filter(|head| head.eq_ignore_ascii_case(scheme))
            .and_then(|_| text.get(scheme.len()..))
    })
}

/// Whether `url` is a web address the app may show as a link: `https://`
/// or `http://`, a host, and no spaces or invisible characters. Offers
/// with any other link are refused, so check sources' links with it first.
pub fn is_web_url(url: &str) -> bool {
    strip_web_scheme(url).is_some_and(|rest| {
        !rest.is_empty()
            && !rest.starts_with('/')
            && !url.chars().any(|c| c.is_whitespace() || c.is_control())
    })
}

/// What a source said for a field the user typed over, kept so that
/// clearing the user's value shows the source's again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Covered {
    pub field: ProductField,
    pub source: SourceId,
    pub value: String,
}

/// A product as the sources described it, kept 30 days
/// ([`PRODUCT_MAX_AGE`]); fields from Best Buy go after 72 hours
/// ([`BEST_BUY_MAX_AGE`]). Fields the user corrected carry
/// [`SourceId::Typed`] in `field_sources`: keep them when refreshing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductRecord {
    pub product: Product,
    /// When the sources answered.
    pub fetched_at: Timestamp,
    /// The sources asked, whether or not they knew the product.
    #[serde(default)]
    pub sources_asked: Vec<SourceId>,
    /// What the sources said under the fields the user typed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covered: Vec<Covered>,
}

impl ProductRecord {
    pub fn new(product: Product, fetched_at: Timestamp, sources_asked: Vec<SourceId>) -> Self {
        Self {
            product,
            fetched_at,
            sources_asked,
            covered: Vec::new(),
        }
    }

    /// The key of `gtin14`'s product.
    pub fn key_for(gtin14: &Gtin14) -> String {
        gtin14.as_str().to_owned()
    }

    /// The record as the cache returns it at `now`: `None` once 30 days
    /// old; stale and without its Best Buy fields once those are 72 hours
    /// old; else fresh.
    pub fn as_of(&self, now: Timestamp) -> Option<Cached<ProductRecord>> {
        let age = now.duration_since(self.fetched_at);
        if age > PRODUCT_MAX_AGE {
            return None;
        }
        if age > BEST_BUY_MAX_AGE && self.has_best_buy_fields() {
            return Some(Cached {
                record: self.without_best_buy(),
                freshness: Freshness::Stale,
            });
        }
        Some(Cached {
            record: self.clone(),
            freshness: Freshness::Fresh,
        })
    }

    pub fn has_best_buy_fields(&self) -> bool {
        self.has_fields_from(SourceId::BestBuy)
    }

    /// Whether `source` gave any field, shown or typed over.
    pub fn has_fields_from(&self, source: SourceId) -> bool {
        self.product.field_sources.iter().any(|(_, s)| *s == source)
            || self.covered.iter().any(|covered| covered.source == source)
    }

    /// The record without the fields Best Buy gave.
    pub fn without_best_buy(&self) -> ProductRecord {
        let mut record = self.clone();
        let product = &mut record.product;
        for (field, source) in &self.product.field_sources {
            if *source != SourceId::BestBuy {
                continue;
            }
            let value = match field {
                ProductField::Name => &mut product.name,
                ProductField::Brand => &mut product.brand,
                ProductField::Model => &mut product.model,
                ProductField::Size => &mut product.size,
                ProductField::Color => &mut product.color,
                ProductField::Category => &mut product.category,
            };
            *value = None;
        }
        product
            .field_sources
            .retain(|(_, source)| *source != SourceId::BestBuy);
        record
            .covered
            .retain(|covered| covered.source != SourceId::BestBuy);
        record
    }
}

impl Record for ProductRecord {
    const KIND: Kind = Kind::Products;

    fn key(&self) -> String {
        Self::key_for(&self.product.gtin14)
    }
}

/// What one source said about one product's prices, and until when that
/// counts as fresh. Key: `{gtin14}/{source}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferRecord {
    pub gtin14: Gtin14,
    pub source: SourceId,
    /// Each has `source` as its source; none means the source had no price.
    #[serde(default)]
    pub offers: Vec<Offer>,
    /// When the source answered: for a relay source, the relay's
    /// `fetched_at`, so Best Buy's 72 hours count from Best Buy's answer.
    pub fetched_at: Timestamp,
    /// When the answer turns stale: `fetched_at` plus the source's [`ttl`],
    /// never past its [`max_age`].
    pub expires_at: Timestamp,
    /// The source's notes, as given.
    #[serde(default)]
    pub notes: Vec<String>,
}

impl OfferRecord {
    /// A record that turns stale after `source`'s TTL.
    pub fn new(
        gtin14: Gtin14,
        source: SourceId,
        offers: Vec<Offer>,
        fetched_at: Timestamp,
    ) -> Self {
        let expires_at = fetched_at
            .checked_add(ttl(source).min(max_age(source)))
            .unwrap_or(fetched_at);
        Self {
            gtin14,
            source,
            offers,
            fetched_at,
            expires_at,
            notes: Vec::new(),
        }
    }

    /// The key of `source`'s price list for `gtin14`.
    pub fn key_for(gtin14: &Gtin14, source: SourceId) -> String {
        format!("{}/{}", gtin14.as_str(), source_slug(source))
    }

    /// The record as the cache returns it at `now`: `None` past its
    /// source's [`max_age`]; stale from `expires_at`; else fresh.
    pub fn as_of(&self, now: Timestamp) -> Option<Cached<OfferRecord>> {
        if now.duration_since(self.fetched_at) > max_age(self.source) {
            return None;
        }
        let freshness = if now >= self.expires_at {
            Freshness::Stale
        } else {
            Freshness::Fresh
        };
        Some(Cached {
            record: self.clone(),
            freshness,
        })
    }
}

impl Record for OfferRecord {
    const KIND: Kind = Kind::Offers;

    fn key(&self) -> String {
        Self::key_for(&self.gtin14, self.source)
    }

    fn validate(&self) -> Result<(), String> {
        if self.source == SourceId::Typed {
            return Err("typed prices go in their own list".to_owned());
        }
        for (n, offer) in self.offers.iter().enumerate() {
            if offer.source != self.source {
                return Err(format!("offer {} comes from another source", n + 1));
            }
            check_offer(offer).map_err(|why| format!("offer {}: {why}", n + 1))?;
        }
        if self.expires_at < self.fetched_at {
            return Err("it expires before it was fetched".to_owned());
        }
        let latest = self
            .fetched_at
            .checked_add(max_age(self.source))
            .unwrap_or(self.fetched_at);
        if self.expires_at > latest {
            return Err("it would be kept longer than its source allows".to_owned());
        }
        Ok(())
    }
}

/// A source's name in keys: its serde name.
fn source_slug(source: SourceId) -> &'static str {
    match source {
        SourceId::OpenFoodFacts => "open_food_facts",
        SourceId::OpenProductsFacts => "open_products_facts",
        SourceId::OpenBeautyFacts => "open_beauty_facts",
        SourceId::OpenPrices => "open_prices",
        SourceId::UpcItemDb => "upc_item_db",
        SourceId::SearchApi => "search_api",
        SourceId::Serper => "serper",
        SourceId::Keepa => "keepa",
        SourceId::BestBuy => "best_buy",
        SourceId::Typed => "typed",
    }
}

fn check_offer(offer: &Offer) -> Result<(), String> {
    if offer.price < Cents::ZERO {
        return Err("the price is below zero".to_owned());
    }
    if offer
        .shipping
        .is_some_and(|shipping| shipping < Cents::ZERO)
    {
        return Err("the shipping is below zero".to_owned());
    }
    if offer.url.as_deref().is_some_and(|url| !is_web_url(url)) {
        return Err("the link isn't a web address".to_owned());
    }
    Ok(())
}

/// Whether `id` is a record id: 1 to 64 of `A–Z a–z 0–9 _ -`. Purchase ids
/// also name calendar reminders, so nothing else is allowed.
fn is_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

thread_local! {
    static LAST_ID: Cell<i64> = const { Cell::new(i64::MIN) };
}

/// A new record id: the milliseconds since 1970 at `now`, bumped so no two
/// ids made in a session are the same.
pub fn new_id(now: Timestamp) -> String {
    let id = LAST_ID.with(|last| {
        let id = now.as_millisecond().max(last.get().saturating_add(1));
        last.set(id);
        id
    });
    id.to_string()
}

/// A price the user typed for a product, kept until deleted. Key:
/// `{gtin14}/{id}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedPriceRecord {
    /// From [`new_id`].
    pub id: String,
    pub gtin14: Gtin14,
    /// Competitor, price, link, seller, stock and when it was seen
    /// (`observed_at`); its source is [`SourceId::Typed`].
    pub offer: Offer,
    /// What the user will show the cashier.
    pub proof: ProofForm,
    pub saved_at: Timestamp,
}

impl TypedPriceRecord {
    /// The start of the keys of `gtin14`'s typed prices.
    pub fn prefix_for(gtin14: &Gtin14) -> String {
        format!("{}/", gtin14.as_str())
    }
}

impl Record for TypedPriceRecord {
    const KIND: Kind = Kind::TypedPrices;

    fn key(&self) -> String {
        format!("{}/{}", self.gtin14.as_str(), self.id)
    }

    fn validate(&self) -> Result<(), String> {
        if !is_id(&self.id) {
            return Err("its id isn't a record id".to_owned());
        }
        if self.offer.source != SourceId::Typed {
            return Err("its offer must be marked as typed".to_owned());
        }
        check_offer(&self.offer)
    }
}

/// A purchase the user recorded, kept until deleted. Key: `id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseRecord {
    /// From [`new_id`]; it also names the purchase's reminders.
    pub id: String,
    pub gtin14: Gtin14,
    #[serde(default)]
    pub product_name: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// The store it was bought at.
    pub store: RetailerId,
    pub price_paid: Cents,
    pub purchased_on: Date,
    pub channel: Channel,
    /// The receipt or delivery date, when it differs from the purchase
    /// date (pms-policy's `Purchase::received`).
    #[serde(default)]
    pub received_on: Option<Date>,
    #[serde(default)]
    pub note: Option<String>,
    /// The competitor's offer the user asked the store to match, if any.
    #[serde(default)]
    pub matched_offer: Option<Offer>,
    /// The member tier the user held at the store when they saved the
    /// purchase (Settings › Where you shop), by the policy's name for it. A
    /// tier can lengthen the store's own window (pms-policy's
    /// `Purchase::member_tier`). Left out of the JSON when there is none, so
    /// older saves and exports keep their shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_tier: Option<String>,
    pub saved_at: Timestamp,
}

impl Record for PurchaseRecord {
    const KIND: Kind = Kind::Purchases;

    fn key(&self) -> String {
        self.id.clone()
    }

    fn validate(&self) -> Result<(), String> {
        if !is_id(&self.id) {
            return Err("its id isn't a record id".to_owned());
        }
        if self.price_paid < Cents::ZERO {
            return Err("the price paid is below zero".to_owned());
        }
        if self
            .received_on
            .is_some_and(|received| received < self.purchased_on)
        {
            return Err("it arrived before it was bought".to_owned());
        }
        match &self.matched_offer {
            Some(offer) => check_offer(offer).map_err(|why| format!("the matched offer: {why}")),
            None => Ok(()),
        }
    }
}

/// How a barcode was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanMethod {
    Camera,
    Typed,
}

/// A GTIN scanned. Key: the GTIN, so scanning it again moves it to the
/// top; the last [`SCAN_LIMIT`] are kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanRecord {
    pub gtin14: Gtin14,
    pub scanned_at: Timestamp,
    pub method: ScanMethod,
}

impl Record for ScanRecord {
    const KIND: Kind = Kind::Scans;

    fn key(&self) -> String {
        self.gtin14.as_str().to_owned()
    }
}

/// Newest first, the GTIN breaking ties.
fn newest_scans_first(scans: &mut [ScanRecord]) {
    scans.sort_by(|a, b| {
        b.scanned_at
            .cmp(&a.scanned_at)
            .then_with(|| b.gtin14.cmp(&a.gtin14))
    });
}

/// The keys of the scans beyond the newest [`SCAN_LIMIT`], to delete.
pub fn scans_to_drop(scans: &[ScanRecord]) -> Vec<String> {
    let mut scans = scans.to_vec();
    newest_scans_first(&mut scans);
    scans.iter().skip(SCAN_LIMIT).map(Record::key).collect()
}

/// What one kind of record takes: its keys and JSON text, the same in
/// both stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct KindSize {
    pub kind: Kind,
    pub records: usize,
    pub bytes: u64,
}

/// The browser's figures for the whole origin
/// (`navigator.storage.estimate()`), the service worker's cache included.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BrowserEstimate {
    pub usage: Option<u64>,
    pub quota: Option<u64>,
}

/// What the app's data takes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SizeEstimate {
    pub kinds: Vec<KindSize>,
    /// `None` natively, and where the browser gives no estimate.
    pub browser: Option<BrowserEstimate>,
}

impl SizeEstimate {
    pub fn records(&self) -> usize {
        self.kinds.iter().map(|kind| kind.records).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.kinds.iter().map(|kind| kind.bytes).sum()
    }

    pub fn of(&self, kind: Kind) -> Option<KindSize> {
        self.kinds.iter().copied().find(|size| size.kind == kind)
    }
}

/// What `prune` removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Pruned {
    /// Products past 30 days.
    pub products: usize,
    /// Products that lost their Best Buy fields after 72 hours.
    pub best_buy_fields: usize,
    /// Price lists past their source's [`max_age`].
    pub offers: usize,
    /// Scans beyond the last [`SCAN_LIMIT`].
    pub scans: usize,
}

/// `record`, checked and encoded for [`Store::put_json`].
fn entry<R: Record>(record: &R) -> Result<Entry, StoreError> {
    record.validate().map_err(|message| StoreError::Invalid {
        kind: R::KIND,
        message,
    })?;
    let json = serde_json::to_string(record).map_err(|err| StoreError::Invalid {
        kind: R::KIND,
        message: err.to_string(),
    })?;
    Ok(Entry {
        kind: R::KIND,
        key: record.key(),
        json,
    })
}

/// The record saved under `key`, checking it belongs there. The error for
/// a key record never quotes it.
fn decode<R: Record>(key: &str, json: &str) -> Result<R, StoreError> {
    let record: R = serde_json::from_str(json).map_err(|err| {
        let message = match R::KIND {
            Kind::Keys => "it can't be read".to_owned(),
            _ => err.to_string(),
        };
        corrupt(R::KIND, key, message)
    })?;
    if record.key() != key {
        return Err(corrupt(R::KIND, key, "it is filed under another key"));
    }
    Ok(record)
}

fn to_u64(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

impl<'s> dyn Store + 's {
    /// The record of kind `R` under `key`.
    ///
    /// # Errors
    /// [`StoreError::Corrupt`] when it can't be read back.
    pub async fn get<R: Record>(&self, key: &str) -> Result<Option<R>, StoreError> {
        match self.get_json(R::KIND, key).await? {
            Some(json) => decode(key, &json).map(Some),
            None => Ok(None),
        }
    }

    /// Checks and writes `record`, replacing any under its key.
    ///
    /// # Errors
    /// [`StoreError::Invalid`] when it breaks its kind's rules; nothing is
    /// written then.
    pub async fn put<R: Record>(&self, record: &R) -> Result<(), StoreError> {
        let entry = entry(record)?;
        self.put_json(vec![entry]).await
    }

    /// Checks and writes `records` in one transaction.
    ///
    /// # Errors
    /// [`StoreError::Invalid`] for the first that breaks its kind's rules;
    /// nothing is written then.
    pub async fn put_all<R: Record>(&self, records: &[R]) -> Result<(), StoreError> {
        let entries = records.iter().map(entry).collect::<Result<Vec<_>, _>>()?;
        if entries.is_empty() {
            return Ok(());
        }
        self.put_json(entries).await
    }

    /// Deletes the record of kind `R` under `key`, if any.
    pub async fn delete<R: Record>(&self, key: &str) -> Result<(), StoreError> {
        self.delete_json(R::KIND, vec![key.to_owned()]).await
    }

    /// The records of kind `R` whose keys start with `prefix` (`""` for
    /// all), in key order. One that can't be read is skipped with a
    /// console warning, so a damaged record hides no others.
    pub async fn list<R: Record>(&self, prefix: &str) -> Result<Vec<R>, StoreError> {
        let entries = self.list_json(R::KIND, prefix).await?;
        Ok(entries
            .iter()
            .filter_map(|entry| match decode(&entry.key, &entry.json) {
                Ok(record) => Some(record),
                Err(err) => {
                    leptos::logging::warn!("Skipped saved data: {err}");
                    None
                }
            })
            .collect())
    }

    /// The saved settings, or the defaults when none are saved.
    pub async fn settings(&self) -> Result<Settings, StoreError> {
        Ok(self
            .get::<Settings>(SETTINGS_KEY)
            .await?
            .unwrap_or_default())
    }

    /// The user's key for `source`, if saved.
    pub async fn source_key(&self, source: KeySource) -> Result<Option<Secret>, StoreError> {
        Ok(match self.get::<KeyRecord>(source.slot()).await? {
            Some(KeyRecord::Source(key)) => Some(key.key),
            _ => None,
        })
    }

    /// The relay's origin and this device's token, if saved.
    pub async fn relay(&self) -> Result<Option<RelayAccess>, StoreError> {
        Ok(match self.get::<KeyRecord>(RELAY_SLOT).await? {
            Some(KeyRecord::Relay(relay)) => Some(relay),
            _ => None,
        })
    }

    /// Forgets every key and the relay token ("Forget all keys").
    pub async fn clear_keys(&self) -> Result<(), StoreError> {
        self.clear_kind(Kind::Keys).await
    }

    /// `gtin14`'s saved product at `now` ([`ProductRecord::as_of`]).
    pub async fn product(
        &self,
        gtin14: &Gtin14,
        now: Timestamp,
    ) -> Result<Option<Cached<ProductRecord>>, StoreError> {
        Ok(self
            .get::<ProductRecord>(&ProductRecord::key_for(gtin14))
            .await?
            .and_then(|record| record.as_of(now)))
    }

    /// `gtin14`'s saved price lists at `now`, one per source, in key order
    /// ([`OfferRecord::as_of`]).
    pub async fn offers(
        &self,
        gtin14: &Gtin14,
        now: Timestamp,
    ) -> Result<Vec<Cached<OfferRecord>>, StoreError> {
        let records = self
            .list::<OfferRecord>(&format!("{}/", gtin14.as_str()))
            .await?;
        Ok(records
            .iter()
            .filter_map(|record| record.as_of(now))
            .collect())
    }

    /// `source`'s saved price list for `gtin14` at `now`.
    pub async fn offers_from(
        &self,
        gtin14: &Gtin14,
        source: SourceId,
        now: Timestamp,
    ) -> Result<Option<Cached<OfferRecord>>, StoreError> {
        Ok(self
            .get::<OfferRecord>(&OfferRecord::key_for(gtin14, source))
            .await?
            .and_then(|record| record.as_of(now)))
    }

    /// The prices the user typed for `gtin14`, newest seen first.
    pub async fn typed_prices(&self, gtin14: &Gtin14) -> Result<Vec<TypedPriceRecord>, StoreError> {
        let mut prices = self
            .list::<TypedPriceRecord>(&TypedPriceRecord::prefix_for(gtin14))
            .await?;
        prices.sort_by(|a, b| {
            b.offer
                .observed_at
                .cmp(&a.offer.observed_at)
                .then_with(|| b.saved_at.cmp(&a.saved_at))
        });
        Ok(prices)
    }

    /// Every purchase, newest bought first.
    pub async fn purchases(&self) -> Result<Vec<PurchaseRecord>, StoreError> {
        let mut purchases = self.list::<PurchaseRecord>("").await?;
        purchases.sort_by(|a, b| {
            b.purchased_on
                .cmp(&a.purchased_on)
                .then_with(|| b.saved_at.cmp(&a.saved_at))
        });
        Ok(purchases)
    }

    /// Saves `purchase`. Once the first purchase is saved, asks the browser
    /// to keep the app's data ([`Store::request_persistence`]).
    pub async fn save_purchase(&self, purchase: &PurchaseRecord) -> Result<(), StoreError> {
        let first = self.list_json(Kind::Purchases, "").await?.is_empty();
        self.put(purchase).await?;
        if first {
            self.request_persistence();
        }
        Ok(())
    }

    /// Records a scan, then drops the scans beyond the last
    /// [`SCAN_LIMIT`].
    pub async fn record_scan(&self, scan: &ScanRecord) -> Result<(), StoreError> {
        self.put(scan).await?;
        self.trim_scans().await.map(drop)
    }

    async fn trim_scans(&self) -> Result<usize, StoreError> {
        let beyond = scans_to_drop(&self.list::<ScanRecord>("").await?);
        let count = beyond.len();
        if count > 0 {
            self.delete_json(Kind::Scans, beyond).await?;
        }
        Ok(count)
    }

    /// The last [`SCAN_LIMIT`] GTINs scanned, newest first.
    pub async fn recent_scans(&self) -> Result<Vec<ScanRecord>, StoreError> {
        let mut scans = self.list::<ScanRecord>("").await?;
        newest_scans_first(&mut scans);
        scans.truncate(SCAN_LIMIT);
        Ok(scans)
    }

    /// Drops what the cache rules no longer allow at `now`: products past
    /// 30 days, Best Buy fields past 72 hours, price lists past their
    /// source's [`max_age`], and scans beyond the last [`SCAN_LIMIT`]. The
    /// app runs it at start.
    pub async fn prune(&self, now: Timestamp) -> Result<Pruned, StoreError> {
        let mut pruned = Pruned::default();

        let mut old = Vec::new();
        let mut trimmed = Vec::new();
        for record in self.list::<ProductRecord>("").await? {
            match record.as_of(now) {
                None => old.push(record.key()),
                Some(cached) if cached.record != record => trimmed.push(cached.record),
                Some(_) => {}
            }
        }
        pruned.products = old.len();
        pruned.best_buy_fields = trimmed.len();
        if !old.is_empty() {
            self.delete_json(Kind::Products, old).await?;
        }
        self.put_all(&trimmed).await?;

        let old: Vec<String> = self
            .list::<OfferRecord>("")
            .await?
            .iter()
            .filter(|record| record.as_of(now).is_none())
            .map(Record::key)
            .collect();
        pruned.offers = old.len();
        if !old.is_empty() {
            self.delete_json(Kind::Offers, old).await?;
        }

        pruned.scans = self.trim_scans().await?;
        Ok(pruned)
    }

    /// What each kind of record takes, and the browser's figures where it
    /// gives them.
    pub async fn estimate(&self) -> Result<SizeEstimate, StoreError> {
        let mut kinds = Vec::with_capacity(Kind::ALL.len());
        for kind in Kind::ALL {
            let entries = self.list_json(kind, "").await?;
            kinds.push(KindSize {
                kind,
                records: entries.len(),
                bytes: entries
                    .iter()
                    .map(|entry| to_u64(entry.key.len() + entry.json.len()))
                    .sum(),
            });
        }
        let browser = self.browser_estimate().await?;
        Ok(SizeEstimate { kinds, browser })
    }
}

/// How the page is shown: in a browser tab, or launched from the home
/// screen (`display-mode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayMode {
    Browser,
    MinimalUi,
    Standalone,
    Fullscreen,
}

/// Whether to suggest "Add to Home Screen": Safari on an iPhone, iPod or
/// iPad, in a tab. Safari deletes what a site's script saved after 7 days
/// without a visit, unless the app runs from the home screen
/// (docs/PLAN.md 1.4). An iPad asking for desktop sites says it is a Mac,
/// so it gets no note.
pub fn needs_home_screen_note(user_agent: &str, display_mode: DisplayMode) -> bool {
    const APPLE_MOBILE: [&str; 3] = ["iPhone", "iPod", "iPad"];
    // Other browsers on iOS, and apps' own browsers.
    const NOT_SAFARI: [&str; 12] = [
        "CriOS",
        "FxiOS",
        "EdgiOS",
        "OPiOS",
        "OPT/",
        "GSA/",
        "FBAN",
        "FBAV",
        "Instagram",
        "Line/",
        "DuckDuckGo",
        "YaBrowser",
    ];
    display_mode == DisplayMode::Browser
        && APPLE_MOBILE.iter().any(|token| user_agent.contains(token))
        && user_agent.contains("Safari/")
        && user_agent.contains("Version/")
        && !NOT_SAFARI.iter().any(|token| user_agent.contains(token))
}

/// How this page is shown, from `matchMedia('(display-mode: …)')` and
/// Safari's `navigator.standalone`.
#[cfg(target_arch = "wasm32")]
pub fn display_mode() -> DisplayMode {
    let Some(window) = web_sys::window() else {
        return DisplayMode::Browser;
    };
    let standalone = js_sys::Reflect::get(&window.navigator(), &"standalone".into())
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if standalone {
        return DisplayMode::Standalone;
    }
    [
        ("(display-mode: fullscreen)", DisplayMode::Fullscreen),
        ("(display-mode: standalone)", DisplayMode::Standalone),
        ("(display-mode: minimal-ui)", DisplayMode::MinimalUi),
    ]
    .into_iter()
    .find(|(query, _)| {
        window
            .match_media(query)
            .ok()
            .flatten()
            .is_some_and(|list| list.matches())
    })
    .map_or(DisplayMode::Browser, |(_, mode)| mode)
}

/// [`needs_home_screen_note`] for this browser and page.
#[cfg(target_arch = "wasm32")]
pub fn home_screen_note_needed() -> bool {
    let user_agent = web_sys::window()
        .and_then(|window| window.navigator().user_agent().ok())
        .unwrap_or_default();
    needs_home_screen_note(&user_agent, display_mode())
}

thread_local! {
    static APP_STORE: RefCell<Option<Rc<dyn Store>>> = const { RefCell::new(None) };
}

/// The app's store, opened on first use: IndexedDB in the browser, memory
/// natively. Code outside the view tree (tasks, `load_settings`) reaches
/// the store here; components use [`use_store`].
pub fn app_store() -> Rc<dyn Store> {
    APP_STORE.with(|slot| slot.borrow_mut().get_or_insert_with(open_app_store).clone())
}

fn open_app_store() -> Rc<dyn Store> {
    #[cfg(target_arch = "wasm32")]
    {
        Rc::new(self::idb::IdbStore::open(DB_NAME))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Rc::new(memory::MemoryStore::new())
    }
}

/// The context `App` provides: the app's store.
#[derive(Clone, Copy)]
pub struct AppStore(StoredValue<Rc<dyn Store>, LocalStorage>);

/// Opens the app's store, provides it as context, and drops what the
/// cache rules no longer allow (`prune`). `App` calls it once.
pub fn provide_store() {
    let store = app_store();
    provide_context(AppStore(StoredValue::new_local(store.clone())));
    #[cfg(all(target_arch = "wasm32", feature = "test-clock"))]
    self::idb::install_test_hooks(store.clone());
    leptos::task::spawn_local(async move {
        if let Err(err) = store.prune(Timestamp::now()).await {
            leptos::logging::warn!("Old saved data could not be cleared: {err}");
        }
    });
}

/// The app's store, from the context `App` provides (or [`app_store`]
/// outside it).
pub fn use_store() -> Rc<dyn Store> {
    use_context::<AppStore>()
        .and_then(|store| store.0.try_get_value())
        .unwrap_or_else(app_store)
}

/// Writes a record given as JSON to the store named `kind`, checked as
/// `put` checks it. For test hooks.
#[cfg(any(test, feature = "test-clock"))]
pub async fn put_record_json(store: &dyn Store, kind: &str, json: &str) -> Result<(), String> {
    fn checked<R: Record>(json: &str) -> Result<Entry, String> {
        let record: R = serde_json::from_str(json).map_err(|err| err.to_string())?;
        entry(&record).map_err(|err| err.to_string())
    }
    let kind = Kind::from_store_name(kind).ok_or_else(|| format!("no store is named {kind:?}"))?;
    let entry = match kind {
        Kind::Settings => checked::<Settings>(json),
        Kind::Keys => checked::<KeyRecord>(json),
        Kind::Products => checked::<ProductRecord>(json),
        Kind::Offers => checked::<OfferRecord>(json),
        Kind::TypedPrices => checked::<TypedPriceRecord>(json),
        Kind::Purchases => checked::<PurchaseRecord>(json),
        Kind::Scans => checked::<ScanRecord>(json),
    }?;
    store
        .put_json(vec![entry])
        .await
        .map_err(|err| err.to_string())
}

/// The records of the store named `kind`: a JSON array of their saved
/// text, in key order. For test hooks.
#[cfg(any(test, feature = "test-clock"))]
pub async fn list_records_json(store: &dyn Store, kind: &str) -> Result<String, String> {
    let kind = Kind::from_store_name(kind).ok_or_else(|| format!("no store is named {kind:?}"))?;
    let entries = store
        .list_json(kind, "")
        .await
        .map_err(|err| err.to_string())?;
    let texts: Vec<&str> = entries.iter().map(|entry| entry.json.as_str()).collect();
    Ok(format!("[{}]", texts.join(",")))
}

/// The tests every [`Store`] passes: natively on the memory store, and in
/// the browser on IndexedDB (a test build's `__pmsTestOnlyStore.selfTest()`).
/// Failures come back as errors, never panics.
#[cfg(any(test, feature = "test-clock"))]
pub mod conformance {
    use std::collections::BTreeMap;
    use std::fmt::Debug;
    use std::rc::Rc;

    use jiff::civil::date;
    use jiff::{SignedDuration, Timestamp};
    use pms_core::{
        Cents, Channel, DealKind, Gtin14, IdentityBasis, InStock, Offer, OfferChannel, Product,
        ProductField, ProofForm, RetailerId, Seller, SourceId,
    };

    use super::export::{self, ImportError};
    use super::{
        Entry, KeyRecord, KeySource, Kind, OfferRecord, ProductRecord, Pruned, PurchaseRecord,
        Record, RelayAccess, SCAN_LIMIT, ScanMethod, ScanRecord, Secret, SourceKey, Store,
        StoreError, TypedPriceRecord,
    };
    use crate::state::Settings;

    /// The start of every sample key: no saved or exported text may show
    /// it unless keys were asked for.
    pub const SENTINEL: &str = "SENTINEL-KEY-123";

    /// Text that trips naive code: markup, quotes, a newline, non-ASCII.
    pub const TRICKY: &str = "Drill <img src=x onerror=alert(1)> \"20V\" 'max'\n½ — ✓ 电钻";

    type Check = Result<(), String>;

    fn ensure(ok: bool, what: &str) -> Check {
        if ok { Ok(()) } else { Err(what.to_owned()) }
    }

    fn same<T: PartialEq + Debug>(found: &T, want: &T, what: &str) -> Check {
        if found == want {
            Ok(())
        } else {
            Err(format!("{what}: found {found:?}, want {want:?}"))
        }
    }

    fn text(err: impl ToString) -> String {
        err.to_string()
    }

    /// `now` moved by `secs` seconds.
    fn shift(now: Timestamp, secs: i64) -> Timestamp {
        now.checked_add(SignedDuration::from_secs(secs))
            .unwrap_or(now)
    }

    fn ago(now: Timestamp, hours: i64) -> Timestamp {
        shift(now, -hours * 3600)
    }

    /// The `n`th of a series of valid GTINs.
    pub fn gtin(n: u32) -> Result<Gtin14, String> {
        let body = format!("{:013}", 4_000_000_000_u64 + u64::from(n));
        let digits: Vec<u8> = body.bytes().map(|b| b - b'0').collect();
        let check = pms_core::check_digit(&digits);
        Gtin14::parse(&format!("{body}{check}")).map_err(text)
    }

    fn retailer(id: &str) -> Result<RetailerId, String> {
        RetailerId::new(id).map_err(text)
    }

    /// An offer from `source` at `price` cents, seen at `seen`.
    pub fn offer(source: SourceId, price: i64, seen: Timestamp) -> Result<Offer, String> {
        Ok(Offer {
            competitor: retailer("target")?,
            merchant_name: Some(TRICKY.to_owned()),
            seller: Seller::FirstParty,
            price: Cents(price),
            shipping: Some(Cents::ZERO),
            in_stock: InStock::Yes,
            channel: OfferChannel::Online,
            url: Some("https://shop.example/item?id=1&q=%22drill%22".to_owned()),
            observed_at: seen,
            model: Some("DR-100".to_owned()),
            identity: if source == SourceId::Typed {
                IdentityBasis::UserAsserted
            } else {
                IdentityBasis::ExactGtin
            },
            deal_flags: vec![DealKind::Coupon],
            source,
        })
    }

    /// A product from UPCitemdb, with a model from Best Buy if `best_buy`.
    pub fn product(gtin14: &Gtin14, fetched_at: Timestamp, best_buy: bool) -> ProductRecord {
        let mut product = Product::bare(gtin14.clone());
        product.name = Some(TRICKY.to_owned());
        product.brand = Some("Acme".to_owned());
        product.field_sources = vec![
            (ProductField::Name, SourceId::UpcItemDb),
            (ProductField::Brand, SourceId::UpcItemDb),
        ];
        if best_buy {
            product.model = Some("DR-100".to_owned());
            product
                .field_sources
                .push((ProductField::Model, SourceId::BestBuy));
        }
        ProductRecord::new(
            product,
            fetched_at,
            vec![SourceId::UpcItemDb, SourceId::BestBuy],
        )
    }

    /// A purchase made on `day` December 2026, delivered the same day.
    pub fn purchase(
        id: &str,
        gtin14: &Gtin14,
        day: i8,
        now: Timestamp,
    ) -> Result<PurchaseRecord, String> {
        Ok(PurchaseRecord {
            id: id.to_owned(),
            gtin14: gtin14.clone(),
            product_name: Some(TRICKY.to_owned()),
            model: Some("DR-100".to_owned()),
            store: retailer("home-depot")?,
            price_paid: Cents(12_999),
            purchased_on: date(2026, 12, day),
            channel: Channel::Online,
            received_on: Some(date(2026, 12, day)),
            note: Some(TRICKY.to_owned()),
            matched_offer: Some(offer(SourceId::Serper, 11_999, now)?),
            member_tier: None,
            saved_at: now,
        })
    }

    /// One record of every kind, and a key for every slot.
    pub struct Sample {
        pub settings: Settings,
        pub keys: Vec<KeyRecord>,
        pub product: ProductRecord,
        pub offers: OfferRecord,
        pub typed_price: TypedPriceRecord,
        pub purchase: PurchaseRecord,
        pub scan: ScanRecord,
    }

    impl Sample {
        pub fn new(now: Timestamp) -> Result<Sample, String> {
            let gtin14 = gtin(1)?;
            let keys = KeySource::ALL
                .into_iter()
                .map(|source| {
                    KeyRecord::Source(SourceKey {
                        source,
                        key: Secret::new(format!("{SENTINEL}-{}", source.slot())),
                    })
                })
                .chain([KeyRecord::Relay(RelayAccess {
                    origin: "https://relay.example".to_owned(),
                    token: Secret::new(format!("{SENTINEL}-relay")),
                })])
                .collect();
            Ok(Sample {
                settings: Settings {
                    home_store: Some(retailer("best-buy")?),
                    ..Settings::default()
                },
                keys,
                product: product(&gtin14, ago(now, 1), false),
                offers: OfferRecord::new(
                    gtin14.clone(),
                    SourceId::Serper,
                    vec![offer(SourceId::Serper, 11_999, ago(now, 1))?],
                    ago(now, 1),
                ),
                typed_price: TypedPriceRecord {
                    id: "t1".to_owned(),
                    gtin14: gtin14.clone(),
                    offer: offer(SourceId::Typed, 10_999, ago(now, 2))?,
                    proof: ProofForm::Screenshot,
                    saved_at: now,
                },
                purchase: purchase("p1", &gtin14, 1, now)?,
                scan: ScanRecord {
                    gtin14,
                    scanned_at: now,
                    method: ScanMethod::Camera,
                },
            })
        }

        /// Writes every record.
        pub async fn save(&self, store: &dyn Store) -> Check {
            store.put(&self.settings).await.map_err(text)?;
            store.put_all(&self.keys).await.map_err(text)?;
            store.put(&self.product).await.map_err(text)?;
            store.put(&self.offers).await.map_err(text)?;
            store.put(&self.typed_price).await.map_err(text)?;
            store.put(&self.purchase).await.map_err(text)?;
            store.put(&self.scan).await.map_err(text)
        }
    }

    /// Every record's JSON text, by kind and key.
    pub async fn snapshot(store: &dyn Store) -> Result<BTreeMap<(Kind, String), String>, String> {
        let mut all = BTreeMap::new();
        for kind in Kind::ALL {
            for Entry { kind, key, json } in store.list_json(kind, "").await.map_err(text)? {
                all.insert((kind, key), json);
            }
        }
        Ok(all)
    }

    async fn clear_all(store: &dyn Store) -> Check {
        for kind in Kind::ALL {
            store.clear_kind(kind).await.map_err(text)?;
        }
        Ok(())
    }

    /// Runs every check on the store `open` opens; each call opens the same
    /// data again (another connection). Clears the store before and after.
    /// Returns how many checks passed.
    ///
    /// # Errors
    /// The first check that failed, and why.
    pub async fn run(open: &dyn Fn() -> Rc<dyn Store>) -> Result<usize, String> {
        let store = open();
        let store = &*store;
        let now = Timestamp::now();
        let checks: [(&str, Check); 13] = [
            ("starts empty", starts_empty(store).await),
            ("round trip", round_trip(store, open, now).await),
            ("listing", listing(store, now).await),
            ("replace and delete", replace_and_delete(store, now).await),
            ("one transaction for many", batch(store, now).await),
            ("keys", keys(store, now).await),
            ("freshness", freshness(store, now).await),
            ("scans", scans(store, now).await),
            ("purchases", purchases(store, now).await),
            ("prune", prune(store, now).await),
            ("export and import", export_import(store, now).await),
            ("bad imports", bad_imports(store, now).await),
            ("estimate", estimate(store, now).await),
        ];
        clear_all(store).await?;
        for (name, result) in &checks {
            if let Err(err) = result {
                return Err(format!("{name}: {err}"));
            }
        }
        Ok(checks.len())
    }

    async fn starts_empty(store: &dyn Store) -> Check {
        clear_all(store).await?;
        same(&snapshot(store).await?.len(), &0, "records after clearing")?;
        same(
            &store.settings().await.map_err(text)?,
            &Settings::default(),
            "settings",
        )?;
        same(
            &store
                .get_json(Kind::Settings, "settings")
                .await
                .map_err(text)?,
            &None,
            "raw settings",
        )?;
        for source in KeySource::ALL {
            same(
                &store.source_key(source).await.map_err(text)?,
                &None,
                "a source key",
            )?;
        }
        same(&store.relay().await.map_err(text)?, &None, "the relay")?;
        same(
            &store.purchases().await.map_err(text)?,
            &Vec::new(),
            "purchases",
        )?;
        same(
            &store.recent_scans().await.map_err(text)?,
            &Vec::new(),
            "scans",
        )?;
        same(
            &store.prune(Timestamp::now()).await.map_err(text)?,
            &Pruned::default(),
            "prune",
        )
    }

    async fn round_trip(
        store: &dyn Store,
        open: &dyn Fn() -> Rc<dyn Store>,
        now: Timestamp,
    ) -> Check {
        clear_all(store).await?;
        let sample = Sample::new(now)?;
        sample.save(store).await?;
        let other = open();
        for (name, reader) in [("this connection", store), ("another connection", &*other)] {
            same(
                &reader.settings().await.map_err(text)?,
                &sample.settings,
                name,
            )?;
            for record in &sample.keys {
                let got = reader.get::<KeyRecord>(&record.key()).await.map_err(text)?;
                same(&got.as_ref(), &Some(record), name)?;
            }
            let got = reader
                .get::<ProductRecord>(&sample.product.key())
                .await
                .map_err(text)?;
            same(&got.as_ref(), &Some(&sample.product), name)?;
            let got = reader
                .get::<OfferRecord>(&sample.offers.key())
                .await
                .map_err(text)?;
            same(&got.as_ref(), &Some(&sample.offers), name)?;
            let got = reader
                .get::<TypedPriceRecord>(&sample.typed_price.key())
                .await
                .map_err(text)?;
            same(&got.as_ref(), &Some(&sample.typed_price), name)?;
            let got = reader
                .get::<PurchaseRecord>(&sample.purchase.key())
                .await
                .map_err(text)?;
            same(&got.as_ref(), &Some(&sample.purchase), name)?;
            let got = reader
                .get::<ScanRecord>(&sample.scan.key())
                .await
                .map_err(text)?;
            same(&got.as_ref(), &Some(&sample.scan), name)?;
        }
        // Saved as JSON text.
        let raw = store
            .get_json(Kind::Purchases, "p1")
            .await
            .map_err(text)?
            .ok_or("no raw purchase")?;
        let value: serde_json::Value = serde_json::from_str(&raw).map_err(text)?;
        same(&value["note"].as_str(), &Some(TRICKY), "the raw note")?;
        // Damaged text reads as damaged, and a list skips it.
        let damaged = Entry {
            kind: Kind::Purchases,
            key: "p2".to_owned(),
            json: "{\"id\":\"p2\"".to_owned(),
        };
        store.put_json(vec![damaged]).await.map_err(text)?;
        ensure(
            matches!(
                store.get::<PurchaseRecord>("p2").await,
                Err(StoreError::Corrupt { .. })
            ),
            "a damaged record reads as damaged",
        )?;
        same(
            &store.purchases().await.map_err(text)?.len(),
            &1,
            "purchases beside a damaged one",
        )?;
        // A record filed under another key.
        let misfiled = Entry {
            kind: Kind::Purchases,
            key: "p3".to_owned(),
            json: raw,
        };
        store.put_json(vec![misfiled]).await.map_err(text)?;
        ensure(
            matches!(
                store.get::<PurchaseRecord>("p3").await,
                Err(StoreError::Corrupt { .. })
            ),
            "a misfiled record reads as damaged",
        )?;
        store
            .delete_json(Kind::Purchases, vec!["p2".to_owned(), "p3".to_owned()])
            .await
            .map_err(text)
    }

    async fn listing(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let (first, second) = (gtin(1)?, gtin(2)?);
        let mut records = Vec::new();
        for gtin14 in [&second, &first] {
            for source in [SourceId::SearchApi, SourceId::Keepa, SourceId::BestBuy] {
                records.push(OfferRecord::new(
                    gtin14.clone(),
                    source,
                    vec![offer(source, 1_000, now)?],
                    now,
                ));
            }
        }
        store.put_all(&records).await.map_err(text)?;
        let keys = |entries: Vec<Entry>| {
            entries
                .into_iter()
                .map(|entry| entry.key)
                .collect::<Vec<_>>()
        };
        let prefix = format!("{}/", first.as_str());
        let found = keys(store.list_json(Kind::Offers, &prefix).await.map_err(text)?);
        let want: Vec<String> = ["best_buy", "keepa", "search_api"]
            .iter()
            .map(|slug| format!("{prefix}{slug}"))
            .collect();
        same(&found, &want, "one product's price lists, in key order")?;
        same(
            &store.list_json(Kind::Offers, "").await.map_err(text)?.len(),
            &6,
            "every price list",
        )?;
        same(
            &store
                .list_json(Kind::Offers, "9")
                .await
                .map_err(text)?
                .len(),
            &0,
            "a prefix nothing has",
        )?;
        let cached = store.offers(&first, now).await.map_err(text)?;
        same(&cached.len(), &3, "offers")?;
        ensure(
            cached.iter().all(super::Cached::is_fresh),
            "new offers are fresh",
        )?;
        let one = store
            .offers_from(&second, SourceId::Keepa, now)
            .await
            .map_err(text)?
            .ok_or("no Keepa offers")?;
        same(&one.record.gtin14, &second, "Keepa's offers")
    }

    async fn replace_and_delete(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let gtin14 = gtin(3)?;
        let mut bought = purchase("p1", &gtin14, 2, now)?;
        store.put(&bought).await.map_err(text)?;
        bought.price_paid = Cents(9_999);
        store.put(&bought).await.map_err(text)?;
        same(
            &store.purchases().await.map_err(text)?,
            &vec![bought.clone()],
            "after replacing",
        )?;
        store.delete::<PurchaseRecord>("p1").await.map_err(text)?;
        same(
            &store.purchases().await.map_err(text)?,
            &Vec::new(),
            "after deleting",
        )?;
        store.delete::<PurchaseRecord>("p1").await.map_err(text)?;
        store
            .delete_json(Kind::Scans, Vec::new())
            .await
            .map_err(text)?;
        // A record that breaks its rules is refused, and nothing changes.
        bought.price_paid = Cents(-1);
        ensure(
            matches!(store.put(&bought).await, Err(StoreError::Invalid { .. })),
            "a negative price is refused",
        )?;
        let good = purchase("p2", &gtin14, 2, now)?;
        ensure(
            store.put_all(&[good, bought]).await.is_err(),
            "a batch with a bad record is refused",
        )?;
        same(&snapshot(store).await?.len(), &0, "records after refusals")
    }

    async fn batch(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let sample = Sample::new(now)?;
        let entries = vec![
            Entry {
                kind: Kind::Settings,
                key: sample.settings.key(),
                json: serde_json::to_string(&sample.settings).map_err(text)?,
            },
            Entry {
                kind: Kind::Purchases,
                key: sample.purchase.key(),
                json: serde_json::to_string(&sample.purchase).map_err(text)?,
            },
            Entry {
                kind: Kind::Scans,
                key: sample.scan.key(),
                json: serde_json::to_string(&sample.scan).map_err(text)?,
            },
        ];
        store.put_json(entries).await.map_err(text)?;
        same(
            &snapshot(store).await?.len(),
            &3,
            "records written together",
        )?;
        store.put_json(Vec::new()).await.map_err(text)
    }

    async fn keys(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let sample = Sample::new(now)?;
        sample.save(store).await?;
        for source in KeySource::ALL {
            let key = store
                .source_key(source)
                .await
                .map_err(text)?
                .ok_or("a key is missing")?;
            let want = format!("{SENTINEL}-{}", source.slot());
            same(&key.expose(), &want.as_str(), "a key")?;
        }
        let relay = store.relay().await.map_err(text)?.ok_or("no relay")?;
        same(
            &relay.origin.as_str(),
            &"https://relay.example",
            "the relay's origin",
        )?;
        let bad = KeyRecord::Source(SourceKey {
            source: KeySource::Serper,
            key: Secret::new("two words"),
        });
        ensure(
            store.put(&bad).await.is_err(),
            "a key with a space is refused",
        )?;
        let bad = KeyRecord::Relay(RelayAccess {
            origin: "https://relay.example/path".to_owned(),
            token: Secret::new("token-token-token"),
        });
        ensure(
            store.put(&bad).await.is_err(),
            "a relay address with a path is refused",
        )?;

        store.clear_keys().await.map_err(text)?;
        same(
            &store.list_json(Kind::Keys, "").await.map_err(text)?.len(),
            &0,
            "keys after forgetting",
        )?;
        for source in KeySource::ALL {
            same(
                &store.source_key(source).await.map_err(text)?,
                &None,
                "a forgotten key",
            )?;
        }
        same(
            &store.relay().await.map_err(text)?,
            &None,
            "the forgotten relay",
        )?;
        let left = snapshot(store).await?;
        ensure(
            !left.values().any(|json| json.contains(SENTINEL)),
            "no key text is left anywhere",
        )?;
        same(&left.len(), &6, "the other records stay")
    }

    async fn freshness(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let gtin14 = gtin(4)?;
        let list = |source, hours| -> Result<OfferRecord, String> {
            Ok(OfferRecord::new(
                gtin14.clone(),
                source,
                vec![offer(source, 1_000, ago(now, hours))?],
                ago(now, hours),
            ))
        };
        // Each source's last line is the one kept.
        let cases = [
            (SourceId::Serper, 1, Some(true)),
            (SourceId::Serper, 7, Some(false)),
            (SourceId::BestBuy, 5, Some(true)),
            (SourceId::BestBuy, 7, Some(false)),
            (SourceId::BestBuy, 73, None),
            (SourceId::Keepa, 2, Some(false)),
            (SourceId::OpenPrices, 24 * 31, None),
            (SourceId::OpenFoodFacts, 24 * 29, Some(true)),
        ];
        for (source, hours, want) in cases {
            store.put(&list(source, hours)?).await.map_err(text)?;
            let got = store
                .offers_from(&gtin14, source, now)
                .await
                .map_err(text)?
                .map(|cached| cached.is_fresh());
            same(&got, &want, &format!("{source:?} offers {hours} hours old"))?;
        }
        same(
            &store.offers(&gtin14, now).await.map_err(text)?.len(),
            &3,
            "price lists still shown",
        )?;

        let fresh = product(&gtin14, ago(now, 24), true);
        store.put(&fresh).await.map_err(text)?;
        let got = store
            .product(&gtin14, now)
            .await
            .map_err(text)?
            .ok_or("no product")?;
        same(&got.record, &fresh, "a day-old product")?;
        ensure(got.is_fresh(), "a day-old product is fresh")?;

        store
            .put(&product(&gtin14, ago(now, 96), true))
            .await
            .map_err(text)?;
        let got = store
            .product(&gtin14, now)
            .await
            .map_err(text)?
            .ok_or("no product")?;
        ensure(
            !got.is_fresh(),
            "Best Buy's fields make a 4-day-old product stale",
        )?;
        same(
            &got.record.product.model,
            &None,
            "Best Buy's model after 72 hours",
        )?;
        same(
            &got.record.product.brand.as_deref(),
            &Some("Acme"),
            "the other fields",
        )?;

        store
            .put(&product(&gtin14, ago(now, 96), false))
            .await
            .map_err(text)?;
        let got = store
            .product(&gtin14, now)
            .await
            .map_err(text)?
            .ok_or("no product")?;
        ensure(
            got.is_fresh(),
            "a 4-day-old product without Best Buy's fields is fresh",
        )?;

        store
            .put(&product(&gtin14, ago(now, 24 * 30 + 1), false))
            .await
            .map_err(text)?;
        same(
            &store.product(&gtin14, now).await.map_err(text)?,
            &None,
            "a product past 30 days",
        )?;

        let mut kept_too_long = list(SourceId::BestBuy, 1)?;
        kept_too_long.expires_at = shift(kept_too_long.fetched_at, 73 * 3600);
        ensure(
            store.put(&kept_too_long).await.is_err(),
            "Best Buy offers can't be set to expire after 72 hours",
        )
    }

    async fn scans(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let total = u32::try_from(SCAN_LIMIT).map_err(text)? + 5;
        for n in 0..total {
            let scan = ScanRecord {
                gtin14: gtin(n)?,
                scanned_at: shift(now, -i64::from(total - n)),
                method: if n % 2 == 1 {
                    ScanMethod::Typed
                } else {
                    ScanMethod::Camera
                },
            };
            store.record_scan(&scan).await.map_err(text)?;
        }
        let scans = store.recent_scans().await.map_err(text)?;
        same(&scans.len(), &SCAN_LIMIT, "scans kept")?;
        same(
            &store.list_json(Kind::Scans, "").await.map_err(text)?.len(),
            &SCAN_LIMIT,
            "scans saved",
        )?;
        same(
            &scans.first().map(|scan| &scan.gtin14),
            &Some(&gtin(total - 1)?),
            "the newest scan",
        )?;
        same(
            &scans.last().map(|scan| &scan.gtin14),
            &Some(&gtin(5)?),
            "the oldest scan kept",
        )?;
        // Scanning an older GTIN again moves it to the top.
        let again = ScanRecord {
            gtin14: gtin(10)?,
            scanned_at: now,
            method: ScanMethod::Camera,
        };
        store.record_scan(&again).await.map_err(text)?;
        let scans = store.recent_scans().await.map_err(text)?;
        same(&scans.len(), &SCAN_LIMIT, "scans after a rescan")?;
        same(&scans.first(), &Some(&again), "the rescanned GTIN")
    }

    async fn purchases(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let gtin14 = gtin(5)?;
        let older = purchase("a", &gtin14, 3, now)?;
        let mut newer = purchase("b", &gtin14, 9, now)?;
        newer.received_on = None;
        let mut same_day = purchase("c", &gtin14, 9, shift(now, 1))?;
        same_day.matched_offer = None;
        for record in [&older, &newer, &same_day] {
            store.save_purchase(record).await.map_err(text)?;
        }
        let ids: Vec<String> = store
            .purchases()
            .await
            .map_err(text)?
            .into_iter()
            .map(|purchase| purchase.id)
            .collect();
        same(
            &ids,
            &vec!["c".to_owned(), "b".to_owned(), "a".to_owned()],
            "newest first",
        )?;
        let mut early = purchase("d", &gtin14, 9, now)?;
        early.received_on = Some(date(2026, 12, 8));
        ensure(
            store.put(&early).await.is_err(),
            "arriving before it was bought is refused",
        )?;
        early.received_on = None;
        early.id = "no spaces".to_owned();
        ensure(
            store.put(&early).await.is_err(),
            "an id with a space is refused",
        )?;
        early.id = "d".to_owned();
        early.matched_offer = Some(Offer {
            url: Some("javascript:alert(1)".to_owned()),
            ..offer(SourceId::Serper, 100, now)?
        });
        ensure(
            store.put(&early).await.is_err(),
            "a link that isn't a web address is refused",
        )
    }

    async fn prune(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let (a, b, c) = (gtin(6)?, gtin(7)?, gtin(8)?);
        let products = [
            product(&a, ago(now, 24 * 30 + 1), false),
            product(&b, ago(now, 80), true),
            product(&c, ago(now, 1), true),
        ];
        store.put_all(&products).await.map_err(text)?;
        let offers = [
            OfferRecord::new(a.clone(), SourceId::BestBuy, Vec::new(), ago(now, 73)),
            OfferRecord::new(a.clone(), SourceId::Serper, Vec::new(), ago(now, 73)),
            OfferRecord::new(b.clone(), SourceId::Keepa, Vec::new(), ago(now, 24 * 31)),
        ];
        store.put_all(&offers).await.map_err(text)?;
        // Scans written directly, past the limit.
        let total = u32::try_from(SCAN_LIMIT).map_err(text)? + 3;
        let mut scans = Vec::new();
        for n in 0..total {
            scans.push(ScanRecord {
                gtin14: gtin(n)?,
                scanned_at: shift(now, -i64::from(total - n)),
                method: ScanMethod::Camera,
            });
        }
        store.put_all(&scans).await.map_err(text)?;

        let pruned = store.prune(now).await.map_err(text)?;
        let want = Pruned {
            products: 1,
            best_buy_fields: 1,
            offers: 2,
            scans: 3,
        };
        same(&pruned, &want, "what prune dropped")?;
        let left: Vec<ProductRecord> = store.list("").await.map_err(text)?;
        same(&left.len(), &2, "products left")?;
        ensure(
            left.iter()
                .any(|p| p.key() == b.as_str() && !p.has_best_buy_fields()),
            "the 80-hour-old product lost Best Buy's fields",
        )?;
        ensure(
            left.iter()
                .any(|p| p.key() == c.as_str() && p.has_best_buy_fields()),
            "the hour-old product kept them",
        )?;
        same(
            &store.list_json(Kind::Offers, "").await.map_err(text)?.len(),
            &1,
            "price lists left",
        )?;
        same(
            &store.prune(now).await.map_err(text)?,
            &Pruned::default(),
            "a second prune",
        )
    }

    async fn export_import(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let sample = Sample::new(now)?;
        sample.save(store).await?;
        let before = snapshot(store).await?;

        let backup = export::export(store, false, now).await.map_err(text)?;
        ensure(!backup.contains(SENTINEL), "an export leaves keys out")?;
        let value: serde_json::Value = serde_json::from_str(&backup).map_err(text)?;
        ensure(value.get("keys").is_none(), "an export has no keys field")?;
        same(
            &value["format"].as_str(),
            &Some(export::FORMAT),
            "the format",
        )?;

        clear_all(store).await?;
        let report = export::import(store, &backup, false, now)
            .await
            .map_err(text)?;
        for kind in Kind::ALL {
            let want = usize::from(kind != Kind::Keys);
            same(
                &report.get(kind).added,
                &want,
                &format!("{} added", kind.store_name()),
            )?;
            same(
                &report.get(kind).replaced,
                &0,
                &format!("{} replaced", kind.store_name()),
            )?;
        }
        let mut without_keys = before.clone();
        without_keys.retain(|(kind, _), _| *kind != Kind::Keys);
        same(
            &snapshot(store).await?,
            &without_keys,
            "the store after importing",
        )?;

        let report = export::import(store, &backup, false, now)
            .await
            .map_err(text)?;
        same(&report.purchases.replaced, &1, "a second import replaces")?;
        same(&report.purchases.added, &0, "a second import adds nothing")?;

        // Keys travel only when asked, both ways.
        store.put_all(&sample.keys).await.map_err(text)?;
        let with_keys = export::export(store, true, now).await.map_err(text)?;
        ensure(with_keys.contains(SENTINEL), "an export with keys has them")?;
        clear_all(store).await?;
        let report = export::import(store, &with_keys, false, now)
            .await
            .map_err(text)?;
        same(&report.keys_skipped, &4, "keys skipped unless asked")?;
        same(
            &store.list_json(Kind::Keys, "").await.map_err(text)?.len(),
            &0,
            "keys left out",
        )?;
        let report = export::import(store, &with_keys, true, now)
            .await
            .map_err(text)?;
        same(&report.keys.added, &4, "keys imported when asked")?;
        same(
            &snapshot(store).await?,
            &before,
            "the store after importing keys",
        )
    }

    /// `text` with the value at `pointer` replaced.
    fn edited(text: &str, pointer: &str, value: serde_json::Value) -> Result<String, String> {
        let mut doc: serde_json::Value = serde_json::from_str(text).map_err(self::text)?;
        *doc.pointer_mut(pointer)
            .ok_or_else(|| format!("no {pointer}"))? = value;
        Ok(doc.to_string())
    }

    async fn bad_imports(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let sample = Sample::new(now)?;
        sample.save(store).await?;
        let before = snapshot(store).await?;
        let good = export::export(store, true, now).await.map_err(text)?;
        let newer = edited(&good, "/version", serde_json::json!(export::VERSION + 1))?;
        let negative = edited(&good, "/purchases/0/price_paid", serde_json::json!(-5))?;
        let bad_gtin = edited(
            &good,
            "/scans/0/gtin14",
            serde_json::json!("00012345678906"),
        )?;
        let not_a_list = edited(&good, "/offers", serde_json::json!({}))?;
        let cases = [
            ("not JSON", "not a backup"),
            ("another JSON file", "{\"name\":\"x\"}"),
            ("a newer version", newer.as_str()),
            ("a negative price", negative.as_str()),
            ("a bad GTIN", bad_gtin.as_str()),
            ("offers that aren't a list", not_a_list.as_str()),
        ];
        for (name, file) in cases {
            ensure(
                export::import(store, file, true, now).await.is_err(),
                &format!("{name} is refused"),
            )?;
            same(
                &snapshot(store).await?,
                &before,
                &format!("the store after {name}"),
            )?;
        }
        ensure(
            matches!(
                export::import(store, &newer, true, now).await,
                Err(ImportError::Newer(_))
            ),
            "a newer backup says so",
        )
    }

    async fn estimate(store: &dyn Store, now: Timestamp) -> Check {
        clear_all(store).await?;
        let sample = Sample::new(now)?;
        sample.save(store).await?;
        let estimate = store.estimate().await.map_err(text)?;
        same(&estimate.records(), &10, "records counted")?;
        let keys = estimate.of(Kind::Keys).ok_or("no line for keys")?;
        same(&keys.records, &4, "keys counted")?;
        let want: usize = store
            .list_json(Kind::Purchases, "")
            .await
            .map_err(text)?
            .iter()
            .map(|entry| entry.key.len() + entry.json.len())
            .sum();
        same(
            &estimate.of(Kind::Purchases).map(|size| size.bytes),
            &Some(super::to_u64(want)),
            "purchase bytes",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::conformance::{self, Sample, gtin};
    use super::*;
    use futures::executor::block_on;

    const IPHONE_SAFARI: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1";
    const IPAD_SAFARI: &str = "Mozilla/5.0 (iPad; CPU OS 17_4 like Mac OS X) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.4 Mobile/15E148 Safari/604.1";
    const IPHONE_CHROME: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1";
    const IPHONE_EDGE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 EdgiOS/131.0.2903.86 \
        Mobile/15E148 Safari/605.1.15";
    const MAC_SAFARI: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
        AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15";
    const ANDROID_CHROME: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) \
        AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";

    fn now() -> Timestamp {
        "2026-12-20T15:00:00Z".parse().unwrap()
    }

    fn hours(n: i64) -> SignedDuration {
        SignedDuration::from_hours(n)
    }

    #[test]
    fn ttls_follow_the_plan() {
        let ttl_hours = |source| ttl(source).as_hours();
        assert_eq!(ttl_hours(SourceId::OpenFoodFacts), 720);
        assert_eq!(ttl_hours(SourceId::OpenProductsFacts), 720);
        assert_eq!(ttl_hours(SourceId::OpenBeautyFacts), 720);
        assert_eq!(ttl_hours(SourceId::OpenPrices), 6);
        assert_eq!(ttl_hours(SourceId::UpcItemDb), 24);
        assert_eq!(ttl_hours(SourceId::SearchApi), 6);
        assert_eq!(ttl_hours(SourceId::Serper), 6);
        assert_eq!(ttl_hours(SourceId::Keepa), 1);
        assert_eq!(ttl_hours(SourceId::BestBuy), 6);
        assert_eq!(max_age(SourceId::BestBuy).as_hours(), 72);
        assert_eq!(max_age(SourceId::Serper).as_hours(), 720);
        assert_eq!(PRODUCT_MAX_AGE.as_hours(), 720);
        assert_eq!(SCAN_LIMIT, 200);
    }

    #[test]
    fn price_lists_turn_stale_after_their_ttl_and_go_after_their_max_age() {
        let gtin14 = gtin(1).unwrap();
        let record = OfferRecord::new(gtin14.clone(), SourceId::Serper, Vec::new(), now());
        assert_eq!(record.expires_at, now() + hours(6));
        let at = |n| {
            record
                .as_of(now() + hours(n))
                .map(|cached| cached.freshness)
        };
        assert_eq!(at(0), Some(Freshness::Fresh));
        assert_eq!(at(5), Some(Freshness::Fresh));
        assert_eq!(at(6), Some(Freshness::Stale));
        assert_eq!(at(720), Some(Freshness::Stale));
        assert_eq!(at(721), None);

        let best_buy = OfferRecord::new(gtin14, SourceId::BestBuy, Vec::new(), now());
        let at = |n| {
            best_buy
                .as_of(now() + hours(n))
                .map(|cached| cached.freshness)
        };
        assert_eq!(at(5), Some(Freshness::Fresh));
        assert_eq!(at(6), Some(Freshness::Stale));
        assert_eq!(at(72), Some(Freshness::Stale));
        assert_eq!(at(73), None);
    }

    #[test]
    fn best_buy_price_lists_never_outlive_72_hours() {
        let mut record = OfferRecord::new(gtin(1).unwrap(), SourceId::BestBuy, Vec::new(), now());
        record.expires_at = now() + hours(72);
        assert_eq!(record.validate(), Ok(()));
        // Even marked fresh for 72 hours, it is gone after them.
        assert!(record.as_of(now() + hours(73)).is_none());
        record.expires_at = now() + hours(73);
        assert!(record.validate().is_err());
        record.expires_at = now() - hours(1);
        assert!(record.validate().is_err());
    }

    #[test]
    fn products_keep_30_days_and_lose_best_buy_fields_after_72_hours() {
        let record = conformance::product(&gtin(1).unwrap(), now(), true);
        let at = |n| record.as_of(now() + hours(n));
        assert_eq!(at(72).unwrap().record, record);
        let stripped = at(73).unwrap();
        assert_eq!(stripped.freshness, Freshness::Stale);
        assert_eq!(stripped.record.product.model, None);
        assert_eq!(stripped.record.product.brand.as_deref(), Some("Acme"));
        assert!(!stripped.record.has_best_buy_fields());
        assert_eq!(stripped.record.product.field_sources.len(), 2);
        assert!(at(720).is_some());
        assert!(at(721).is_none());
    }

    #[test]
    fn only_the_last_200_scans_are_kept() {
        let scans: Vec<ScanRecord> = (0..203)
            .map(|n| ScanRecord {
                gtin14: gtin(n).unwrap(),
                scanned_at: now() + SignedDuration::from_secs(i64::from(n)),
                method: ScanMethod::Camera,
            })
            .collect();
        let want: Vec<String> = (0..3)
            .rev()
            .map(|n| gtin(n).unwrap().as_str().to_owned())
            .collect();
        assert_eq!(scans_to_drop(&scans), want);
        assert!(scans_to_drop(&scans[..200]).is_empty());
    }

    #[test]
    fn secrets_never_show_in_debug_and_mask_to_their_last_4() {
        let secret = Secret::new("abcdefghijklmnop1234");
        assert_eq!(format!("{secret:?}"), "Secret(..)");
        assert_eq!(secret.masked(), "••••1234");
        assert_eq!(Secret::new("12345678").masked(), "••••");
        assert_eq!(Secret::new("123456789").masked(), "••••6789");
        assert_eq!(Secret::new("").masked(), "••••");
        let record = KeyRecord::Source(SourceKey {
            source: KeySource::Serper,
            key: secret.clone(),
        });
        let shown = format!("{record:?} {:?}", Some(&record));
        assert!(!shown.contains("abcdef"), "{shown}");
        assert_eq!(secret.expose(), "abcdefghijklmnop1234");
    }

    #[test]
    fn key_records_serialize_plainly() {
        let record = KeyRecord::Source(SourceKey {
            source: KeySource::UpcItemDbPaid,
            key: Secret::new("k-123456789"),
        });
        assert_eq!(record.key(), "upc_item_db_paid");
        assert_eq!(
            serde_json::to_string(&record).unwrap(),
            r#"{"kind":"source","source":"upc_item_db_paid","key":"k-123456789"}"#
        );
        let relay: KeyRecord = serde_json::from_str(
            r#"{"kind":"relay","origin":"http://127.0.0.1:8787","token":"t-123456789"}"#,
        )
        .unwrap();
        assert_eq!(relay.key(), RELAY_SLOT);
        assert_eq!(relay.validate(), Ok(()));
        assert_eq!(KeySource::UpcItemDbPaid.source(), SourceId::UpcItemDb);
    }

    #[test]
    fn relay_addresses_are_bare_web_origins() {
        let relay = |origin: &str| {
            KeyRecord::Relay(RelayAccess {
                origin: origin.to_owned(),
                token: Secret::new("token-123456789"),
            })
            .validate()
        };
        assert_eq!(relay("https://relay.example"), Ok(()));
        assert_eq!(relay("https://relay.example:8443"), Ok(()));
        assert_eq!(relay("HTTPS://Relay.Example"), Ok(()));
        for bad in [
            "relay.example",
            "https://",
            "https://relay.example/",
            "https://relay.example/api",
            "https://user@relay.example",
            "ftp://relay.example",
            "javascript:alert(1)",
        ] {
            assert!(relay(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn web_urls() {
        assert!(is_web_url("https://shop.example/item?id=1"));
        assert!(is_web_url("http://shop.example"));
        assert!(is_web_url("HTTPS://SHOP.EXAMPLE/X"));
        for bad in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "https://",
            "https:///path",
            "//shop.example",
            "https://shop.example/a b",
            "https://shop.example/\n",
            "shop.example",
        ] {
            assert!(!is_web_url(bad), "{bad}");
        }
    }

    #[test]
    fn ids_are_unique_in_a_session() {
        let a = new_id(now());
        let b = new_id(now());
        let c = new_id(now() - SignedDuration::from_secs(60));
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert!(is_id(&a) && is_id(&b) && is_id(&c));
        assert!(b.parse::<i64>().unwrap() > a.parse::<i64>().unwrap());
        assert!(!is_id(""));
        assert!(!is_id("a b"));
        assert!(!is_id(&"x".repeat(65)));
    }

    #[test]
    fn record_keys() {
        let sample = Sample::new(now()).unwrap();
        let gtin14 = gtin(1).unwrap();
        assert_eq!(sample.settings.key(), "settings");
        assert_eq!(sample.product.key(), gtin14.as_str());
        assert_eq!(sample.offers.key(), format!("{}/serper", gtin14.as_str()));
        assert_eq!(sample.typed_price.key(), format!("{}/t1", gtin14.as_str()));
        assert_eq!(sample.purchase.key(), "p1");
        assert_eq!(sample.scan.key(), gtin14.as_str());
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
            SourceId::Typed,
        ] {
            let name = serde_json::to_value(source).unwrap();
            assert_eq!(name.as_str(), Some(source_slug(source)));
        }
    }

    #[test]
    fn typed_offers_belong_in_typed_prices() {
        let mut sample = Sample::new(now()).unwrap();
        sample.offers.source = SourceId::Typed;
        assert!(sample.offers.validate().is_err());
        let mut sample = Sample::new(now()).unwrap();
        sample.offers.offers[0].source = SourceId::Keepa;
        assert_eq!(
            sample.offers.validate(),
            Err("offer 1 comes from another source".to_owned())
        );
        sample.typed_price.offer.source = SourceId::Serper;
        assert!(sample.typed_price.validate().is_err());
    }

    #[test]
    fn records_missing_later_fields_load() {
        let gtin14 = gtin(1).unwrap();
        let json = format!(
            r#"{{"id":"p1","gtin14":"{}","store":"target","price_paid":500,"purchased_on":"2026-12-01","channel":"in_store","saved_at":"2026-12-01T12:00:00Z"}}"#,
            gtin14.as_str()
        );
        let purchase: PurchaseRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(purchase.note, None);
        assert_eq!(purchase.matched_offer, None);
        let json = format!(
            r#"{{"product":{{"gtin14":"{}","name":null,"brand":null,"model":null,"size":null,"color":null,"category":null,"field_sources":[]}},"fetched_at":"2026-12-01T12:00:00Z"}}"#,
            gtin14.as_str()
        );
        let product: ProductRecord = serde_json::from_str(&json).unwrap();
        assert!(product.sources_asked.is_empty());
        assert!(product.covered.is_empty());
    }

    #[test]
    fn best_buy_values_under_typed_fields_go_after_72_hours_too() {
        let mut record = conformance::product(&gtin(1).unwrap(), now(), false);
        record.product.model = Some("MY-1".to_owned());
        record
            .product
            .field_sources
            .push((ProductField::Model, SourceId::Typed));
        record.covered = vec![Covered {
            field: ProductField::Model,
            source: SourceId::BestBuy,
            value: "DR-100".to_owned(),
        }];
        assert!(record.has_best_buy_fields());
        let stripped = record.as_of(now() + hours(73)).unwrap();
        assert_eq!(stripped.freshness, Freshness::Stale);
        assert!(stripped.record.covered.is_empty());
        assert_eq!(stripped.record.product, record.product);
        // An empty list is left out of the saved JSON.
        let json = serde_json::to_string(&stripped.record).unwrap();
        assert!(!json.contains("covered"), "{json}");
    }

    #[test]
    fn errors_read_plainly_and_never_quote_keys() {
        let err = decode::<KeyRecord>("serper", r#"{"kind":"source","source":"SENTINEL-KEY-123"}"#)
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "a saved key is damaged (serper): it can't be read"
        );
        let err = decode::<Settings>("settings", r#"{"home_store":"Best Buy"}"#).unwrap_err();
        assert!(
            err.to_string()
                .starts_with("the saved settings are damaged: "),
            "{err}"
        );
        let err = StoreError::Invalid {
            kind: Kind::Purchases,
            message: "the price paid is below zero".to_owned(),
        };
        assert_eq!(
            err.to_string(),
            "the purchase can't be saved: the price paid is below zero"
        );
    }

    #[test]
    fn kinds_name_their_stores() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_store_name(kind.store_name()), Some(kind));
        }
        assert_eq!(Kind::from_store_name("nope"), None);
    }

    #[test]
    fn the_home_screen_note_is_for_safari_tabs_on_iphone_and_ipad() {
        assert!(needs_home_screen_note(IPHONE_SAFARI, DisplayMode::Browser));
        assert!(needs_home_screen_note(IPAD_SAFARI, DisplayMode::Browser));
        for mode in [
            DisplayMode::Standalone,
            DisplayMode::Fullscreen,
            DisplayMode::MinimalUi,
        ] {
            assert!(!needs_home_screen_note(IPHONE_SAFARI, mode), "{mode:?}");
        }
        for other in [IPHONE_CHROME, IPHONE_EDGE, MAC_SAFARI, ANDROID_CHROME, ""] {
            assert!(
                !needs_home_screen_note(other, DisplayMode::Browser),
                "{other}"
            );
        }
    }

    #[test]
    fn test_hooks_write_and_list_checked_records() {
        let store: Rc<dyn Store> = Rc::new(memory::MemoryStore::new());
        block_on(put_record_json(
            &*store,
            "settings",
            r#"{"home_store":"target"}"#,
        ))
        .unwrap();
        assert_eq!(
            block_on(list_records_json(&*store, "settings")).unwrap(),
            r#"[{"home_store":"target","member_tiers":{},"proof":"live_page","searchapi_calls_per_scan":2,"kroger_search":false,"serper":false,"best_buy":false}]"#
        );
        assert!(
            block_on(put_record_json(
                &*store,
                "settings",
                r#"{"home_store":"Target"}"#
            ))
            .is_err()
        );
        assert!(block_on(put_record_json(&*store, "nope", "{}")).is_err());
        assert_eq!(block_on(list_records_json(&*store, "scans")).unwrap(), "[]");
    }
}
