//! The lookup orchestrator (T34): identity from the cache and the open
//! databases, then offers from each source within its budget, merged, cached
//! and given verdicts; offline, saved data with its age (docs/PLAN.md 1.3
//! steps 4–7, 1.6). It makes the offer ids that `#/card/<offer-id>` carries.

use pms_core::{Offer, Product, RetailerId};
use pms_policy::Verdict;

use crate::route::OfferId;

/// Everything the cashier card shows about one offer: the store the shopper
/// is at, the product, the competitor's offer and the engine's verdict on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardData {
    /// The store the shopper is at ("I'm at").
    pub store: RetailerId,
    pub product: Product,
    pub offer: Offer,
    pub verdict: Verdict,
}

/// The saved offer with this id, for the card. T34 fills this in; until
/// then no offer is saved, so it returns `None`.
pub fn card_data(_offer: &OfferId) -> Option<CardData> {
    None
}
