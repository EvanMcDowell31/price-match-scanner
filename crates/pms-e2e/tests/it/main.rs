//! The end-to-end tests, in one binary (docs/PLAN.md 7.1, 7.3). They start
//! one headless browser at a time; run them as
//! `cargo test -p pms-e2e --locked -- --test-threads=1`. The smoke test needs
//! `cargo xtask dist --base /price-match-scanner/` first.

mod harness;
mod server;
mod smoke;
mod support;
