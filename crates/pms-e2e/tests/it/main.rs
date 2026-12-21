//! The end-to-end tests, in one binary (docs/PLAN.md 7.1, 7.3). They start
//! one headless browser at a time; run them as
//! `cargo test -p pms-e2e --locked -- --test-threads=1`. The app's tests need
//! `cargo xtask dist --base /price-match-scanner/` first; they pass against a
//! test-clock build too (`--features test-clock --out dist-e2e`, then
//! `PMS_DIST=dist-e2e`).

mod card;
mod harness;
mod lookup;
mod offline;
mod product;
mod purchases;
mod relay;
mod scan;
mod server;
mod settings;
mod shell;
mod smoke;
mod store;
mod support;
mod transport;
mod widths;
