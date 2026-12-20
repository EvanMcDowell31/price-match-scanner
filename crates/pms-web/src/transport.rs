//! The fetch transport (T32): every network call the app makes goes through
//! [`send`]. Callers (the lookup orchestrator, the relay client) decide what
//! to ask; this module decides how it is sent (docs/PLAN.md 1.5, 1.6, 5, 2.6).
//!
//! - [`origin`]: key-origin binding. A request goes only to the fixed origin
//!   of the source in its [`Purpose`] (for the relay, the origin the caller
//!   hands in). Anything else is refused before any fetch.
//! - [`budget`]: per-host token buckets and per-scan call caps. Over budget
//!   is [`SourceError::RateLimited`] without a fetch.
//! - `fetch` (browser only): `credentials: "omit"`, no referrer, CORS,
//!   no cache, no redirects, an 8 s limit.
//!
//! Nothing here logs a URL, header or body: they can hold keys.

use std::cell::RefCell;

use pms_core::SourceId;
use pms_sources::{HttpRequest, SourceError};
use serde::{Deserialize, Serialize};

pub mod budget;
#[cfg(target_arch = "wasm32")]
mod fetch;
#[cfg(all(feature = "test-clock", target_arch = "wasm32"))]
mod hook;
pub mod origin;
#[cfg(test)]
mod sentinel;

pub use budget::{Budgets, DEFAULT_SEARCHAPI_CALLS_PER_SCAN};
pub use origin::Refusal;

/// How long a call may take, from sending to the last byte of the body.
pub const TIMEOUT_MS: u32 = 8_000;

/// Who a request is for. The transport sends it only to that party's origin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Purpose {
    /// A source the browser calls directly; its origin is fixed in
    /// `pms_sources`.
    Source(SourceId),
    /// The relay, at the origin the caller keeps (`https`; `http://127.0.0.1:<port>`
    /// in test builds).
    Relay { origin: String },
}

/// What came back, as the `pms_sources` parsers take it. Status 0 means the
/// browser could not read the reply (CORS or a network `TypeError`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

// A reply's headers and body can hold what a request sent: never printed.
impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Reply({})", self.status)
    }
}

/// Why nothing came back. Carries the class only, never a URL.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// A source error: a timeout is `Unavailable`; over budget is `RateLimited`.
    #[error(transparent)]
    Source(#[from] SourceError),
    /// The browser says it is offline (`navigator.onLine`), so the UI can say
    /// so instead of "blocked".
    #[error("offline")]
    Offline,
    /// The request was refused before any fetch: a bug in the caller.
    #[error("refused: {0}")]
    Refused(#[from] Refusal),
}

impl From<SendError> for SourceError {
    /// For callers that only have `SourceError`: offline is `Unavailable`; a
    /// refused request is `Blocked`.
    fn from(err: SendError) -> Self {
        match err {
            SendError::Source(err) => err,
            SendError::Offline => SourceError::Unavailable,
            SendError::Refused(_) => SourceError::Blocked,
        }
    }
}

thread_local! {
    static BUDGETS: RefCell<Budgets> = RefCell::new(Budgets::new());
}

/// Starts a scan: the per-scan call caps go back to zero. `searchapi_calls`
/// is the setting's value (default [`DEFAULT_SEARCHAPI_CALLS_PER_SCAN`]).
pub fn begin_scan(searchapi_calls: u32) {
    BUDGETS.with_borrow_mut(|budgets| budgets.begin_scan(searchapi_calls));
}

fn now_ms() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or(0)
}

/// Checks the binding and the budget; `Ok` means one call was taken and the
/// request may be sent.
fn admit(request: &HttpRequest, purpose: &Purpose) -> Result<(), SendError> {
    origin::check(request, purpose)?;
    let host = origin::host_of(&request.url).ok_or(Refusal::BadUrl)?;
    BUDGETS.with_borrow_mut(|budgets| budgets.admit(purpose, &host, now_ms()))?;
    Ok(())
}

/// Sends `request` for `purpose`.
///
/// - Refused or over budget: an error, and nothing is sent.
/// - The browser offline: [`SendError::Offline`].
/// - Past [`TIMEOUT_MS`]: `Source(Unavailable)`.
/// - A network or CORS failure, or a redirect: `Ok` with status 0, which the
///   parsers turn into `Blocked`.
///
/// Native builds have no network: after the checks they answer `Unavailable`.
pub async fn send(request: &HttpRequest, purpose: &Purpose) -> Result<Reply, SendError> {
    admit(request, purpose)?;
    #[cfg(target_arch = "wasm32")]
    {
        fetch::fetch(request).await
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Err(SendError::Source(SourceError::Unavailable))
    }
}
