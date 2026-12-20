//! Price-match policies: the compiled policy table, the engine that gives each
//! offer a verdict, purchase windows, `.ics` reminders and check-live links.
//!
//! The runtime part compiles for wasm: the [`Registry`] resolves merchants
//! from APIs by domain and name ([`Registry::resolve`]).
//!
//! The `import` feature adds the importer (raw research schema, overlays,
//! validation, compiler). It is native only, for `cargo xtask policies`.

#[cfg(all(feature = "import", target_arch = "wasm32"))]
compile_error!("pms-policy's `import` feature is native only: the wasm build must not pull toml");

pub mod ics;
pub mod registry;

#[cfg(feature = "import")]
pub mod raw;
#[cfg(feature = "import")]
pub mod validate;

pub use registry::{Registry, Retailer, Search, normalize_domain, normalize_name};
