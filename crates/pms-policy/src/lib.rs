//! Price-match policies: the compiled policy table, the engine that gives each
//! offer a verdict, purchase windows, `.ics` reminders and check-live links.
//!
//! The runtime part compiles for wasm: [`table()`] parses the embedded
//! `data/policies.compiled.json` once and answers by retailer id
//! ([`Table::policy`], [`Table::retailer`]), resolves merchants from APIs
//! ([`Table::resolve_merchant`]) and builds check-live links
//! ([`Table::search_links`]).
//!
//! The `import` feature adds the importer (raw research schema, overlays,
//! validation, compiler). It is native only, for `cargo xtask policies`.

#[cfg(all(feature = "import", target_arch = "wasm32"))]
compile_error!("pms-policy's `import` feature is native only: the wasm build must not pull toml");

pub mod engine;
pub mod ics;
pub mod policy;
pub mod registry;
pub mod table;
pub mod windows;

#[cfg(feature = "import")]
pub mod compile;
#[cfg(feature = "import")]
pub mod overlay;
#[cfg(feature = "import")]
pub mod raw;
#[cfg(feature = "import")]
pub mod validate;

pub use engine::{
    Category, Ctx, DateRange, Outcome, Reason, ReasonCode, STORE_DECIDES, Severity, Suggestion,
    Verdict, blackout_dates, evaluate, thanksgiving,
};
pub use policy::{
    Blackout, CompetitorRule, Credit, Holiday, Identity, LocalStores, MemberTier, MembershipPrice,
    OwnSiteRule, OwnWindow, Policy, Proof, ProofSet, ProofStance, SellerRule, Shipping, Status,
    StockRule, Target, Tri, WindowKind, WindowStart,
};
pub use registry::{Registry, Retailer, Search, normalize_domain, normalize_name};
pub use table::{SearchKind, SearchLink, SearchQuery, Table, TableError, table, try_table};
pub use windows::{Adjustment, CloseBasis, Purchase, Window, windows};
