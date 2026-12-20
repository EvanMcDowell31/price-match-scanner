//! Open Food Facts, Open Products Facts and Open Beauty Facts: product
//! identity by GTIN-13, no key (docs/PLAN.md 5).
//!
//! The three databases share one API. A GTIN-13 in the path; `status: 0` in
//! the body means "not found", and Open Products Facts and Open Beauty Facts
//! also send HTTP 404 with that body.

use jiff::Timestamp;
use pms_core::{Gtin14, Product, ProductField, SourceId};
use serde::Deserialize;

use crate::common::{Headers, bad_json, classify_status, clean, is_success, set_field};
use crate::{HttpRequest, SourceError, SourceReply, attribution};

/// The fields asked for.
const FIELDS: &str =
    "code,product_name,brands,quantity,categories_tags,countries_tags,last_modified_t";

/// Which of the three databases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Database {
    Food,
    Products,
    Beauty,
}

impl Database {
    /// The fixed origin requests go to.
    pub fn origin(self) -> &'static str {
        match self {
            Self::Food => "https://world.openfoodfacts.org",
            Self::Products => "https://world.openproductsfacts.org",
            Self::Beauty => "https://world.openbeautyfacts.org",
        }
    }

    pub fn source(self) -> SourceId {
        match self {
            Self::Food => SourceId::OpenFoodFacts,
            Self::Products => SourceId::OpenProductsFacts,
            Self::Beauty => SourceId::OpenBeautyFacts,
        }
    }
}

/// `GET /api/v2/product/{gtin13}.json?fields=…`. `None` when the key has no
/// GTIN-13 spelling (it does not start with 0).
pub fn request(db: Database, gtin: &Gtin14) -> Option<HttpRequest> {
    let gtin13 = gtin.gtin13()?;
    Some(HttpRequest::get(format!(
        "{}/api/v2/product/{gtin13}.json?fields={FIELDS}",
        db.origin()
    )))
}

#[derive(Deserialize)]
struct Body {
    status: Option<i64>,
    product: Option<Fields>,
}

#[derive(Deserialize)]
struct Fields {
    product_name: Option<String>,
    brands: Option<String>,
    quantity: Option<String>,
    categories_tags: Option<Vec<String>>,
}

/// The most specific English category: the last `en:` tag, as words.
fn category(tags: &[String]) -> Option<String> {
    let tag = tags
        .iter()
        .rev()
        .find_map(|t| t.strip_prefix("en:"))
        .or_else(|| {
            tags.last()
                .map(|t| t.split_once(':').map_or(t.as_str(), |(_, r)| r))
        })?;
    clean(Some(&tag.replace('-', " ")))
}

/// Parses an API v2 reply.
///
/// | Reply | Result |
/// |---|---|
/// | status 0 | `Err(Blocked)` (the browser could not read it) |
/// | 2xx or 404, body `status: 0` | `Ok`, `found: false` |
/// | 2xx, body `status: 1` with a product | `Ok`, `found: true` |
/// | 2xx, body that is not JSON | `Err(BadPayload)` |
/// | 429 | `Err(RateLimited)` |
/// | 401, 403 | `Err(Blocked)` |
/// | 404 without `status: 0` | `Err(NotFound)` |
/// | 5xx, 408 | `Err(Unavailable)` |
/// | other | `Err(BadPayload)` |
pub fn parse(
    db: Database,
    gtin: &Gtin14,
    _now: Timestamp,
    status: u16,
    headers: &Headers,
    body: &str,
) -> Result<SourceReply, SourceError> {
    let source = db.source();
    let reply = |found, product| SourceReply {
        source,
        found,
        product,
        offers: Vec::new(),
        attribution: attribution(source),
        notes: Vec::new(),
    };
    let decoded = serde_json::from_str::<Body>(body);
    if !is_success(status) {
        return match decoded {
            Ok(b) if status == 404 && b.status == Some(0) => Ok(reply(false, None)),
            _ => Err(classify_status(status, headers, false)),
        };
    }
    let b = decoded.map_err(|e| bad_json(&e))?;
    match (b.status, b.product) {
        (Some(1), Some(p)) => {
            let mut product = Product::bare(gtin.clone());
            let brand = clean(p.brands.as_deref().and_then(|b| b.split(',').next()));
            set_field(
                &mut product,
                ProductField::Name,
                clean(p.product_name.as_deref()),
                source,
            );
            set_field(&mut product, ProductField::Brand, brand, source);
            set_field(
                &mut product,
                ProductField::Size,
                clean(p.quantity.as_deref()),
                source,
            );
            set_field(
                &mut product,
                ProductField::Category,
                p.categories_tags.as_deref().and_then(category),
                source,
            );
            Ok(reply(true, Some(product)))
        }
        (Some(0), _) => Ok(reply(false, None)),
        _ => Err(SourceError::BadPayload(
            "reply has no status and product".to_owned(),
        )),
    }
}
