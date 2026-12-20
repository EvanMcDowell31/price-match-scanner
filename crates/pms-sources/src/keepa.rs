//! Keepa: Amazon's own price and the marketplace low, by barcode
//! (docs/PLAN.md 5). Keepa's terms keep the key off the browser, so the relay
//! calls it with the key in the URL.

use jiff::Timestamp;
use pms_core::{
    Cents, Gtin14, IdentityBasis, InStock, OfferChannel, Product, ProductField, Seller, SourceId,
};
use serde::Deserialize;
use serde_json::Value;

use crate::common::{
    Headers, bad_json, classify_status, clean, enc, is_success, set_field, ts_from_keepa_minutes,
    usable_model,
};
use crate::{HttpRequest, RawOffer, SourceError, SourceReply, attribution};

/// The fixed origin the key may go to.
pub const ORIGIN: &str = "https://api.keepa.com";

/// `csv` index of Amazon's own price.
const AMAZON: usize = 0;
/// `csv` index of the marketplace's lowest new price (Amazon included).
const NEW: usize = 1;

/// `GET /product?key=…&domain=1&code=…`. Domain 1 is amazon.com. The code is
/// the 12-digit UPC-A when the key starts with 00, else the 13-digit EAN.
pub fn request(key: &str, gtin: &Gtin14) -> Option<HttpRequest> {
    let code = gtin.gtin12().or_else(|| gtin.gtin13())?;
    Some(HttpRequest::get(format!(
        "{ORIGIN}/product?key={}&domain=1&code={code}",
        enc(key)
    )))
}

#[derive(Deserialize)]
struct Body {
    #[serde(rename = "refillIn")]
    refill_in: Option<i64>,
    error: Option<KeepaError>,
    products: Option<Vec<Prod>>,
}

#[derive(Deserialize)]
struct KeepaError {
    message: Option<String>,
}

#[derive(Deserialize)]
struct Prod {
    title: Option<String>,
    brand: Option<String>,
    model: Option<String>,
    #[serde(rename = "partNumber")]
    part_number: Option<String>,
    color: Option<String>,
    size: Option<String>,
    #[serde(rename = "upcList")]
    upc_list: Option<Vec<String>>,
    #[serde(rename = "eanList")]
    ean_list: Option<Vec<String>>,
    #[serde(rename = "lastUpdate")]
    last_update: Option<i64>,
    csv: Option<Vec<Value>>,
}

/// The newest point of a price series: `[time, price, time, price, …]` with
/// -1 meaning no offer. `None` when there is no history or no current price.
fn current(csv: &[Value], index: usize) -> Option<(i64, Cents)> {
    let series: Vec<i64> = csv
        .get(index)?
        .as_array()?
        .iter()
        .filter_map(Value::as_i64)
        .collect();
    // A trailing odd value is not a pair; ignore it.
    let end = series.len() / 2 * 2;
    let (time, price) = (
        *series.get(end.checked_sub(2)?)?,
        *series.get(end.checked_sub(1)?)?,
    );
    (price > 0).then_some((time, Cents(price)))
}

fn same_code(list: &Option<Vec<String>>, gtin: &Gtin14) -> bool {
    let key = gtin.as_str().trim_start_matches('0');
    list.iter()
        .flatten()
        .any(|c| c.trim_start_matches('0') == key)
}

fn amazon_offer(price: Cents, seller: Seller, seen: Timestamp, model: Option<String>) -> RawOffer {
    RawOffer {
        merchant_name: Some("Amazon".to_owned()),
        merchant_domain: Some("amazon.com".to_owned()),
        seller,
        price,
        shipping: None,
        // A current price means the item can be bought.
        in_stock: InStock::Yes,
        channel: OfferChannel::Online,
        url: None,
        observed_at: seen,
        model,
        identity: IdentityBasis::ExactGtin,
        deal_flags: Vec::new(),
        source: SourceId::Keepa,
    }
}

