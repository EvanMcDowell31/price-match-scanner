//! Reason codes, their severities, and the outcome they add up to
//! (docs/PLAN.md 4, "How the verdict forms").

use serde::{Deserialize, Serialize};

/// How much a reason weighs. Ordered: `Info < Check < Block`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// For the shopper's information; the match can still go ahead.
    Info,
    /// Something to confirm before asking.
    Check,
    /// The policy rules the match out.
    Block,
}

/// The verdict's headline. Ordered from best to worst for the shopper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    WillMatch,
    CheckFirst,
    WontMatch,
}

/// Shown with every outcome's words: the app only coaches.
pub const STORE_DECIDES: &str = "the store decides at the register";

impl Outcome {
    /// "Will match", "Check first" or "Won't match", the only verdict words
    /// the app uses, each shown with [`STORE_DECIDES`].
    pub fn label(self) -> &'static str {
        match self {
            Outcome::WillMatch => "Will match",
            Outcome::CheckFirst => "Check first",
            Outcome::WontMatch => "Won't match",
        }
    }

    /// Won't match if any reason blocks, else Check first if any asks for a
    /// check, else Will match. The order of the reasons doesn't matter.
    pub fn from_reasons(reasons: &[Reason]) -> Outcome {
        match reasons.iter().map(|r| r.severity).max() {
            Some(Severity::Block) => Outcome::WontMatch,
            Some(Severity::Check) => Outcome::CheckFirst,
            Some(Severity::Info) | None => Outcome::WillMatch,
        }
    }
}

/// Why a verdict is what it is. The serde names (snake_case) are stable: the
/// app stores them with each check. Each code has one severity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonCode {
    /// Rule 1: no published policy (GameStop), or a store the table lacks.
    NoPolicyFound,
    /// Rule 1: the policy doesn't say whether the store matches competitors.
    PolicyUnclear,
    /// Rule 2: the store doesn't match its own website.
    OwnSiteNotMatched,
    /// Rule 2: the policy doesn't say whether it matches its own website.
    OwnSiteUnclear,
    /// Rule 3.
    StoreDoesNotMatchCompetitors,
    /// Rule 4: this side of the store, or this competitor on it, isn't matched.
    ChannelNotAccepted,
    /// Rule 4: the policy doesn't say whether this side of the store matches.
    ChannelUnconfirmed,
    /// Rule 5: excluded, or not on the list.
    NotOnCompetitorList,
    /// Rule 5: a local store's ad.
    LocalAreaRequired,
    /// Rule 5: a local ad, and the policy doesn't say whether those count.
    LocalAdsUnclear,
    /// Rule 5: local ads count only from stores within some miles of the
    /// store, which the app can't tell.
    DistanceUnconfirmed,
    /// Rule 5: competitors count, but the policy doesn't name them.
    CompetitorListUnpublished,
    /// Rule 5: the store decides each request.
    CaseByCase,
    /// Rule 5: a brand's own site, on a brand list the app can't read.
    BrandSiteUnconfirmed,
    /// Rule 6.
    MarketplaceSeller,
    /// Rule 6.
    SellerUnconfirmed,
    /// Rule 7.
    OutOfStock,
    /// Rule 7.
    StockUnconfirmed,
    /// Rule 8.
    CategoryNotCovered,
    /// Rule 8.
    CategoryUnconfirmed,
    /// Rule 9.
    MemberPriceExcluded,
    /// Rule 9: a member price accepted only live in store.
    MemberPriceNeedsLiveProof,
    /// Rule 9: the same, shown live in store.
    MemberPriceLiveInStore,
    /// Rule 9.
    MemberPriceUnstated,
    /// Rule 10.
    DealExcluded,
    /// Rule 10: a deal flag the policy says nothing about.
    DealUnstated,
    /// Rule 11.
    HolidayBlackout,
    /// Rule 12.
    ModelMatched,
    /// Rule 12, with the derivative-model caveat.
    DifferentModel,
    /// Rule 12: one model number is the other plus a suffix.
    ModelSuffixDiffers,
    /// Rule 12: found by barcode, and the store matches by model number.
    ModelNumberUnconfirmed,
    /// Rule 12: matched by name only.
    IdentityUnconfirmed,
    /// Rule 12: the shopper says it's the same item.
    IdentityAsserted,
    /// Rule 13.
    PriceCurrent,
    /// Rule 13.
    PriceNotCurrent,
    /// Rule 13: a crowd price (Open Prices).
    ProofNeeded,
    /// Rule 14.
    ScreenshotRefused,
    /// Rule 14.
    ProofFormatRefused,
    /// Rule 14.
    ProofFormatRequired,
    /// Rule 14.
    ProofFormatUnstated,
    /// Rule 15: shipping counted into the competitor's price.
    ShippingAdded,
    /// Rule 15.
    ShippingUnknown,
    /// Rule 15: the store beats the competitor's price.
    BeatsPrice,
    /// Rule 15.
    NotLower,
    /// Rule 15.
    ShelfPriceUnknown,
    /// Rule 16.
    PolicyMayBeOutdated,
    /// Rule 17: the research list's conditions for this competitor, verbatim.
    CompetitorConditions,
    /// Rule 17: the policy's limits, verbatim.
    Limits,
    /// Rule 17: how to ask, verbatim.
    HowToRequest,
}

