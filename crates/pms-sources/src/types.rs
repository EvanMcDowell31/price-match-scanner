//! The shapes every source shares.

use jiff::Timestamp;
use pms_core::{
    Cents, DealKind, IdentityBasis, InStock, Offer, OfferChannel, Product, RetailerId, Seller,
    SourceId,
};
use serde::{Deserialize, Serialize};

/// HTTP methods the sources use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    Get,
    Post,
}

/// A request for the transport to send. Keys, when a source has one, are in the
/// URL or the headers, never anywhere else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl HttpRequest {
    pub(crate) fn get(url: String) -> Self {
        Self {
            method: Method::Get,
            url,
            headers: Vec::new(),
            body: None,
        }
    }
}

/// Why a lookup gave no usable reply. One class per upstream outcome (docs/PLAN.md A7).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    /// The endpoint answered 404 without the source's own "no such product" shape.
    #[error("not found")]
    NotFound,
    /// Too many requests; wait `retry_after` seconds when the source says how long.
    #[error("rate limited")]
    RateLimited { retry_after: Option<u32> },
    /// A 5xx, a timeout or a network failure.
    #[error("source unavailable")]
    Unavailable,
    /// The key (or token) was refused.
    #[error("key refused")]
    AuthFailed,
    /// The plan's calls or credits are used up.
    #[error("quota exhausted")]
    QuotaExhausted,
    /// A reply that does not decode, or a status the table has no row for.
    #[error("bad payload: {0}")]
    BadPayload(String),
    /// The browser could not read the reply (CORS or a `TypeError`), or a
    /// keyless source refused us with 401 or 403.
    #[error("blocked")]
    Blocked,
}

/// An offer before its merchant is resolved to a retailer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawOffer {
    pub merchant_name: Option<String>,
    pub merchant_domain: Option<String>,
    pub seller: Seller,
    pub price: Cents,
    pub shipping: Option<Cents>,
    pub in_stock: InStock,
    pub channel: OfferChannel,
    pub url: Option<String>,
    pub observed_at: Timestamp,
    /// The model number the source lists for the offer's item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub identity: IdentityBasis,
    pub deal_flags: Vec<DealKind>,
    pub source: SourceId,
}

impl RawOffer {
    /// Turns the offer into an [`Offer`] when `resolve(name, domain)` knows the
    /// merchant, and gives it back unchanged when not. The resolver belongs to
    /// the policy crate and is passed in so this crate doesn't depend on its data.
    // The error is the offer itself, handed back to the caller.
    #[allow(clippy::result_large_err)]
    pub fn resolve(
        self,
        resolve: impl Fn(Option<&str>, Option<&str>) -> Option<RetailerId>,
    ) -> Result<Offer, RawOffer> {
        match resolve(
            self.merchant_name.as_deref(),
            self.merchant_domain.as_deref(),
        ) {
            Some(competitor) => Ok(Offer {
                competitor,
                merchant_name: self.merchant_name,
                seller: self.seller,
                price: self.price,
                shipping: self.shipping,
                in_stock: self.in_stock,
                channel: self.channel,
                url: self.url,
                observed_at: self.observed_at,
                model: self.model,
                identity: self.identity,
                deal_flags: self.deal_flags,
                source: self.source,
            }),
            None => Err(self),
        }
    }
}

/// What a parser returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceReply {
    pub source: SourceId,
    pub found: bool,
    pub product: Option<Product>,
    pub offers: Vec<RawOffer>,
    pub attribution: &'static str,
    /// Plain-text info lines, such as "price rounded to cents".
    pub notes: Vec<String>,
}

/// Whether the relay answered from its cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheStatus {
    Hit,
    Miss,
}

/// The relay's reply body (docs/PLAN.md 6.1), shared by the relay and the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayReply {
    pub source: SourceId,
    pub fetched_at: Timestamp,
    pub cache: CacheStatus,
    pub found: bool,
    pub product: Option<Product>,
    pub offers: Vec<RawOffer>,
    pub attribution: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl SourceReply {
    /// The reply as the relay sends it.
    pub fn into_relay(self, fetched_at: Timestamp, cache: CacheStatus) -> RelayReply {
        RelayReply {
            source: self.source,
            fetched_at,
            cache,
            found: self.found,
            product: self.product,
            offers: self.offers,
            attribution: self.attribution.to_owned(),
            notes: self.notes,
        }
    }
}

impl RelayReply {
    /// The reply as a parser gives it. The attribution text comes from the
    /// source, not from the wire.
    pub fn into_reply(self) -> SourceReply {
        SourceReply {
            attribution: attribution(self.source),
            source: self.source,
            found: self.found,
            product: self.product,
            offers: self.offers,
            notes: self.notes,
        }
    }
}

/// The credit line a source asks for (docs/PLAN.md 5), shown wherever its data is.
pub fn attribution(source: SourceId) -> &'static str {
    match source {
        SourceId::OpenFoodFacts => "Product data © Open Food Facts contributors, ODbL",
        SourceId::OpenProductsFacts => "Product data © Open Products Facts contributors, ODbL",
        SourceId::OpenBeautyFacts => "Product data © Open Beauty Facts contributors, ODbL",
        SourceId::OpenPrices => "Prices: Open Prices (Open Food Facts), ODbL",
        SourceId::UpcItemDb => "UPCitemdb",
        SourceId::SearchApi => "via SearchApi (Google Shopping)",
        SourceId::Serper => "via Serper",
        SourceId::Keepa => "Data by Keepa",
        SourceId::BestBuy => "Product data and prices from Best Buy",
        SourceId::Typed => "",
    }
}
