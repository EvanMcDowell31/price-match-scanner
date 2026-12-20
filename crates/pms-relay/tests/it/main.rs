//! The relay's integration tests (docs/PLAN.md 6.3). Every upstream is a
//! fake: an axum router on 127.0.0.1:0, or an in-process transport where
//! paused time must stay exact. Nothing here contacts a real upstream.
// clippy.toml allows unwrap and expect inside #[test] functions only; the
// helpers here are test code too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod access;
mod cli;
mod client;
mod config;
mod logs;
mod mapping;
mod support;
mod timing;
