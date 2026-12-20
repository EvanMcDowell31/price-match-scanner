//! What a scan identifies (`Product`) and what a source or the shopper says a
//! competitor charges (`Offer`), plus the small enums the policy engine reads.
//! Pure data: no I/O and no rules. docs/PLAN.md 1.3 and 4.1.

use serde::{Deserialize, Serialize};

use crate::{Cents, Gtin14, RetailerId};

/// Where a value came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceId {
    OpenFoodFacts,
    OpenProductsFacts,
    OpenBeautyFacts,
    OpenPrices,
    UpcItemDb,
    SearchApi,
    Serper,
    Keepa,
    BestBuy,
    /// The shopper typed it.
    Typed,
}

/// A product field that can carry its own source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductField {
    Name,
    Brand,
    Model,
    Size,
    Color,
    Category,
}

/// The item a scan identifies. Brand and model matter most: stores match on
/// brand and model number, not on the barcode.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Product {
    pub gtin14: Gtin14,
    pub name: Option<String>,
    pub brand: Option<String>,
    pub model: Option<String>,
    pub size: Option<String>,
    pub color: Option<String>,
    pub category: Option<String>,
    /// Which source gave each field that is set.
    pub field_sources: Vec<(ProductField, SourceId)>,
}

impl Product {
    /// A product known only by its key.
    pub fn bare(gtin14: Gtin14) -> Self {
        Self {
            gtin14,
            name: None,
            brand: None,
            model: None,
            size: None,
            color: None,
            category: None,
            field_sources: Vec::new(),
        }
    }
}

/// Who sells the item in an offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seller {
    /// The retailer itself ("sold by Amazon", "sold and fulfilled by").
    FirstParty,
    /// A third-party seller on the retailer's marketplace.
    Marketplace,
    /// The source doesn't say. Never guess Marketplace or FirstParty.
    Unknown,
}

/// Stock as the offer states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InStock {
    Yes,
    No,
    Unknown,
}

/// How sure we are that the offer is for the same item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityBasis {
    /// The source looked it up by this GTIN; the model number is unconfirmed.
    ExactGtin,
    /// The model number matches exactly (after normalising).
    ExactModel,
    /// The shopper says it is the same item.
    UserAsserted,
    /// A keyword or title match only.
    Fuzzy,
}

/// Where the competitor's price is offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferChannel {
    /// On the competitor's website or app.
    Online,
    /// In a local store's ad or on its shelf.
    LocalAd,
}

/// The side of the store where the shopper is buying.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    InStore,
    Online,
}

/// Kinds of deal that policies exclude. A flag is set only when the source
/// or the shopper says so; an unknown flag never blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DealKind {
    Clearance,
    OpenBox,
    Refurbished,
    Used,
    Coupon,
    Bundle,
    Rebate,
    /// Black Friday, Cyber Monday, flash sales, daily deals and other
    /// limited-time events.
    LimitedTimeEvent,
    /// Walmart's Rollback and similar store events.
    Rollback,
    SpecialOrder,
    /// A price for members or club card holders only.
    MemberPrice,
}

/// What the shopper will show the cashier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofForm {
    /// The competitor's live web page or app, on the shopper's phone.
    LivePage,
    /// A screenshot of the page.
    Screenshot,
    /// The competitor's ad on paper.
    PrintedAd,
    /// The competitor's ad or circular in digital form, on a phone.
    DigitalAd,
    /// A printed copy of the web page.
    Printout,
    /// A photo of an ad or a shelf sign.
    Photo,
}

/// One price for the product at one competitor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// The competitor, resolved through the registry.
    pub competitor: RetailerId,
    /// The merchant as the source named it, kept for display and for brand-site
    /// checks ("YETI" sold on yeti.com).
    pub merchant_name: Option<String>,
    pub seller: Seller,
    /// The price before tax and shipping.
    pub price: Cents,
    /// `None` means unknown; `Some(Cents::ZERO)` means free.
    pub shipping: Option<Cents>,
    pub in_stock: InStock,
    pub channel: OfferChannel,
    /// A direct link to the offer, if the source gave one.
    pub url: Option<String>,
    /// When the price was seen (by the source, or typed by the shopper).
    pub observed_at: jiff::Timestamp,
    /// The model number the competitor lists for the item, when the source
    /// gives one. The policy engine compares it with the product's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub identity: IdentityBasis,
    pub deal_flags: Vec<DealKind>,
    pub source: SourceId,
}
