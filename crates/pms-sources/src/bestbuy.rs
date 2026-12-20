//! Best Buy Products API: Best Buy's own price, its model number and its
//! category path, by UPC (docs/PLAN.md 5). CORS blocks browsers, so the relay calls it with the key
//! in the URL. Best Buy's terms cap how long its data may be kept at 72 hours;
//! the cache above this crate enforces that.

use jiff::Timestamp;
use pms_core::{
    Gtin14, IdentityBasis, InStock, OfferChannel, Product, ProductField, Seller, SourceId,
};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::common::{
    Headers, bad_json, classify_status, clean, enc, is_success, set_field, ts_lenient, usable_model,
};
use crate::decimal::parse_json_price;
use crate::{HttpRequest, RawOffer, SourceError, SourceReply, attribution};

/// The fixed origin the key may go to.
pub const ORIGIN: &str = "https://api.bestbuy.com";

/// The attributes asked for.
const SHOW: &str = "sku,name,upc,modelNumber,manufacturer,regularPrice,salePrice,onSale,priceUpdateDate,onlineAvailability,inStoreAvailability,url,categoryPath.name";

/// `GET /v1/products(upc in(<12>,<13>))?format=json&show=…&apiKey=…`. Best
/// Buy files a UPC under its 12-digit form; both spellings are asked for when
/// the key has a 12-digit one, else only the 13-digit one. The space in `upc in`
/// is sent as `%20`.
pub fn request(key: &str, gtin: &Gtin14) -> Option<HttpRequest> {
    let codes = match (gtin.gtin12(), gtin.gtin13()) {
        (Some(g12), Some(g13)) => format!("{g12},{g13}"),
        (None, Some(g13)) => g13.to_owned(),
        _ => return None,
    };
    Some(HttpRequest::get(format!(
        "{ORIGIN}/v1/products(upc%20in({codes}))?format=json&show={SHOW}&apiKey={}",
        enc(key)
    )))
}

#[derive(Deserialize)]
struct Body {
    products: Option<Vec<Item>>,
}

#[derive(Deserialize)]
struct Item {
    name: Option<String>,
    #[serde(rename = "modelNumber")]
    model_number: Option<String>,
    manufacturer: Option<String>,
    #[serde(rename = "salePrice")]
    sale_price: Option<Box<RawValue>>,
    #[serde(rename = "priceUpdateDate")]
    price_update_date: Option<String>,
    #[serde(rename = "onlineAvailability")]
    online_availability: Option<bool>,
    url: Option<String>,
    #[serde(rename = "categoryPath")]
    category_path: Option<Vec<CategoryNode>>,
}

/// One step of `categoryPath`, which runs from the most general category to
/// the most specific. Only the name is asked for.
#[derive(Deserialize)]
struct CategoryNode {
    name: Option<String>,
}

/// The category path as one line for the category reader in pms-policy, such
/// as "TV & Home Theater > TVs". The root, `cat00000` "Best Buy", names no
/// kind of goods and is left out.
fn category_line(path: Option<&[CategoryNode]>) -> Option<String> {
    let names: Vec<String> = path?
        .iter()
        .filter_map(|node| clean(node.name.as_deref()))
        .filter(|name| !name.eq_ignore_ascii_case("best buy"))
        .collect();
    (!names.is_empty()).then(|| names.join(" > "))
}

/// Parses a products reply: the first product is the identity, and each
/// product's `salePrice` is Best Buy's own offer. `priceUpdateDate` is read as
/// a zoned time, a time with no zone (taken as UTC) or a date; when it is
/// missing or unreadable the offer is seen at `now`.
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` |
/// | 2xx, `products: []` (total 0) | `Ok`, `found: false` |
/// | 2xx with products | `Ok`, `found: true` |
/// | 2xx, body that doesn't decode | `Err(BadPayload)` |
/// | 403, text naming a quota or limit | `Err(QuotaExhausted)` |
/// | 403 otherwise | `Err(AuthFailed)` |
/// | 429 | `Err(RateLimited)` |
/// | 404 | `Err(NotFound)` |
/// | 5xx, 408 | `Err(Unavailable)` |
/// | other (400, 405…) | `Err(BadPayload)` |
pub fn parse(
    gtin: &Gtin14,
    now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    let source = SourceId::BestBuy;
    if !is_success(status) {
        // Best Buy sends 403 both for a bad key and for a spent allowance;
        // the docs don't give the body, so only its words can tell them apart.
        let lower = body.to_ascii_lowercase();
        if status == 403 && (lower.contains("quota") || lower.contains("limit")) {
            return Err(SourceError::QuotaExhausted);
        }
        return Err(classify_status(status, headers, true));
    }
    let b: Body = serde_json::from_str(body).map_err(|e| bad_json(&e))?;
    let products = b.products.unwrap_or_default();
    let Some(first) = products.first() else {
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
        clean(first.name.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Brand,
        clean(first.manufacturer.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Model,
        usable_model(first.model_number.as_deref(), gtin),
        source,
    );
    set_field(
        &mut product,
        ProductField::Category,
        category_line(first.category_path.as_deref()),
        source,
    );
    let mut notes = Vec::new();
    let mut offers = Vec::new();
    for item in &products {
        let Some(money) = parse_json_price(item.sale_price.as_deref()) else {
            continue;
        };
        if money.rounded {
            notes.push("a price had more than two decimals and was rounded to cents".to_owned());
        }
        offers.push(RawOffer {
            merchant_name: Some("Best Buy".to_owned()),
            merchant_domain: Some("bestbuy.com".to_owned()),
            seller: Seller::FirstParty,
            price: money.cents,
            shipping: None,
            in_stock: match item.online_availability {
                Some(true) => InStock::Yes,
                Some(false) => InStock::No,
                None => InStock::Unknown,
            },
            channel: OfferChannel::Online,
            url: clean(item.url.as_deref()),
            observed_at: item
                .price_update_date
                .as_deref()
                .and_then(ts_lenient)
                .unwrap_or(now),
            model: usable_model(item.model_number.as_deref(), gtin),
            identity: IdentityBasis::ExactGtin,
            deal_flags: Vec::new(),
            source,
        });
    }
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