/// Parses a product reply. Several ASINs can share a barcode; the first whose
/// UPC or EAN list holds our code is used, else the first. The AMAZON series
/// is Amazon's own price (first party). NEW is the marketplace's lowest new
/// price with Amazon counted in, so it makes a marketplace offer only when it
/// is lower than Amazon's own price or Amazon has none. Prices are integer
/// cents; times are Keepa minutes.
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` |
/// | 2xx with a product | `Ok`, `found: true` |
/// | 2xx, no products | `Ok`, `found: false` |
/// | 2xx, no products and an `error` | `Err(BadPayload)` |
/// | 2xx, body that doesn't decode | `Err(BadPayload)` |
/// | 402 | `Err(AuthFailed)` |
/// | 429 (out of tokens) | `Err(RateLimited)`, `retry_after` from `refillIn` |
/// | 5xx, 408 | `Err(Unavailable)` |
/// | 404 | `Err(NotFound)` |
/// | other (400, 405…) | `Err(BadPayload)` |
pub fn parse(
    gtin: &Gtin14,
    now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    let source = SourceId::Keepa;
    let decoded = serde_json::from_str::<Body>(body);
    if !is_success(status) {
        return Err(match status {
            402 => SourceError::AuthFailed,
            429 => {
                let secs = decoded
                    .ok()
                    .and_then(|b| b.refill_in)
                    .filter(|ms| *ms >= 0)
                    .and_then(|ms| u32::try_from(ms.saturating_add(999) / 1000).ok());
                match classify_status(429, headers, true) {
                    SourceError::RateLimited { retry_after } => SourceError::RateLimited {
                        retry_after: secs.or(retry_after),
                    },
                    other => other,
                }
            }
            _ => classify_status(status, headers, true),
        });
    }
    let b = decoded.map_err(|e| bad_json(&e))?;
    let products = b.products.unwrap_or_default();
    let Some(index) = products
        .iter()
        .position(|p| same_code(&p.upc_list, gtin) || same_code(&p.ean_list, gtin))
        .or_else(|| (!products.is_empty()).then_some(0))
    else {
        if let Some(e) = b.error {
            return Err(SourceError::BadPayload(format!(
                "error reply: {}",
                e.message.unwrap_or_default()
            )));
        }
        return Ok(SourceReply {
            source,
            found: false,
            product: None,
            offers: Vec::new(),
            attribution: attribution(source),
            notes: Vec::new(),
        });
    };
    let Some(p) = products.into_iter().nth(index) else {
        return Err(SourceError::BadPayload("product list changed".to_owned()));
    };
    // The listing's own model number (not the part number) goes on its offers.
    let listed_model = usable_model(p.model.as_deref(), gtin);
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
        ProductField::Model,
        usable_model(p.model.as_deref(), gtin)
            .or_else(|| usable_model(p.part_number.as_deref(), gtin)),
        source,
    );
    set_field(
        &mut product,
        ProductField::Size,
        clean(p.size.as_deref()),
        source,
    );
    set_field(
        &mut product,
        ProductField::Color,
        clean(p.color.as_deref()),
        source,
    );

    let csv = p.csv.unwrap_or_default();
    let refreshed = p.last_update.and_then(ts_from_keepa_minutes);
    // When Keepa last looked, else when the price last changed, else now.
    let seen = |changed: i64| {
        refreshed
            .or_else(|| ts_from_keepa_minutes(changed))
            .unwrap_or(now)
    };
    let amazon = current(&csv, AMAZON);
    let new = current(&csv, NEW);
    let mut offers = Vec::new();
    if let Some((t, price)) = amazon {
        offers.push(amazon_offer(
            price,
            Seller::FirstParty,
            seen(t),
            listed_model.clone(),
        ));
    }
    if let Some((t, price)) = new
        && amazon.is_none_or(|(_, a)| price < a)
    {
        offers.push(amazon_offer(
            price,
            Seller::Marketplace,
            seen(t),
            listed_model,
        ));
    }
    Ok(SourceReply {
        source,
        found: true,
        product: Some(product),
        offers,
        attribution: attribution(source),
        notes: Vec::new(),
    })
}
