//! SearchApi.io: Google Shopping results and Kroger's product page, with the
//! shopper's own key (docs/PLAN.md 5). Browser-direct.

use jiff::Timestamp;
use pms_core::{
    DealKind, Gtin14, IdentityBasis, InStock, OfferChannel, Product, ProductField, Seller, SourceId,
};
use serde::Deserialize;

use crate::common::{
    Headers, bad_json, classify_status, clean, domain_of, enc, is_success, parse_shipping,
    set_field, ts_lenient,
};
use crate::decimal::parse_price_text;
use crate::{HttpRequest, RawOffer, SourceError, SourceReply, attribution};

/// The fixed origin the key may go to.
pub const ORIGIN: &str = "https://www.searchapi.io";

/// The search text: "brand model" when both are known, else the GTIN-12 (the
/// 13-digit spelling for keys that have no 12-digit one). `None` for other keys.
pub fn query_text(gtin: &Gtin14, brand: Option<&str>, model: Option<&str>) -> Option<String> {
    if let (Some(b), Some(m)) = (clean(brand), clean(model)) {
        return Some(format!("{b} {m}"));
    }
    gtin.gtin12().or_else(|| gtin.gtin13()).map(str::to_owned)
}

/// `GET /api/v1/search?engine=google_shopping&q=…&gl=us&api_key=…`.
pub fn shopping_request(
    key: &str,
    gtin: &Gtin14,
    brand: Option<&str>,
    model: Option<&str>,
) -> Option<HttpRequest> {
    let q = query_text(gtin, brand, model)?;
    Some(HttpRequest::get(format!(
        "{ORIGIN}/api/v1/search?engine=google_shopping&q={}&gl=us&api_key={}",
        enc(&q),
        enc(key)
    )))
}

/// `GET /api/v1/search?engine=kroger_product&product_id=…&api_key=…`, the
/// product id being the GTIN-14 without its check digit.
pub fn kroger_request(key: &str, gtin: &Gtin14) -> HttpRequest {
    HttpRequest::get(format!(
        "{ORIGIN}/api/v1/search?engine=kroger_product&product_id={}&api_key={}",
        gtin.kroger_product_id(),
        enc(key)
    ))
}

#[derive(Deserialize)]
struct ErrorBody {
    error: Option<String>,
}

/// What an error reply means. The status table is documented; the body
/// wording is inferred (the saved docs show only `{"error":"Invalid API key."}`).
fn classify(status: u16, headers: &Headers, error: Option<&str>) -> SourceError {
    let text = error.unwrap_or_default().to_ascii_lowercase();
    if text.contains("api key") {
        return SourceError::AuthFailed;
    }
    if [
        "quota",
        "credits",
        "out of searches",
        "no searches",
        "all of your searches",
        "upgrade your plan",
    ]
    .iter()
    .any(|w| text.contains(w))
    {
        return SourceError::QuotaExhausted;
    }
    if is_success(status) {
        return SourceError::BadPayload(format!("error reply: {}", error.unwrap_or("unknown")));
    }
    classify_status(status, headers, true)
}

fn not_found(error: Option<&str>) -> bool {
    error.is_some_and(|e| e.to_ascii_lowercase().contains("not found"))
}

fn observed_at(meta: Option<&Meta>, now: Timestamp) -> Timestamp {
    meta.and_then(|m| m.created_at.as_deref())
        .and_then(ts_lenient)
        .unwrap_or(now)
}

#[derive(Deserialize)]
struct Meta {
    created_at: Option<String>,
}

#[derive(Deserialize)]
struct ShoppingBody {
    error: Option<String>,
    search_metadata: Option<Meta>,
    shopping_results: Option<Vec<ShoppingResult>>,
}

#[derive(Deserialize)]
struct ShoppingResult {
    seller: Option<String>,
    price: Option<String>,
    product_link: Option<String>,
    delivery: Option<String>,
    durability: Option<String>,
    installment: Option<serde_json::Value>,
}

fn empty(source: SourceId, found: bool, product: Option<Product>) -> SourceReply {
    SourceReply {
        source,
        found,
        product,
        offers: Vec::new(),
        attribution: attribution(source),
        notes: Vec::new(),
    }
}

