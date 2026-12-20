//! Backup (T31): JSON export and import, without keys unless the user asks
//! (docs/PLAN.md 1.4).
//!
//! A backup is one JSON document: a format name and version, then the
//! records of every kind. Keys go in only when the user asks, and come back
//! only when the user asks again. Best Buy's price lists and product fields
//! stay out, as Best Buy's data may be kept 72 hours at most; so do cache
//! records past their keep limit.
//!
//! Import reads the whole file and checks every record before writing any,
//! then writes them all in one transaction, adding or replacing records by
//! key. It never deletes a record the file doesn't have.

use std::collections::BTreeSet;

use jiff::Timestamp;
use pms_core::SourceId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    KeyRecord, Kind, OfferRecord, ProductRecord, PurchaseRecord, Record, SCAN_LIMIT, SETTINGS_KEY,
    ScanRecord, Store, StoreError, TypedPriceRecord, entry, newest_scans_first,
};
use crate::state::Settings;

/// The `format` of every backup.
pub const FORMAT: &str = "price-match-scanner-backup";

/// The backup format's version. Import refuses newer ones.
pub const VERSION: u32 = 1;

/// A backup file's content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    pub format: String,
    pub version: u32,
    pub exported_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
    /// Present only when the user asked for keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<KeyRecord>>,
    #[serde(default)]
    pub products: Vec<ProductRecord>,
    #[serde(default)]
    pub offers: Vec<OfferRecord>,
    #[serde(default)]
    pub typed_prices: Vec<TypedPriceRecord>,
    #[serde(default)]
    pub purchases: Vec<PurchaseRecord>,
    #[serde(default)]
    pub scans: Vec<ScanRecord>,
}

/// How many records of one kind an import added, and how many it replaced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub added: usize,
    pub replaced: usize,
}

/// What an import did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    pub settings: Counts,
    pub keys: Counts,
    pub products: Counts,
    pub offers: Counts,
    pub typed_prices: Counts,
    pub purchases: Counts,
    pub scans: Counts,
    /// Keys in the file, left out because the user didn't ask for them.
    pub keys_skipped: usize,
    /// Records left out as past their keep limit: old cache records, and
    /// scans beyond the last [`SCAN_LIMIT`].
    pub dropped: usize,
}

impl ImportReport {
    pub fn get(&self, kind: Kind) -> Counts {
        match kind {
            Kind::Settings => self.settings,
            Kind::Keys => self.keys,
            Kind::Products => self.products,
            Kind::Offers => self.offers,
            Kind::TypedPrices => self.typed_prices,
            Kind::Purchases => self.purchases,
            Kind::Scans => self.scans,
        }
    }

    fn counts_mut(&mut self, kind: Kind) -> &mut Counts {
        match kind {
            Kind::Settings => &mut self.settings,
            Kind::Keys => &mut self.keys,
            Kind::Products => &mut self.products,
            Kind::Offers => &mut self.offers,
            Kind::TypedPrices => &mut self.typed_prices,
            Kind::Purchases => &mut self.purchases,
            Kind::Scans => &mut self.scans,
        }
    }

    /// Records added and replaced, of every kind.
    pub fn total(&self) -> Counts {
        Kind::ALL
            .into_iter()
            .map(|kind| self.get(kind))
            .fold(Counts::default(), |sum, counts| Counts {
                added: sum.added + counts.added,
                replaced: sum.replaced + counts.replaced,
            })
    }
}

/// Why an import changed nothing.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("this file isn't a Price Match Scanner backup")]
    NotABackup,
    #[error(
        "this backup is from a newer version of the app (backup format {0}): update the app, then try again"
    )]
    Newer(u64),
    #[error("the backup file is damaged: {0}")]
    Damaged(String),
    #[error("the backup could not be saved: {0}")]
    Store(#[from] StoreError),
}

