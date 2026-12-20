//! Storage (T31): the `Store` trait over the IndexedDB database `pms`
//! (schema v1) and its records: settings, keys, products, offers, typed
//! prices, purchases and scans (docs/PLAN.md 1.4). `crate::state`'s
//! `load_settings` and `save_settings` read and write settings through it.

pub mod export;
#[cfg(target_arch = "wasm32")]
pub mod idb;
pub mod memory;
pub mod migrate;
