//! The IndexedDB `Store` (T31), through `idb`; wasm only.
//!
//! [`IdbStore`] starts opening its database at once and shares the
//! connection between calls. `upgradeneeded` runs the steps of
//! [`migrate::STEPS`] after the old version, in order. The connection
//! closes itself when another tab upgrades the database (`versionchange`),
//! and the next call opens it again.
//!
//! Every call runs in a transaction of its own and awaits nothing but that
//! transaction's requests: a read issues its requests, then awaits them; a
//! write issues its requests, then awaits the transaction's `complete` or
//! `abort`. Values are JSON text under explicit string keys. Requests and
//! transactions are awaited through promises whose `resolve` and `reject`
//! are the event handlers themselves, so no Rust closure is left for an
//! event to call after it is dropped.

use std::cell::RefCell;
use std::rc::Rc;

use ::idb::event::VersionChangeEvent;
use ::idb::{
    DatabaseEvent as _, Event as _, Factory, KeyRange, ObjectStoreParams, Query, Request as _,
    Transaction, TransactionMode,
};
use futures::FutureExt as _;
use futures::future::{LocalBoxFuture, Shared};
use js_sys::{Array, Function, Promise, Reflect};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{DomException, IdbDatabase, IdbRequest, IdbTransaction, StorageEstimate};

use super::migrate::{self, Op};
use super::{BrowserEstimate, Entry, Kind, Store, StoreError, StoreFuture, corrupt};

/// The database the test build's self-test uses, apart from the app's.
#[cfg(feature = "test-clock")]
const SELF_TEST_DB: &str = "pms-self-test";

type Opening = Shared<LocalBoxFuture<'static, Result<IdbDatabase, StoreError>>>;

/// The [`Store`] over an IndexedDB database.
pub struct IdbStore {
    name: String,
    connection: RefCell<Opening>,
}

impl IdbStore {
    /// Starts opening the database `name`, creating or upgrading it to
    /// [`migrate::SCHEMA_VERSION`].
    pub fn open(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            connection: RefCell::new(opening(name)),
        }
    }

    /// A new transaction over `kinds`' stores. A connection that failed to
    /// open, or has since closed, is opened again, once.
    async fn transaction(
        &self,
        kinds: &[Kind],
        mode: TransactionMode,
    ) -> Result<Transaction, StoreError> {
        let names: Vec<&str> = kinds.iter().map(|kind| kind.store_name()).collect();
        let current = self.connection.borrow().clone();
        let database = match current.clone().await {
            Ok(database) => database,
            Err(err) => {
                self.reopen(&current);
                return Err(err);
            }
        };
        if let Ok(transaction) = ::idb::Database::from(database).transaction(&names, mode) {
            return Ok(transaction);
        }
        self.reopen(&current);
        let again = self.connection.borrow().clone();
        let database = again.await?;
        ::idb::Database::from(database)
            .transaction(&names, mode)
            .map_err(idb_error)
    }

    /// Opens the database again, unless another call already has.
    fn reopen(&self, failed: &Opening) {
        let mut connection = self.connection.borrow_mut();
        if connection.ptr_eq(failed) {
            *connection = opening(&self.name);
        }
    }

    /// Writes with `issue` in a read-write transaction over `kinds`, then
    /// awaits its end.
    async fn write(
        &self,
        kinds: &[Kind],
        issue: impl FnOnce(&Transaction) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let transaction = self.transaction(kinds, TransactionMode::ReadWrite).await?;
        let issued = issue(&transaction);
        finish(transaction, issued).await
    }
}

impl Store for IdbStore {
    fn get_json<'a>(&'a self, kind: Kind, key: &'a str) -> StoreFuture<'a, Option<String>> {
        Box::pin(async move {
            let transaction = self.transaction(&[kind], TransactionMode::ReadOnly).await?;
            let store = transaction
                .object_store(kind.store_name())
                .map_err(idb_error)?;
            let request: IdbRequest = store.get(JsValue::from_str(key)).map_err(idb_error)?.into();
            let done = settled(&request);
            let value = outcome(&request, done).await?;
            if value.is_undefined() {
                return Ok(None);
            }
            value
                .as_string()
                .map(Some)
                .ok_or_else(|| corrupt(kind, key, "it isn't text"))
        })
    }

