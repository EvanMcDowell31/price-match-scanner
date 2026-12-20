//! pms-policy's integration tests, one binary.
//!
//! The importer's tests need the `import` feature: `cargo test -p pms-policy
//! --features import`, or any `--workspace` run, where xtask turns it on.
// clippy.toml allows unwrap and expect inside #[test] functions only; the helpers
// here are test code too.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[cfg(feature = "import")]
mod overlays;
#[cfg(feature = "import")]
mod registry;
