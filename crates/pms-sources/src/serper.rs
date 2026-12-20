//! Serper: Google Shopping results with the shopper's own key
//! (docs/PLAN.md 5). Browser-direct.

use jiff::Timestamp;
use pms_core::{Gtin14, IdentityBasis, InStock, OfferChannel, Seller, SourceId};
use serde::{Deserialize, Serialize};

use crate::common::{Headers, bad_json, classify_status, clean, is_success, parse_shipping};
use crate::decimal::parse_price_text;
use crate::searchapi::query_text;
use crate::{HttpRequest, Method, RawOffer, SourceError, SourceReply, attribution};

/// The fixed origin the key may go to.
pub const ORIGIN: &str = "https://google.serper.dev";

#[derive(Serialize)]
struct RequestBody<'a> {
    q: &'a str,
    gl: &'static str,
}

/// `POST /shopping`, header `X-API-KEY`, body `{"q":…,"gl":"us"}`. The query is
/// "brand model" when both are known, else the GTIN-12 (or GTIN-13).
pub fn shopping_request(
    key: &str,
    gtin: &Gtin14,
    brand: Option<&str>,
    model: Option<&str>,
) -> Option<HttpRequest> {
    let q = query_text(gtin, brand, model)?;
    let body = serde_json::to_string(&RequestBody { q: &q, gl: "us" }).ok()?;
    Some(HttpRequest {
        method: Method::Post,
        url: format!("{ORIGIN}/shopping"),
        headers: vec![
            ("X-API-KEY".to_owned(), key.to_owned()),
            ("Content-Type".to_owned(), "application/json".to_owned()),
        ],
        body: Some(body),
    })
}

#[derive(Deserialize)]
struct Body {
    message: Option<String>,
    shopping: Option<Vec<Item>>,
}

#[derive(Deserialize)]
struct Item {
    source: Option<String>,
    link: Option<String>,
    price: Option<String>,
    delivery: Option<String>,
}

/// Parses a shopping reply. Serper stamps nothing, so offers are seen at
/// `now`. The seller is never claimed: "Amazon.com - Seller" is kept as the
/// merchant text only.
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` |
/// | 2xx with `shopping` | `Ok` with an offer for each priced item |
/// | 2xx without items | `Ok`, `found: false` |
/// | 2xx, body that doesn't decode | `Err(BadPayload)` |
/// | 401, 403 | `Err(AuthFailed)` |
/// | any non-2xx whose `message` mentions credits | `Err(QuotaExhausted)` |
/// | 429 | `Err(RateLimited)` |
/// | 404 | `Err(NotFound)` |
/// | 5xx, 408 | `Err(Unavailable)` |
/// | other | `Err(BadPayload)` |
pub fn parse(
    _gtin: &Gtin14,
    now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    let source = SourceId::Serper;
    let decoded = serde_json::from_str::<Body>(body);
    if !is_success(status) {
        let out_of_credits = decoded
            .ok()
            .and_then(|b| b.message)
            .is_some_and(|m| m.to_ascii_lowercase().contains("credits"));
        if out_of_credits {
            return Err(SourceError::QuotaExhausted);
        }
        return Err(classify_status(status, headers, true));
    }
    let b = decoded.map_err(|e| bad_json(&e))?;
    let mut notes = Vec::new();
    let mut offers = Vec::new();
    for item in b.shopping.unwrap_or_default() {
        let Some(money) = item.price.as_deref().and_then(parse_price_text) else {
            continue;
        };
        if money.rounded {
            notes.push("a price had more than two decimals and was rounded to cents".to_owned());
        }
        offers.push(RawOffer {
            merchant_name: clean(item.source.as_deref()),
            merchant_domain: None,
            seller: Seller::Unknown,
            price: money.cents,
            shipping: item
                .delivery
                .as_deref()
                .and_then(|d| parse_shipping(d, &mut notes)),
            in_stock: InStock::Unknown,
            channel: OfferChannel::Online,
            url: clean(item.link.as_deref()),
            observed_at: now,
            model: None,
            identity: IdentityBasis::Fuzzy,
            deal_flags: Vec::new(),
            source,
        });
    }
    notes.dedup();
    Ok(SourceReply {
        source,
        found: !offers.is_empty(),
        product: None,
        offers,
        attribution: attribution(source),
        notes,
    })
}