    fn list_json<'a>(&'a self, kind: Kind, prefix: &'a str) -> StoreFuture<'a, Vec<Entry>> {
        Box::pin(async move {
            let transaction = self.transaction(&[kind], TransactionMode::ReadOnly).await?;
            let store = transaction
                .object_store(kind.store_name())
                .map_err(idb_error)?;
            let range = prefix_range(prefix)?;
            let keys: IdbRequest = store
                .get_all_keys(range.clone(), None)
                .map_err(idb_error)?
                .into();
            let values: IdbRequest = store.get_all(range, None).map_err(idb_error)?.into();
            let (keys_done, values_done) = (settled(&keys), settled(&values));
            let (keys, values) =
                futures::join!(outcome(&keys, keys_done), outcome(&values, values_done));
            let keys: Array = keys?.dyn_into().map_err(|_| not_a_list())?;
            let values: Array = values?.dyn_into().map_err(|_| not_a_list())?;
            if keys.length() != values.length() {
                return Err(StoreError::Failed(
                    "the browser listed keys and values that don't match".to_owned(),
                ));
            }
            keys.iter()
                .zip(values.iter())
                .map(|(key, value)| {
                    let key = key
                        .as_string()
                        .ok_or_else(|| StoreError::Failed("a key isn't text".to_owned()))?;
                    let json = value
                        .as_string()
                        .ok_or_else(|| corrupt(kind, &key, "it isn't text"))?;
                    Ok(Entry { kind, key, json })
                })
                .collect()
        })
    }

    fn put_json(&self, entries: Vec<Entry>) -> StoreFuture<'_, ()> {
        Box::pin(async move {
            if entries.is_empty() {
                return Ok(());
            }
            let mut kinds: Vec<Kind> = entries.iter().map(|entry| entry.kind).collect();
            kinds.sort();
            kinds.dedup();
            self.write(&kinds, |transaction| {
                for entry in &entries {
                    transaction
                        .object_store(entry.kind.store_name())
                        .and_then(|store| {
                            store.put(
                                &JsValue::from_str(&entry.json),
                                Some(&JsValue::from_str(&entry.key)),
                            )
                        })
                        .map_err(idb_error)?;
                }
                Ok(())
            })
            .await
        })
    }

    fn delete_json(&self, kind: Kind, keys: Vec<String>) -> StoreFuture<'_, ()> {
        Box::pin(async move {
            if keys.is_empty() {
                return Ok(());
            }
            self.write(&[kind], |transaction| {
                let store = transaction
                    .object_store(kind.store_name())
                    .map_err(idb_error)?;
                for key in &keys {
                    store.delete(JsValue::from_str(key)).map_err(idb_error)?;
                }
                Ok(())
            })
            .await
        })
    }

    fn clear_kind(&self, kind: Kind) -> StoreFuture<'_, ()> {
        Box::pin(async move {
            self.write(&[kind], |transaction| {
                transaction
                    .object_store(kind.store_name())
                    .and_then(|store| store.clear())
                    .map(drop)
                    .map_err(idb_error)
            })
            .await
        })
    }

    fn request_persistence(&self) {
        let Some(window) = web_sys::window() else {
            return;
        };
        // Firefox may ask the user; the answer changes nothing here.
        if let Ok(promise) = window.navigator().storage().persist() {
            wasm_bindgen_futures::spawn_local(async move {
                let _ = JsFuture::from(promise).await;
            });
        }
    }

    fn browser_estimate(&self) -> StoreFuture<'_, Option<BrowserEstimate>> {
        Box::pin(async {
            let Some(window) = web_sys::window() else {
                return Ok(None);
            };
            let Ok(promise) = window.navigator().storage().estimate() else {
                return Ok(None);
            };
            let Ok(value) = JsFuture::from(promise).await else {
                return Ok(None);
            };
            let estimate: StorageEstimate = value.unchecked_into();
            Ok(Some(BrowserEstimate {
                usage: estimate.get_usage().map(whole_bytes),
                quota: estimate.get_quota().map(whole_bytes),
            }))
        })
    }
}

