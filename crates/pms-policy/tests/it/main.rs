//! pms-policy's integration tests, one binary.
//!
//! `table` tests the embedded table and runs in every build. The importer's
//! tests need the `import` feature: `cargo test -p pms-policy --features
//! import`, or any `--workspace` run, where xtask turns it on.
// clippy.toml allows unwrap and expect inside #[test] functions only; the helpers
// here are test code too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod engine;
#[cfg(feature = "import")]
mod importer;
mod laws;
mod local_ads;
#[cfg(feature = "import")]
mod overlays;
#[cfg(feature = "import")]
mod registry;
mod review_ab;
mod review_c;
mod review_d;
mod store_side;
mod table;
mod windows;
