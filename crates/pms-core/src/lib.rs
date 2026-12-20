//! Core types every other crate shares: GTINs, money (`Cents`), model numbers,
//! and the `Product` and `Offer` types.
//!
//! Compiles for native and wasm targets and does no I/O.

pub mod gtin;
pub mod model;
pub mod money;
pub mod offer;
pub mod retailer;

pub use gtin::{
    Gtin14, GtinClass, GtinError, Lookup, Symbology, check_digit, classify, normalize,
    upce_compress, upce_expand,
};
pub use model::{ModelMatch, ModelNumber, looks_like_upc};
pub use money::{Cents, MoneyError};
pub use offer::*;
pub use retailer::{RetailerId, RetailerIdError};
