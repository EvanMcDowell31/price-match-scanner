//! Core types every other crate shares: GTINs, money (`Cents`), model numbers,
//! and the `Product` and `Offer` types.
//!
//! Compiles for native and wasm targets and does no I/O.

pub mod gtin;
pub mod money;
pub mod offer;
pub mod retailer;

pub use gtin::{Gtin14, GtinError, check_digit};
pub use money::Cents;
pub use offer::*;
pub use retailer::{RetailerId, RetailerIdError};
