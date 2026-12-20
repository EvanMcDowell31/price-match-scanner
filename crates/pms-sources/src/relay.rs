//! The browser's request to the relay (docs/PLAN.md 6.1). It carries the
//! device's relay token, never a provider key: those stay in the relay's secrets.

use pms_core::Gtin14;

use pms_core::SourceId;

use crate::HttpRequest;

/// The sources the relay serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelaySource {
    UpcItemDb,
    Keepa,
    BestBuy,
}

impl RelaySource {
    pub fn source(self) -> SourceId {
        match self {
            Self::UpcItemDb => SourceId::UpcItemDb,
            Self::Keepa => SourceId::Keepa,
            Self::BestBuy => SourceId::BestBuy,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::UpcItemDb => "/v1/upcitemdb/lookup",
            Self::Keepa => "/v1/keepa/product",
            Self::BestBuy => "/v1/bestbuy/product",
        }
    }
}

/// `GET {relay}/v1/<source>/…?gtin=<14>` with `Authorization: Bearer <token>`.
pub fn request(relay_origin: &str, token: &str, source: RelaySource, gtin: &Gtin14) -> HttpRequest {
    let mut req = HttpRequest::get(format!(
        "{}{}?gtin={}",
        relay_origin.trim_end_matches('/'),
        source.path(),
        gtin
    ));
    req.headers = vec![("Authorization".to_owned(), format!("Bearer {token}"))];
    req
}