/// `bytes` as a count; `as` saturates, and NaN becomes 0.
fn whole_bytes(bytes: f64) -> u64 {
    bytes as u64
}

fn not_a_list() -> StoreError {
    StoreError::Failed("the browser's answer isn't a list".to_owned())
}

/// The keys starting with `prefix`: every key when it is empty. Keys are
/// ASCII, so all of them sort below `prefix` + U+FFFF.
fn prefix_range(prefix: &str) -> Result<Option<Query>, StoreError> {
    if prefix.is_empty() {
        return Ok(None);
    }
    let upper = format!("{prefix}\u{ffff}");
    let range = KeyRange::bound(
        &JsValue::from_str(prefix),
        &JsValue::from_str(&upper),
        Some(false),
        Some(false),
    )
    .map_err(idb_error)?;
    Ok(Some(Query::from(range)))
}

/// A future that settles when `request` succeeds or fails. Call it right
/// after issuing the request, before anything is awaited.
fn settled(request: &IdbRequest) -> JsFuture {
    JsFuture::from(Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    }))
}

/// `request`'s result once `done` (from [`settled`]) settles.
async fn outcome(request: &IdbRequest, done: JsFuture) -> Result<JsValue, StoreError> {
    match done.await {
        Ok(_) => request
            .result()
            .map_err(|_| StoreError::Failed("the browser gave no result".to_owned())),
        Err(_) => Err(dom_error(request.error().ok().flatten())),
    }
}

/// Awaits the end of `transaction`, whose requests `issued` issued: `Ok`
/// on `complete`, the reason on `abort`. If issuing failed, aborts it, so
/// nothing is written.
async fn finish(
    transaction: Transaction,
    issued: Result<(), StoreError>,
) -> Result<(), StoreError> {
    let transaction = IdbTransaction::from(transaction);
    let done = JsFuture::from(Promise::new(&mut |resolve, reject| {
        transaction.set_oncomplete(Some(&resolve));
        transaction.set_onabort(Some(&reject));
    }));
    if let Err(err) = issued {
        // Throws only if the transaction has already ended.
        let _ = transaction.abort();
        let _ = done.await;
        return Err(err);
    }
    match done.await {
        Ok(_) => Ok(()),
        Err(_) => Err(dom_error(transaction.error())),
    }
}

/// Opens `name`, starting now whether or not anything awaits it yet.
fn opening(name: &str) -> Opening {
    let opening = open_database(name.to_owned()).boxed_local().shared();
    wasm_bindgen_futures::spawn_local(opening.clone().map(drop));
    opening
}

async fn open_database(name: String) -> Result<IdbDatabase, StoreError> {
    let unavailable = |err: ::idb::Error| StoreError::Unavailable(err.to_string());
    let factory = Factory::new().map_err(unavailable)?;
    let mut request = factory
        .open(&name, Some(migrate::SCHEMA_VERSION))
        .map_err(unavailable)?;
    let failure: Rc<RefCell<Option<String>>> = Rc::default();
    let upgrade_failure = Rc::clone(&failure);
    request.on_upgrade_needed(move |event| {
        if let Err(why) = upgrade(&event) {
            *upgrade_failure.borrow_mut() = Some(why);
            if let Some(transaction) = event
                .target()
                .ok()
                .and_then(|request| request.transaction())
            {
                let _ = transaction.abort();
            }
        }
    });
    let opened = request.await;
    let upgrade_failed = failure.borrow_mut().take();
    match (opened, upgrade_failed) {
        (Ok(database), None) => {
            let database = IdbDatabase::from(database);
            close_on_version_change(&database);
            Ok(database)
        }
        (opened, Some(why)) => {
            if let Ok(database) = opened {
                IdbDatabase::from(database).close();
            }
            Err(StoreError::Failed(format!(
                "the saved data could not be upgraded: {why}"
            )))
        }
        (Err(err), None) => Err(open_error(err)),
    }
}

