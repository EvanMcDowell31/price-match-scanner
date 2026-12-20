//! The in-memory `Store` (T31), for native tests: what IndexedDB does, in a
//! `BTreeMap` per kind. Like IndexedDB, each call does its work when first
//! polled.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Bound;
use std::rc::Rc;

use super::{BrowserEstimate, Entry, Kind, Store, StoreFuture};

/// A [`Store`] in memory. Clones share their data, like two connections to
/// one database.
#[derive(Clone, Default)]
pub struct MemoryStore {
    inner: Rc<Inner>,
}

#[derive(Default)]
struct Inner {
    data: RefCell<BTreeMap<Kind, BTreeMap<String, String>>>,
    persist_requests: Cell<u32>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many times [`Store::request_persistence`] was called.
    pub fn persist_requests(&self) -> u32 {
        self.inner.persist_requests.get()
    }
}

impl Store for MemoryStore {
    fn get_json<'a>(&'a self, kind: Kind, key: &'a str) -> StoreFuture<'a, Option<String>> {
        Box::pin(async move {
            Ok(self
                .inner
                .data
                .borrow()
                .get(&kind)
                .and_then(|records| records.get(key).cloned()))
        })
    }

    fn list_json<'a>(&'a self, kind: Kind, prefix: &'a str) -> StoreFuture<'a, Vec<Entry>> {
        Box::pin(async move {
            let data = self.inner.data.borrow();
            let Some(records) = data.get(&kind) else {
                return Ok(Vec::new());
            };
            Ok(records
                .range::<str, _>((Bound::Included(prefix), Bound::Unbounded))
                .take_while(|(key, _)| key.starts_with(prefix))
                .map(|(key, json)| Entry {
                    kind,
                    key: key.clone(),
                    json: json.clone(),
                })
                .collect())
        })
    }

    fn put_json(&self, entries: Vec<Entry>) -> StoreFuture<'_, ()> {
        Box::pin(async move {
            let mut data = self.inner.data.borrow_mut();
            for entry in entries {
                data.entry(entry.kind)
                    .or_default()
                    .insert(entry.key, entry.json);
            }
            Ok(())
        })
    }

    fn delete_json(&self, kind: Kind, keys: Vec<String>) -> StoreFuture<'_, ()> {
        Box::pin(async move {
            if let Some(records) = self.inner.data.borrow_mut().get_mut(&kind) {
                for key in &keys {
                    records.remove(key);
                }
            }
            Ok(())
        })
    }

    fn clear_kind(&self, kind: Kind) -> StoreFuture<'_, ()> {
        Box::pin(async move {
            self.inner.data.borrow_mut().remove(&kind);
            Ok(())
        })
    }

    fn request_persistence(&self) {
        let asked = &self.inner.persist_requests;
        asked.set(asked.get().saturating_add(1));
    }

    fn browser_estimate(&self) -> StoreFuture<'_, Option<BrowserEstimate>> {
        Box::pin(async { Ok(None) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::conformance::{self, gtin, purchase};
    use crate::store::{PurchaseRecord, SCAN_LIMIT};
    use futures::executor::block_on;
    use jiff::Timestamp;

    #[test]
    fn the_shared_store_tests_pass() {
        let shared = MemoryStore::new();
        let open = move || -> Rc<dyn Store> { Rc::new(shared.clone()) };
        assert_eq!(block_on(conformance::run(&open)), Ok(13));
    }

    #[test]
    fn persistence_is_asked_for_once_the_first_purchase_is_saved() {
        let memory = MemoryStore::new();
        let store: Rc<dyn Store> = Rc::new(memory.clone());
        let now = Timestamp::now();
        let gtin14 = gtin(1).unwrap();
        let first = purchase("p1", &gtin14, 1, now).unwrap();
        block_on(store.put(&crate::state::Settings::default())).unwrap();
        assert_eq!(memory.persist_requests(), 0);
        block_on(store.save_purchase(&first)).unwrap();
        assert_eq!(memory.persist_requests(), 1);
        block_on(store.save_purchase(&purchase("p2", &gtin14, 2, now).unwrap())).unwrap();
        block_on(store.save_purchase(&first)).unwrap();
        assert_eq!(memory.persist_requests(), 1);
    }

    #[test]
    fn clones_share_their_data_and_calls_run_when_awaited() {
        let memory = MemoryStore::new();
        let store: Rc<dyn Store> = Rc::new(memory.clone());
        let other: Rc<dyn Store> = Rc::new(memory);
        let gtin14 = gtin(1).unwrap();
        let bought = purchase("p1", &gtin14, 1, Timestamp::now()).unwrap();
        drop(store.put(&bought));
        assert!(block_on(other.purchases()).unwrap().is_empty());
        block_on(store.put(&bought)).unwrap();
        assert_eq!(
            block_on(other.get::<PurchaseRecord>("p1")).unwrap(),
            Some(bought)
        );
        assert_eq!(SCAN_LIMIT, 200);
        assert_eq!(block_on(other.estimate()).unwrap().browser, None);
    }
}
