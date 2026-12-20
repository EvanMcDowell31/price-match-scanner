//! Open Prices: crowd-sourced shelf prices from the Open Food Facts project,
//! no key (docs/PLAN.md 5).

use jiff::Timestamp;
use pms_core::{DealKind, Gtin14, IdentityBasis, InStock, OfferChannel, Seller, SourceId};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::common::{
    Headers, bad_json, classify_status, clean, domain_of, is_success, ts_from_date, ts_lenient,
};
use crate::decimal::parse_json_price;
use crate::{HttpRequest, RawOffer, SourceError, SourceReply, attribution};

/// The fixed origin.
pub const ORIGIN: &str = "https://prices.openfoodfacts.org";

/// `GET /api/v1/prices?product_code={gtin13}&…`: US shops, newest first, 20
/// rows. Never the 12-digit form (it returns 0 rows). `None` when the key has
/// no GTIN-13 spelling.
pub fn request(gtin: &Gtin14) -> Option<HttpRequest> {
    let gtin13 = gtin.gtin13()?;
    Some(HttpRequest::get(format!(
        "{ORIGIN}/api/v1/prices?product_code={gtin13}&location__osm_address_country_code=US&order_by=-created&size=20"
    )))
}

#[derive(Deserialize)]
struct Body {
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    price: Option<Box<RawValue>>,
    currency: Option<String>,
    date: Option<String>,
    created: Option<String>,
    price_per: Option<String>,
    price_is_discounted: Option<bool>,
    discount_type: Option<String>,
    location: Option<Location>,
}

#[derive(Deserialize)]
struct Location {
    osm_name: Option<String>,
    osm_brand: Option<String>,
    website_url: Option<String>,
}

/// Parses a prices reply: USD prices per unit only, newest `date` first.
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` |
/// | 2xx with `items` | `Ok`; `found` is whether any USD price was kept |
/// | 2xx, body that doesn't decode | `Err(BadPayload)` |
/// | 429 | `Err(RateLimited)` |
/// | 401, 403 | `Err(Blocked)` |
/// | 404 | `Err(NotFound)` |
/// | 5xx, 408 | `Err(Unavailable)` |
/// | other | `Err(BadPayload)` |
pub fn parse(
    _gtin: &Gtin14,
    _now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    if !is_success(status) {
        return Err(classify_status(status, headers, false));
    }
    let b: Body = serde_json::from_str(body).map_err(|e| bad_json(&e))?;
    let mut notes = Vec::new();
    let mut offers: Vec<RawOffer> = Vec::new();
    for item in b.items {
        if item.currency.as_deref() != Some("USD") {
            continue;
        }
        // A price per kilo or per litre is not the shelf price of one item.
        if item.price_per.as_deref().is_some_and(|p| p != "UNIT") {
            continue;
        }
        let Some(money) = parse_json_price(item.price.as_deref()) else {
            continue;
        };
        let Some(observed_at) = item
            .date
            .as_deref()
            .and_then(ts_from_date)
            .or_else(|| item.created.as_deref().and_then(ts_lenient))
        else {
            continue;
        };
        if money.rounded {
            notes.push("a price had more than two decimals and was rounded to cents".to_owned());
        }
        let loc = item.location;
        let name = loc
            .as_ref()
            .and_then(|l| clean(l.osm_brand.as_deref()).or_else(|| clean(l.osm_name.as_deref())));
        let domain = loc
            .as_ref()
            .and_then(|l| l.website_url.as_deref())
            .and_then(domain_of);
        let mut deal_flags = Vec::new();
        if item.price_is_discounted == Some(true)
            && item.discount_type.as_deref() == Some("LOYALTY_PROGRAM")
        {
            deal_flags.push(DealKind::MemberPrice);
        }
        offers.push(RawOffer {
            merchant_name: name,
            merchant_domain: domain,
            seller: Seller::Unknown,
            price: money.cents,
            shipping: None,
            in_stock: InStock::Unknown,
            channel: OfferChannel::LocalAd,
            url: None,
            observed_at,
            model: None,
            identity: IdentityBasis::ExactGtin,
            deal_flags,
            source: SourceId::OpenPrices,
        });
    }
    notes.dedup();
    // Newest first. The sort is stable, so ties keep the API's order.
    offers.sort_by_key(|o| std::cmp::Reverse(o.observed_at));
    Ok(SourceReply {
        source: SourceId::OpenPrices,
        found: !offers.is_empty(),
        product: None,
        offers,
        attribution: attribution(SourceId::OpenPrices),
        notes,
    })
}