/// The app's data as a backup file's text, at `now`; keys only if
/// `include_keys`.
///
/// # Errors
/// [`StoreError`] when the store can't be read.
pub async fn export(
    store: &dyn Store,
    include_keys: bool,
    now: Timestamp,
) -> Result<String, StoreError> {
    let keys = if include_keys {
        Some(store.list::<KeyRecord>("").await?)
    } else {
        None
    };
    let products = store
        .list::<ProductRecord>("")
        .await?
        .iter()
        .filter_map(|record| record.as_of(now))
        .map(|cached| cached.record.without_best_buy())
        .collect();
    let offers = store
        .list::<OfferRecord>("")
        .await?
        .into_iter()
        .filter(|record| record.source != SourceId::BestBuy && record.as_of(now).is_some())
        .collect();
    let backup = Backup {
        format: FORMAT.to_owned(),
        version: VERSION,
        exported_at: now,
        settings: store.get::<Settings>(SETTINGS_KEY).await?,
        keys,
        products,
        offers,
        typed_prices: store.list("").await?,
        purchases: store.list("").await?,
        scans: store.list("").await?,
    };
    serde_json::to_string_pretty(&backup).map_err(|err| StoreError::Failed(err.to_string()))
}

/// Reads the backup `text` into the store at `now`, keys only if
/// `include_keys`. Every record is checked before any is written; then all
/// are written in one transaction.
///
/// # Errors
/// [`ImportError`]; the store is then unchanged.
pub async fn import(
    store: &dyn Store,
    text: &str,
    include_keys: bool,
    now: Timestamp,
) -> Result<ImportReport, ImportError> {
    let doc = &header(text)?;
    let mut report = ImportReport::default();

    let settings: Option<Settings> = match doc.get("settings") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            Settings::deserialize(value)
                .map_err(|err| ImportError::Damaged(format!("the settings: {err}")))?,
        ),
    };
    let keys = records::<KeyRecord>(doc)?;
    let products = records::<ProductRecord>(doc)?;
    let offers = records::<OfferRecord>(doc)?;
    let typed_prices = records::<TypedPriceRecord>(doc)?;
    let purchases = records::<PurchaseRecord>(doc)?;
    let mut scans = records::<ScanRecord>(doc)?;

    let mut entries = Vec::new();
    if let Some(settings) = &settings {
        entries.push(entry(settings)?);
    }
    if include_keys {
        for key in &keys {
            entries.push(entry(key)?);
        }
    } else {
        report.keys_skipped = keys.len();
    }
    for product in &products {
        match product.as_of(now) {
            Some(cached) => entries.push(entry(&cached.record)?),
            None => report.dropped += 1,
        }
    }
    for offer in &offers {
        match offer.as_of(now) {
            Some(_) => entries.push(entry(offer)?),
            None => report.dropped += 1,
        }
    }
    for price in &typed_prices {
        entries.push(entry(price)?);
    }
    for purchase in &purchases {
        entries.push(entry(purchase)?);
    }
    newest_scans_first(&mut scans);
    report.dropped += scans.len().saturating_sub(SCAN_LIMIT);
    for scan in scans.iter().take(SCAN_LIMIT) {
        entries.push(entry(scan)?);
    }

    let kinds: BTreeSet<Kind> = entries.iter().map(|entry| entry.kind).collect();
    for kind in kinds {
        let existing: BTreeSet<String> = store
            .list_json(kind, "")
            .await?
            .into_iter()
            .map(|entry| entry.key)
            .collect();
        let counts = report.counts_mut(kind);
        for entry in entries.iter().filter(|entry| entry.kind == kind) {
            if existing.contains(&entry.key) {
                counts.replaced += 1;
            } else {
                counts.added += 1;
            }
        }
    }
    let wrote_scans = report.scans.added > 0;
    if !entries.is_empty() {
        store.put_json(entries).await?;
    }
    if wrote_scans {
        store.trim_scans().await?;
    }
    Ok(report)
}

/// The backup's top level, once its format and version check out.
fn header(text: &str) -> Result<Map<String, Value>, ImportError> {
    let doc: Value = serde_json::from_str(text).map_err(|_| ImportError::NotABackup)?;
    let Value::Object(doc) = doc else {
        return Err(ImportError::NotABackup);
    };
    if doc.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(ImportError::NotABackup);
    }
    let version = doc
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| ImportError::Damaged("it has no version number".to_owned()))?;
    if version > u64::from(VERSION) {
        return Err(ImportError::Newer(version));
    }
    if version == 0 {
        return Err(ImportError::Damaged("its version number is 0".to_owned()));
    }
    Ok(doc)
}