/// Parses a `google_shopping` reply. Offers are keyword matches
/// (`IdentityBasis::Fuzzy`) and the seller is never claimed. Results sold on an
/// instalment plan are dropped: their price text is the down payment.
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` |
/// | 2xx with `shopping_results` | `Ok` with an offer for each priced result |
/// | 2xx without `shopping_results` | `Ok`, `found: false` |
/// | 2xx, body that doesn't decode | `Err(BadPayload)` |
/// | any status, `error` mentions the API key | `Err(AuthFailed)` |
/// | any status, `error` mentions quota or credits | `Err(QuotaExhausted)` |
/// | 401, 403 | `Err(AuthFailed)` |
/// | 429 | `Err(RateLimited)` |
/// | 404 | `Err(NotFound)` |
/// | 5xx, 408 | `Err(Unavailable)` |
/// | other | `Err(BadPayload)` |
pub fn parse_shopping(
    _gtin: &Gtin14,
    now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    let source = SourceId::SearchApi;
    if !is_success(status) {
        let err = serde_json::from_str::<ErrorBody>(body)
            .ok()
            .and_then(|b| b.error);
        return Err(classify(status, headers, err.as_deref()));
    }
    let b: ShoppingBody = serde_json::from_str(body).map_err(|e| bad_json(&e))?;
    if b.error.is_some() {
        return Err(classify(status, headers, b.error.as_deref()));
    }
    let seen = observed_at(b.search_metadata.as_ref(), now);
    let Some(results) = b.shopping_results.filter(|r| !r.is_empty()) else {
        return Ok(empty(source, false, None));
    };
    let mut notes = Vec::new();
    let mut offers = Vec::new();
    for r in results {
        if r.installment.is_some() {
            continue;
        }
        let Some(money) = r.price.as_deref().and_then(parse_price_text) else {
            continue;
        };
        if money.rounded {
            notes.push("a price had more than two decimals and was rounded to cents".to_owned());
        }
        let mut deal_flags = Vec::new();
        if let Some(d) = r.durability.as_deref().map(str::to_ascii_lowercase) {
            if d.contains("refurb") {
                deal_flags.push(DealKind::Refurbished);
            } else if d.contains("pre-owned") || d.contains("used") {
                deal_flags.push(DealKind::Used);
            }
        }
        offers.push(RawOffer {
            merchant_name: clean(r.seller.as_deref()),
            merchant_domain: None,
            seller: Seller::Unknown,
            price: money.cents,
            shipping: r
                .delivery
                .as_deref()
                .and_then(|d| parse_shipping(d, &mut notes)),
            in_stock: InStock::Unknown,
            channel: OfferChannel::Online,
            url: clean(r.product_link.as_deref()),
            observed_at: seen,
            model: None,
            identity: IdentityBasis::Fuzzy,
            deal_flags,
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

#[derive(Deserialize)]
struct KrogerBody {
    error: Option<String>,
    search_metadata: Option<Meta>,
    search_parameters: Option<KrogerParams>,
    product: Option<KrogerProduct>,
    store: Option<KrogerStore>,
}

#[derive(Deserialize)]
struct KrogerParams {
    kroger_domain: Option<String>,
}

#[derive(Deserialize)]
struct KrogerStore {
    banner: Option<String>,
}

#[derive(Deserialize)]
struct KrogerProduct {
    title: Option<String>,
    link: Option<String>,
    brand: Option<String>,
    size: Option<String>,
    price: Option<String>,
    currency: Option<String>,
    seller: Option<KrogerSeller>,
    is_out_of_stock: Option<bool>,
}

#[derive(Deserialize)]
struct KrogerSeller {
    name: Option<String>,
}

/// Parses a `kroger_product` reply into the product and Kroger's own price.
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` |
/// | 2xx with `product` | `Ok`, `found: true`, one offer when `price` reads |
/// | 2xx without `product`, or an `error` saying "not found" | `Ok`, `found: false` |
/// | 2xx, body that doesn't decode | `Err(BadPayload)` |
/// | errors as for [`parse_shopping`] | |
pub fn parse_kroger(
    gtin: &Gtin14,
    now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    let source = SourceId::SearchApi;
    let decoded = serde_json::from_str::<KrogerBody>(body);
    if !is_success(status) {
        let err = decoded.ok().and_then(|b| b.error);
        if not_found(err.as_deref()) {
            return Ok(empty(source, false, None));
        }
        return Err(classify(status, headers, err.as_deref()));
    }
    let b = decoded.map_err(|e| bad_json(&e))?;
    if b.error.is_some() {
        if not_found(b.error.as_deref()) {
            return Ok(empty(source, false, None));
        }
        return Err(classify(status, headers, b.error.as_deref()));
    }
    let Some(p) = b.product else {
        return Ok(empty(source, false, None));
    };
    let mut product = Product::bare(gtin.clone());
    set_field(
        &mut product,
        ProductField::Name,
        clean(p.title.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Brand,
        clean(p.brand.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Size,
        clean(p.size.as_deref()),
        source,
    );
    let mut reply = empty(source, true, Some(product));
    let usd = matches!(p.currency.as_deref(), None | Some("USD"));
    if let (true, Some(money)) = (usd, p.price.as_deref().and_then(parse_price_text)) {
        if money.rounded {
            reply
                .notes
                .push("a price had more than two decimals and was rounded to cents".to_owned());
        }
        let banner = b.store.and_then(|s| s.banner);
        let first_party = p.seller.and_then(|s| s.name).is_some_and(|n| {
            n.eq_ignore_ascii_case("kroger") || banner.as_deref() == Some(n.as_str())
        });
        reply.offers.push(RawOffer {
            merchant_name: Some("Kroger".to_owned()),
            merchant_domain: b
                .search_parameters
                .and_then(|s| s.kroger_domain)
                .and_then(|d| domain_of(&d))
                .or_else(|| Some("kroger.com".to_owned())),
            seller: if first_party {
                Seller::FirstParty
            } else {
                Seller::Unknown
            },
            price: money.cents,
            shipping: None,
            in_stock: match p.is_out_of_stock {
                Some(true) => InStock::No,
                Some(false) => InStock::Yes,
                None => InStock::Unknown,
            },
            channel: OfferChannel::Online,
            url: clean(p.link.as_deref()),
            observed_at: observed_at(b.search_metadata.as_ref(), now),
            model: None,
            identity: IdentityBasis::ExactGtin,
            deal_flags: Vec::new(),
            source,
        });
    }
    Ok(reply)
}