/// Runs the migration steps from the event's old version to its new one.
fn upgrade(event: &VersionChangeEvent) -> Result<(), String> {
    let from = event.old_version().map_err(|err| err.to_string())?;
    let to = event
        .new_version()
        .map_err(|err| err.to_string())?
        .unwrap_or(migrate::SCHEMA_VERSION);
    let steps = migrate::plan(migrate::STEPS, from, to).map_err(|err| err.to_string())?;
    let database = event.database().map_err(|err| err.to_string())?;
    for step in steps {
        for op in step.ops {
            match *op {
                Op::CreateStore(name) => database
                    .create_object_store(name, ObjectStoreParams::new())
                    .map(drop),
                Op::DeleteStore(name) => database.delete_object_store(name),
            }
            .map_err(|err| err.to_string())?;
        }
    }
    Ok(())
}

/// Makes `database` close itself when another tab opens a newer version,
/// which would otherwise wait for it. The handler is the database's own
/// `close`, bound to it.
fn close_on_version_change(database: &IdbDatabase) {
    let close = Reflect::get(database, &JsValue::from_str("close"))
        .ok()
        .and_then(|close| close.dyn_into::<Function>().ok());
    if let Some(close) = close {
        database.set_onversionchange(Some(&close.bind0(database)));
    }
}

fn open_error(err: ::idb::Error) -> StoreError {
    match err {
        ::idb::Error::DomException(exception) if exception.name() == "VersionError" => {
            StoreError::Outdated
        }
        ::idb::Error::DomException(exception) => {
            StoreError::Unavailable(format!("{}: {}", exception.name(), exception.message()))
        }
        other => StoreError::Unavailable(other.to_string()),
    }
}

fn idb_error(err: ::idb::Error) -> StoreError {
    match err {
        ::idb::Error::DomException(exception) => dom_error(Some(exception)),
        other => StoreError::Failed(other.to_string()),
    }
}

fn dom_error(exception: Option<DomException>) -> StoreError {
    let Some(exception) = exception else {
        return StoreError::Failed("the browser gave no reason".to_owned());
    };
    match exception.name().as_str() {
        "QuotaExceededError" => StoreError::Full,
        "VersionError" => StoreError::Outdated,
        name => StoreError::Failed(format!("{name}: {}", exception.message())),
    }
}

