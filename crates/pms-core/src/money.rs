//! Money as integer cents. Never floats. docs/PLAN.md 5 ("Money").
//!
//! The type is fixed here so other crates can use it; parsing, display and
//! the basis-point maths are task T11.

use serde::{Deserialize, Serialize};

/// An amount in US cents.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Cents(pub i64);

impl Cents {
    pub const ZERO: Cents = Cents(0);
}
