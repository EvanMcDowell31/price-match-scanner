//! Data sources: a request builder and a response parser for each API.
//!
//! No HTTP client and no async live here. Each source builds a plain
//! [`HttpRequest`] and parses `(status, headers, body)` into a
//! [`SourceReply`] or a [`SourceError`]. The app's fetch transport and the
//! relay send the requests. Merchant-to-retailer resolution is the policy
//! crate's; callers pass it to [`RawOffer::resolve`].
//!
//! What every parser does with a reply:
//! - status 0 means the transport could not read the reply at all (CORS or a
//!   network `TypeError`): [`SourceError::Blocked`];
//! - a source's own "nothing found" shape is `Ok` with `found: false`;
//! - any other non-2xx, or a 2xx body that does not decode, is one
//!   [`SourceError`] class (see each module's table test);
//! - a price with more than two decimals is rounded half up and noted in
//!   `SourceReply::notes`.

pub mod bestbuy;
mod common;
mod decimal;
pub mod keepa;
pub mod off;
pub mod open_prices;
pub mod relay;
pub mod searchapi;
pub mod serper;
mod types;
pub mod upcitemdb;

pub use types::{
    CacheStatus, HttpRequest, Method, RawOffer, RelayReply, SourceError, SourceReply, attribution,
};
