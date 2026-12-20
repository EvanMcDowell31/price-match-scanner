//! Parser and request-builder tests against the saved fixtures.
// clippy.toml allows unwrap and expect inside #[test] functions only; the helpers
// and tables here are test code too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod bestbuy;
mod keepa;
mod off;
mod open_prices;
mod searchapi;
mod sentinel;
mod serper;
mod support;
mod upcitemdb;