impl ReasonCode {
    /// Every code, in rule order.
    pub const ALL: [ReasonCode; 49] = [
        ReasonCode::NoPolicyFound,
        ReasonCode::PolicyUnclear,
        ReasonCode::OwnSiteNotMatched,
        ReasonCode::OwnSiteUnclear,
        ReasonCode::StoreDoesNotMatchCompetitors,
        ReasonCode::ChannelNotAccepted,
        ReasonCode::ChannelUnconfirmed,
        ReasonCode::NotOnCompetitorList,
        ReasonCode::LocalAreaRequired,
        ReasonCode::LocalAdsUnclear,
        ReasonCode::DistanceUnconfirmed,
        ReasonCode::CompetitorListUnpublished,
        ReasonCode::CaseByCase,
        ReasonCode::BrandSiteUnconfirmed,
        ReasonCode::MarketplaceSeller,
        ReasonCode::SellerUnconfirmed,
        ReasonCode::OutOfStock,
        ReasonCode::StockUnconfirmed,
        ReasonCode::CategoryNotCovered,
        ReasonCode::CategoryUnconfirmed,
        ReasonCode::MemberPriceExcluded,
        ReasonCode::MemberPriceNeedsLiveProof,
        ReasonCode::MemberPriceLiveInStore,
        ReasonCode::MemberPriceUnstated,
        ReasonCode::DealExcluded,
        ReasonCode::DealUnstated,
        ReasonCode::HolidayBlackout,
        ReasonCode::ModelMatched,
        ReasonCode::DifferentModel,
        ReasonCode::ModelSuffixDiffers,
        ReasonCode::ModelNumberUnconfirmed,
        ReasonCode::IdentityUnconfirmed,
        ReasonCode::IdentityAsserted,
        ReasonCode::PriceCurrent,
        ReasonCode::PriceNotCurrent,
        ReasonCode::ProofNeeded,
        ReasonCode::ScreenshotRefused,
        ReasonCode::ProofFormatRefused,
        ReasonCode::ProofFormatRequired,
        ReasonCode::ProofFormatUnstated,
        ReasonCode::ShippingAdded,
        ReasonCode::ShippingUnknown,
        ReasonCode::BeatsPrice,
        ReasonCode::NotLower,
        ReasonCode::ShelfPriceUnknown,
        ReasonCode::PolicyMayBeOutdated,
        ReasonCode::CompetitorConditions,
        ReasonCode::Limits,
        ReasonCode::HowToRequest,
    ];

    /// The code's fixed severity.
    pub fn severity(self) -> Severity {
        match self {
            ReasonCode::OwnSiteNotMatched
            | ReasonCode::StoreDoesNotMatchCompetitors
            | ReasonCode::ChannelNotAccepted
            | ReasonCode::NotOnCompetitorList
            | ReasonCode::MarketplaceSeller
            | ReasonCode::OutOfStock
            | ReasonCode::CategoryNotCovered
            | ReasonCode::MemberPriceExcluded
            | ReasonCode::MemberPriceNeedsLiveProof
            | ReasonCode::DealExcluded
            | ReasonCode::HolidayBlackout
            | ReasonCode::DifferentModel
            | ReasonCode::ScreenshotRefused
            | ReasonCode::ProofFormatRefused
            | ReasonCode::ProofFormatRequired
            | ReasonCode::NotLower => Severity::Block,
            ReasonCode::NoPolicyFound
            | ReasonCode::PolicyUnclear
            | ReasonCode::OwnSiteUnclear
            | ReasonCode::ChannelUnconfirmed
            | ReasonCode::LocalAdsUnclear
            | ReasonCode::DistanceUnconfirmed
            | ReasonCode::CompetitorListUnpublished
            | ReasonCode::CaseByCase
            | ReasonCode::BrandSiteUnconfirmed
            | ReasonCode::SellerUnconfirmed
            | ReasonCode::StockUnconfirmed
            | ReasonCode::CategoryUnconfirmed
            | ReasonCode::MemberPriceUnstated
            | ReasonCode::DealUnstated
            | ReasonCode::ModelSuffixDiffers
            | ReasonCode::ModelNumberUnconfirmed
            | ReasonCode::IdentityUnconfirmed
            | ReasonCode::PriceNotCurrent
            | ReasonCode::ProofNeeded
            | ReasonCode::ProofFormatUnstated
            | ReasonCode::ShippingUnknown
            | ReasonCode::PolicyMayBeOutdated => Severity::Check,
            ReasonCode::LocalAreaRequired
            | ReasonCode::MemberPriceLiveInStore
            | ReasonCode::ModelMatched
            | ReasonCode::IdentityAsserted
            | ReasonCode::PriceCurrent
            | ReasonCode::ShippingAdded
            | ReasonCode::BeatsPrice
            | ReasonCode::ShelfPriceUnknown
            | ReasonCode::CompetitorConditions
            | ReasonCode::Limits
            | ReasonCode::HowToRequest => Severity::Info,
        }
    }
}

/// One reason, with the card's plain-English text.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reason {
    pub code: ReasonCode,
    /// Always `code.severity()`.
    pub severity: Severity,
    pub text: String,
}

impl Reason {
    /// A reason with its code's severity.
    pub fn new(code: ReasonCode, text: impl Into<String>) -> Reason {
        Reason {
            code,
            severity: code.severity(),
            text: text.into(),
        }
    }
}
