//! UPCitemdb: product identity plus a list of merchant offers
//! (docs/PLAN.md 5). The trial endpoint needs no key but is CORS-blocked, so
//! the relay calls it; the paid endpoint takes the owner's own key from the
//! browser.

use jiff::Timestamp;
use pms_core::{
    DealKind, Gtin14, IdentityBasis, InStock, OfferChannel, Product, ProductField, Seller, SourceId,
};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::common::{
    Headers, bad_json, classify_status, clean, decode_entities, domain_of, is_success,
    parse_shipping, set_field, ts_from_secs, usable_model,
};
use crate::decimal::parse_json_price;
use crate::{HttpRequest, RawOffer, SourceError, SourceReply, attribution};

/// The fixed origin, for the trial and the paid endpoint alike.
pub const ORIGIN: &str = "https://api.upcitemdb.com";

/// Offers last updated more than this many days before `now` are stale.
pub const STALE_AFTER_DAYS: i64 = 30;

/// The spelling sent: the 12-digit UPC-A when the key starts with 00 (the
/// bench found the 12-, 13- and 14-digit forms return the same data, and UPC-A
/// is UPCitemdb's own), else the 13-digit EAN. `None` for keys with neither.
fn code(gtin: &Gtin14) -> Option<&str> {
    gtin.gtin12().or_else(|| gtin.gtin13())
}

/// `GET /prod/trial/lookup?upc=…`, no key (relay only: CORS blocks browsers).
pub fn trial_request(gtin: &Gtin14) -> Option<HttpRequest> {
    Some(HttpRequest::get(format!(
        "{ORIGIN}/prod/trial/lookup?upc={}",
        code(gtin)?
    )))
}

/// `GET /prod/v1/lookup?upc=…` with the paid key in the `user_key` header and
/// `key_type: 3scale`.
pub fn paid_request(gtin: &Gtin14, key: &str) -> Option<HttpRequest> {
    let mut req = HttpRequest::get(format!("{ORIGIN}/prod/v1/lookup?upc={}", code(gtin)?));
    req.headers = vec![
        ("user_key".to_owned(), key.to_owned()),
        ("key_type".to_owned(), "3scale".to_owned()),
    ];
    Some(req)
}

/// Whether an offer last updated at `observed_at` is stale at `now`.
pub fn is_stale(observed_at: Timestamp, now: Timestamp) -> bool {
    now.as_second().saturating_sub(observed_at.as_second()) > STALE_AFTER_DAYS * 86_400
}

#[derive(Deserialize)]
struct Body {
    code: Option<String>,
    items: Option<Vec<Item>>,
}

#[derive(Deserialize)]
struct Item {
    title: Option<String>,
    brand: Option<String>,
    model: Option<String>,
    color: Option<String>,
    size: Option<String>,
    category: Option<String>,
    offers: Option<Vec<Offer>>,
}

#[derive(Deserialize)]
struct Offer {
    merchant: Option<String>,
    domain: Option<String>,
    currency: Option<String>,
    price: Option<Box<RawValue>>,
    shipping: Option<String>,
    condition: Option<String>,
    availability: Option<String>,
    link: Option<String>,
    updated_t: Option<i64>,
}

fn flag_for(condition: &str) -> Option<DealKind> {
    let c = condition.to_ascii_lowercase();
    if c.contains("refurb") {
        Some(DealKind::Refurbished)
    } else if c.contains("open box") || c.contains("open-box") {
        Some(DealKind::OpenBox)
    } else if c.contains("used") || c.contains("pre-owned") {
        Some(DealKind::Used)
    } else {
        None
    }
}

fn offer(o: Offer, notes: &mut Vec<String>) -> Option<RawOffer> {
    // Offers in CAD or GBP are not US prices. A blank currency means USD.
    if !matches!(
        o.currency.as_deref().map(str::trim),
        None | Some("") | Some("USD")
    ) {
        return None;
    }
    let money = parse_json_price(o.price.as_deref())?;
    // A price of 0 is a missing price (Albertsons rows in the bench).
    if money.cents.0 <= 0 {
        return None;
    }
    if money.rounded {
        notes.push("a price had more than two decimals and was rounded to cents".to_owned());
    }
    let name = clean(o.merchant.as_deref()).map(|n| decode_entities(&n));
    let mut deal_flags = Vec::new();
    deal_flags.extend(o.condition.as_deref().and_then(flag_for));
    let in_stock = match o.availability.as_deref().map(str::to_ascii_lowercase) {
        Some(a) if a.contains("out of stock") => InStock::No,
        Some(a) if a.contains("in stock") => InStock::Yes,
        _ => InStock::Unknown,
    };
    Some(RawOffer {
        merchant_name: name,
        merchant_domain: o.domain.as_deref().and_then(domain_of),
        seller: Seller::Unknown,
        price: money.cents,
        shipping: o.shipping.as_deref().and_then(|s| parse_shipping(s, notes)),
        in_stock,
        channel: OfferChannel::Online,
        url: clean(o.link.as_deref()),
        // A missing time is the oldest possible, so the offer reads as stale.
        observed_at: o
            .updated_t
            .and_then(ts_from_secs)
            .unwrap_or(Timestamp::UNIX_EPOCH),
        model: None,
        identity: IdentityBasis::ExactGtin,
        deal_flags,
        source: SourceId::UpcItemDb,
    })
}

/// Parses a lookup reply (trial or paid).
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` |
/// | 2xx, `items: []` | `Ok`, `found: false` |
/// | 2xx with an item | `Ok`, product from the first item, its USD offers |
/// | 2xx, body that doesn't decode | `Err(BadPayload)` |
/// | 429, body code `EXCEED_LIMIT` | `Err(QuotaExhausted)` |
/// | 429 otherwise | `Err(RateLimited)` |
/// | 401, 403 | `Err(AuthFailed)` |
/// | 404 | `Err(NotFound)` |
/// | 5xx, 408 | `Err(Unavailable)` |
/// | other (400 `INVALID_UPC`…) | `Err(BadPayload)` |
pub fn parse(
    gtin: &Gtin14,
    _now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    if !is_success(status) {
        if status == 429
            && serde_json::from_str::<Body>(body)
                .is_ok_and(|b| b.code.as_deref() == Some("EXCEED_LIMIT"))
        {
            return Err(SourceError::QuotaExhausted);
        }
        return Err(classify_status(status, headers, true));
    }
    let b: Body = serde_json::from_str(body).map_err(|e| bad_json(&e))?;
    let source = SourceId::UpcItemDb;
    let Some(item) = b.items.and_then(|items| items.into_iter().next()) else {
        return Ok(SourceReply {
            source,
            found: false,
            product: None,
            offers: Vec::new(),
            attribution: attribution(source),
            notes: Vec::new(),
        });
    };
    let mut product = Product::bare(gtin.clone());
    set_field(
        &mut product,
        ProductField::Name,
        clean(item.title.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Brand,
        clean(item.brand.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Model,
        usable_model(item.model.as_deref(), gtin),
        source,
    );
    set_field(
        &mut product,
        ProductField::Size,
        clean(item.size.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Color,
        clean(item.color.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Category,
        clean(item.category.as_deref()),
        source,
    );
    let mut notes = Vec::new();
    let offers = item
        .offers
        .unwrap_or_default()
        .into_iter()
        .filter_map(|o| offer(o, &mut notes))
        .collect();
    notes.dedup();
    Ok(SourceReply {
        source,
        found: true,
        product: Some(product),
        offers,
        attribution: attribution(source),
        notes,
    })
}