/// The records of kind `R` in `doc`, each read and checked, with no key
/// twice. A key record's error never quotes it.
fn records<R: Record>(doc: &Map<String, Value>) -> Result<Vec<R>, ImportError> {
    let kind = R::KIND;
    let items = match doc.get(kind.store_name()) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => {
            return Err(ImportError::Damaged(format!(
                "its {} part isn't a list",
                kind.store_name()
            )));
        }
    };
    let mut keys = BTreeSet::new();
    let mut records = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let n = index + 1;
        let noun = kind.noun();
        let record = R::deserialize(item).map_err(|err| {
            ImportError::Damaged(match kind {
                Kind::Keys => format!("{noun} {n} can't be read"),
                _ => format!("{noun} {n}: {err}"),
            })
        })?;
        record
            .validate()
            .map_err(|why| ImportError::Damaged(format!("{noun} {n}: {why}")))?;
        if !keys.insert(record.key()) {
            return Err(ImportError::Damaged(format!(
                "{noun} {n} repeats an earlier one"
            )));
        }
        records.push(record);
    }
    Ok(records)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use futures::executor::block_on;
    use jiff::SignedDuration;

    use super::*;
    use crate::store::conformance::{SENTINEL, Sample, gtin, product, snapshot};
    use crate::store::memory::MemoryStore;

    fn now() -> Timestamp {
        "2026-12-20T15:00:00Z".parse().unwrap()
    }

    fn saved() -> (Rc<dyn Store>, Sample) {
        let store: Rc<dyn Store> = Rc::new(MemoryStore::new());
        let sample = Sample::new(now()).unwrap();
        block_on(sample.save(&*store)).unwrap();
        (store, sample)
    }

    fn import_into(store: &dyn Store, text: &str, keys: bool) -> Result<ImportReport, ImportError> {
        block_on(import(store, text, keys, now()))
    }

    #[test]
    fn a_backup_round_trips_into_a_new_store() {
        let (store, _) = saved();
        let text = block_on(export(&*store, true, now())).unwrap();
        let backup: Backup = serde_json::from_str(&text).unwrap();
        assert_eq!(backup.format, FORMAT);
        assert_eq!(backup.version, VERSION);
        assert_eq!(backup.exported_at, now());

        let other: Rc<dyn Store> = Rc::new(MemoryStore::new());
        let report = import_into(&*other, &text, true).unwrap();
        assert_eq!(block_on(snapshot(&*other)), block_on(snapshot(&*store)));
        let one = Counts {
            added: 1,
            replaced: 0,
        };
        assert_eq!(
            report,
            ImportReport {
                settings: one,
                keys: Counts {
                    added: 4,
                    replaced: 0
                },
                products: one,
                offers: one,
                typed_prices: one,
                purchases: one,
                scans: one,
                keys_skipped: 0,
                dropped: 0,
            }
        );
        assert_eq!(report.total().added, 10);

        // Again: everything is replaced, nothing added.
        let report = import_into(&*other, &text, true).unwrap();
        assert_eq!(
            report.total(),
            Counts {
                added: 0,
                replaced: 10
            }
        );
    }

    #[test]
    fn keys_stay_out_unless_asked_for() {
        let (store, _) = saved();
        let text = block_on(export(&*store, false, now())).unwrap();
        assert!(!text.contains(SENTINEL));
        assert!(!text.contains("\"keys\""));
        let value: Value = serde_json::from_str(&text).unwrap();
        let fields: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            fields,
            [
                "exported_at",
                "format",
                "offers",
                "products",
                "purchases",
                "scans",
                "settings",
                "typed_prices",
                "version"
            ]
        );

        let with_keys = block_on(export(&*store, true, now())).unwrap();
        assert!(with_keys.contains(SENTINEL));
        let other: Rc<dyn Store> = Rc::new(MemoryStore::new());
        let report = import_into(&*other, &with_keys, false).unwrap();
        assert_eq!(report.keys_skipped, 4);
        assert_eq!(report.keys, Counts::default());
        let saved = block_on(snapshot(&*other)).unwrap();
        assert!(saved.keys().all(|(kind, _)| *kind != Kind::Keys));
        assert!(!saved.values().any(|json| json.contains(SENTINEL)));
    }

    #[test]
    fn a_bad_file_changes_nothing_and_says_why() {
        let (store, _) = saved();
        let before = block_on(snapshot(&*store)).unwrap();
        let good = block_on(export(&*store, true, now())).unwrap();
        let edit = |pointer: &str, value: Value| {
            let mut doc: Value = serde_json::from_str(&good).unwrap();
            *doc.pointer_mut(pointer).unwrap() = value;
            doc.to_string()
        };
        let mut twice: Value = serde_json::from_str(&good).unwrap();
        let first = twice["purchases"][0].clone();
        twice["purchases"].as_array_mut().unwrap().push(first);
        let cases = [
            ("", ImportError::NotABackup),
            ("[]", ImportError::NotABackup),
            (
                "{\"format\":\"something-else\",\"version\":1}",
                ImportError::NotABackup,
            ),
            (
                &edit("/version", serde_json::json!(2)),
                ImportError::Newer(2),
            ),
            (
                &edit("/version", Value::Null),
                ImportError::Damaged("it has no version number".to_owned()),
            ),
            (
                &edit("/purchases/0/price_paid", serde_json::json!(-1)),
                ImportError::Damaged("purchase 1: the price paid is below zero".to_owned()),
            ),
            (
                &twice.to_string(),
                ImportError::Damaged("purchase 2 repeats an earlier one".to_owned()),
            ),
            (
                &edit("/keys/1/key", serde_json::json!(7)),
                ImportError::Damaged("key 2 can't be read".to_owned()),
            ),
            (
                &edit("/scans", serde_json::json!("all of them")),
                ImportError::Damaged("its scans part isn't a list".to_owned()),
            ),
        ];
        for (text, want) in cases {
            assert_eq!(import_into(&*store, text, true), Err(want), "{text}");
            assert_eq!(block_on(snapshot(&*store)).unwrap(), before);
        }
        let err = import_into(
            &*store,
            &edit("/scans/0/gtin14", serde_json::json!("1")),
            true,
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .starts_with("the backup file is damaged: scan 1: "),
            "{err}"
        );
        assert_eq!(
            ImportError::Newer(2).to_string(),
            "this backup is from a newer version of the app (backup format 2): update the app, then try again"
        );
    }

    #[test]
    fn best_buy_data_and_old_cache_records_stay_out() {
        let (store, sample) = saved();
        let gtin14 = sample.product.product.gtin14.clone();
        block_on(store.put(&product(&gtin14, now(), true))).unwrap();
        let best_buy = OfferRecord::new(gtin14.clone(), SourceId::BestBuy, Vec::new(), now());
        block_on(store.put(&best_buy)).unwrap();
        let old = product(
            &gtin(9).unwrap(),
            now() - SignedDuration::from_hours(24 * 31),
            false,
        );
        block_on(store.put(&old)).unwrap();

        let backup: Backup =
            serde_json::from_str(&block_on(export(&*store, false, now())).unwrap()).unwrap();
        assert_eq!(backup.products.len(), 1);
        assert!(!backup.products[0].has_best_buy_fields());
        assert_eq!(backup.products[0].product.model, None);
        assert!(
            backup
                .offers
                .iter()
                .all(|offer| offer.source != SourceId::BestBuy)
        );
        assert_eq!(backup.offers.len(), 1);

        // A file that has them anyway: old records are dropped on import.
        let mut doc = backup.clone();
        doc.products.push(old);
        let report = import_into(&*store, &serde_json::to_string(&doc).unwrap(), false).unwrap();
        assert_eq!(report.dropped, 1);
        assert_eq!(report.products.replaced, 1);
    }

    #[test]
    fn scans_past_the_limit_are_dropped_on_import() {
        let (store, sample) = saved();
        let mut doc: Backup =
            serde_json::from_str(&block_on(export(&*store, false, now())).unwrap()).unwrap();
        doc.scans = (0..SCAN_LIMIT as u32 + 2)
            .map(|n| ScanRecord {
                gtin14: gtin(n + 10).unwrap(),
                scanned_at: now() + SignedDuration::from_secs(i64::from(n)),
                ..sample.scan.clone()
            })
            .collect();
        let report = import_into(&*store, &serde_json::to_string(&doc).unwrap(), false).unwrap();
        assert_eq!(report.dropped, 2);
        assert_eq!(report.scans.added, SCAN_LIMIT);
        let scans = block_on(store.recent_scans()).unwrap();
        assert_eq!(scans.len(), SCAN_LIMIT);
        assert_eq!(scans[0].gtin14, gtin(SCAN_LIMIT as u32 + 11).unwrap());
        // The one scan saved before is now the oldest, and dropped.
        assert!(!scans.contains(&sample.scan));
    }
}