/// Test builds only: `globalThis.__pmsTestOnlyStore`, for the end-to-end
/// tests to write, read, export, import and clear the app's store, and to
/// run the shared store tests on IndexedDB. It is not an API: nothing in
/// the app calls it. Every hook returns a promise; failures reject it with
/// an `Error`.
///
/// - `put(kind, json)` saves one record, checked as the app checks it;
///   `list(kind)` resolves to a JSON array of that store's saved records.
/// - `sample()` saves one record of every kind and a key for every slot
///   ([`conformance::Sample`](super::conformance::Sample)).
/// - `export(withKeys)` resolves to a backup's text; `import(text,
///   withKeys)` to its report as JSON.
/// - `clear()` empties every store; `forgetKeys()` only the keys.
/// - `selfTest()` runs the shared store tests on a database of their own
///   and resolves to the number of checks passed.
#[cfg(feature = "test-clock")]
pub fn install_test_hooks(store: Rc<dyn Store>) {
    use jiff::Timestamp;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_futures::future_to_promise;

    fn reply(result: Result<JsValue, String>) -> Result<JsValue, JsValue> {
        result.map_err(|err| js_sys::Error::new(&err).into())
    }
    fn text(result: Result<String, String>) -> Result<JsValue, JsValue> {
        reply(result.map(|text| JsValue::from_str(&text)))
    }
    fn done(result: Result<(), String>) -> Result<JsValue, JsValue> {
        reply(result.map(|()| JsValue::UNDEFINED))
    }

    let hooks = js_sys::Object::new();
    let set = |name: &str, hook: JsValue| {
        let _ = Reflect::set(&hooks, &JsValue::from_str(name), &hook);
    };

    let shared = Rc::clone(&store);
    set(
        "put",
        Closure::<dyn Fn(String, String) -> Promise>::new(move |kind: String, json: String| {
            let store = Rc::clone(&shared);
            future_to_promise(
                async move { done(super::put_record_json(&*store, &kind, &json).await) },
            )
        })
        .into_js_value(),
    );
    let shared = Rc::clone(&store);
    set(
        "list",
        Closure::<dyn Fn(String) -> Promise>::new(move |kind: String| {
            let store = Rc::clone(&shared);
            future_to_promise(async move { text(super::list_records_json(&*store, &kind).await) })
        })
        .into_js_value(),
    );
    let shared = Rc::clone(&store);
    set(
        "sample",
        Closure::<dyn Fn() -> Promise>::new(move || {
            let store = Rc::clone(&shared);
            future_to_promise(async move {
                let saved = match super::conformance::Sample::new(Timestamp::now()) {
                    Ok(sample) => sample.save(&*store).await,
                    Err(err) => Err(err),
                };
                done(saved)
            })
        })
        .into_js_value(),
    );
    let shared = Rc::clone(&store);
    set(
        "export",
        Closure::<dyn Fn(bool) -> Promise>::new(move |keys: bool| {
            let store = Rc::clone(&shared);
            future_to_promise(async move {
                let backup = super::export::export(&*store, keys, Timestamp::now()).await;
                text(backup.map_err(|err| err.to_string()))
            })
        })
        .into_js_value(),
    );
    let shared = Rc::clone(&store);
    set(
        "import",
        Closure::<dyn Fn(String, bool) -> Promise>::new(move |backup: String, keys: bool| {
            let store = Rc::clone(&shared);
            future_to_promise(async move {
                let report = super::export::import(&*store, &backup, keys, Timestamp::now())
                    .await
                    .map_err(|err| err.to_string())
                    .and_then(|report| {
                        serde_json::to_string(&report).map_err(|err| err.to_string())
                    });
                text(report)
            })
        })
        .into_js_value(),
    );
    let shared = Rc::clone(&store);
    set(
        "clear",
        Closure::<dyn Fn() -> Promise>::new(move || {
            let store = Rc::clone(&shared);
            future_to_promise(async move {
                for kind in Kind::ALL {
                    if let Err(err) = store.clear_kind(kind).await {
                        return done(Err(err.to_string()));
                    }
                }
                done(Ok(()))
            })
        })
        .into_js_value(),
    );
    let shared = Rc::clone(&store);
    set(
        "forgetKeys",
        Closure::<dyn Fn() -> Promise>::new(move || {
            let store = Rc::clone(&shared);
            future_to_promise(async move {
                done(store.clear_keys().await.map_err(|err| err.to_string()))
            })
        })
        .into_js_value(),
    );
    set(
        "selfTest",
        Closure::<dyn Fn() -> Promise>::new(|| {
            future_to_promise(async {
                let open = || -> Rc<dyn Store> { Rc::new(IdbStore::open(SELF_TEST_DB)) };
                let checks = super::conformance::run(&open).await;
                reply(checks.map(|checks| JsValue::from(u32::try_from(checks).unwrap_or(u32::MAX))))
            })
        })
        .into_js_value(),
    );
    let _ = Reflect::set(
        &js_sys::global(),
        &JsValue::from_str("__pmsTestOnlyStore"),
        &hooks,
    );
}
