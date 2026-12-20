//! End-to-end tests in headless Chromium (docs/PLAN.md 7.3).
//!
//! - [`StaticServer`] serves `dist/` at `/price-match-scanner/` on
//!   `127.0.0.1`, as GitHub Pages would.
//! - [`Launch`] starts the headless shell (`PMS_CHROME`, never a headed
//!   Chrome) with a fresh profile, fake media devices and, with
//!   [`Launch::fake_camera`], a Y4M file as the camera.
//! - [`Session`] owns the browser. Every request any page, worker or service
//!   worker makes is paused through CDP `Fetch.requestPaused` and recorded in
//!   a [`NetworkLog`]: the static server's are let through, external ones are
//!   answered from a [`Fixture`], and anything else is failed and makes
//!   [`Session::close`] return an error. A host resolver rule backs this up:
//!   no host but `127.0.0.1` resolves.
//! - [`Tab`] collects CSP violations and console errors, and waits on
//!   promises built from MutationObserver or page events, never by sleeping.
//! - When a wait, click or check fails, the tab saves a screenshot, its HTML
//!   and a report in the test's folder, `target/pms-e2e/<test>/`
//!   ([`test_output_dir`]); a failed [`Session::close`] saves the network
//!   log there. The error names the files. CI uploads `target/pms-e2e/`.
//!
//! Tests run one browser at a time (`cargo test -p pms-e2e --locked --
//! --test-threads=1`); [`Launch::start`] also waits for any other session in
//! the process to close. Use `#[tokio::test]`'s default current-thread
//! runtime: [`Tab::problems`] and [`Session::close`] rely on it to have seen
//! every event the browser sent before their round trip.

mod chrome;
mod network;
mod output;
mod server;
mod tab;

use std::fmt;
use std::path::{Path, PathBuf};

pub use chrome::{Launch, Session};
pub use network::{Answer, Fixture, NetworkLog, Request};
pub use output::{output_dir, test_output_dir};
pub use server::StaticServer;
pub use tab::{Problems, ServiceWorker, Tab};

/// Where the site is mounted, as on GitHub Pages.
pub const BASE: &str = "/price-match-scanner/";

/// A harness error: a plain message, so a failing test prints it as is.
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<chromiumoxide::error::CdpError> for Error {
    fn from(err: chromiumoxide::error::CdpError) -> Self {
        Self(format!("CDP: {err}"))
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Self(err.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The workspace root, two levels above this crate.
pub fn workspace_root() -> PathBuf {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir
        .ancestors()
        .nth(2)
        .unwrap_or(crate_dir)
        .to_path_buf()
}

/// The built site: `PMS_DIST` if set, otherwise `dist/` in the workspace. A
/// relative `PMS_DIST` is taken from the workspace root, where `cargo xtask
/// dist --out` writes it (tests themselves run in this crate's folder).
pub fn dist_dir() -> PathBuf {
    match std::env::var_os("PMS_DIST").filter(|dir| !dir.is_empty()) {
        Some(dir) => workspace_root().join(dir),
        None => workspace_root().join("dist"),
    }
}
