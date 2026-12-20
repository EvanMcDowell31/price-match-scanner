//! The HTTP surface (docs/PLAN.md 6.1): the router, its handlers and the
//! request log. Paths match `pms_sources::relay::request`.

use std::sync::Arc;

use axum::extract::{RawQuery, Request, State};
use axum::http::HeaderMap;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use pms_core::Gtin14;
use pms_core::gtin::{Lookup, classify, normalize};
use pms_sources::CacheStatus;
use pms_sources::relay::RelaySource;
use tokio::time::Instant;

use crate::cors;
use crate::error::{ApiError, ErrorCode};
use crate::service::Relay;
use crate::upstream;

pub const HEALTH_PATH: &str = "/v1/health";
pub const UPCITEMDB_PATH: &str = "/v1/upcitemdb/lookup";
pub const KEEPA_PATH: &str = "/v1/keepa/product";
pub const BESTBUY_PATH: &str = "/v1/bestbuy/product";

/// The relay's router, CORS and request log included.
pub fn router(relay: Arc<Relay>) -> Router {
    Router::new()
        .route(HEALTH_PATH, get(health))
        .route(UPCITEMDB_PATH, get(upcitemdb))
        .route(KEEPA_PATH, get(keepa))
        .route(BESTBUY_PATH, get(bestbuy))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(relay.clone(), cors::cors))
        .layer(middleware::from_fn(log_request))
        .with_state(relay)
}

async fn health(State(relay): State<Arc<Relay>>) -> Response {
    Json(relay.health()).into_response()
}

async fn not_found() -> Response {
    ApiError::NotFound.into_response()
}

async fn method_not_allowed() -> Response {
    ApiError::MethodNotAllowed.into_response()
}

async fn upcitemdb(
    State(relay): State<Arc<Relay>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    lookup(&relay, RelaySource::UpcItemDb, &headers, query.as_deref()).await
}

async fn keepa(
    State(relay): State<Arc<Relay>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    lookup(&relay, RelaySource::Keepa, &headers, query.as_deref()).await
}

async fn bestbuy(
    State(relay): State<Arc<Relay>>,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> Response {
    lookup(&relay, RelaySource::BestBuy, &headers, query.as_deref()).await
}

/// What the request log adds for a lookup. Never a token or a key.
#[derive(Clone, Debug, Default)]
struct Note {
    source: &'static str,
    device: Option<String>,
    cache: Option<CacheStatus>,
}

/// Auth, then the device's limits, then the GTIN, then the source.
async fn lookup(
    relay: &Relay,
    source: RelaySource,
    headers: &HeaderMap,
    query: Option<&str>,
) -> Response {
    let mut note = Note {
        source: upstream::name(source),
        ..Note::default()
    };
    let result = async {
        let device = relay.authenticate(headers)?;
        note.device = Some(device.label.clone());
        relay.admit(&device)?;
        let gtin = gtin_param(query)?;
        relay.lookup(source, &gtin).await
    }
    .await;
    let mut resp = match result {
        Ok(reply) => {
            note.cache = Some(reply.cache);
            Json(reply).into_response()
        }
        Err(e) => e.into_response(),
    };
    resp.extensions_mut().insert(note);
    resp
}

/// The `gtin` query parameter: 12, 13 or 14 digits with a good check digit,
/// of a kind the app looks up (not a coupon, a store's own code, a case pack
/// or a book).
pub fn gtin_param(query: Option<&str>) -> Result<Gtin14, ApiError> {
    let raw = query
        .unwrap_or_default()
        .split('&')
        .find_map(|pair| pair.strip_prefix("gtin="))
        .ok_or_else(|| {
            ApiError::BadGtin("add ?gtin= with the 12-, 13- or 14-digit code".to_owned())
        })?;
    let gtin = normalize(raw, None).map_err(|e| ApiError::BadGtin(e.to_string()))?;
    match classify(&gtin).lookup() {
        Lookup::Retail => Ok(gtin),
        Lookup::BookOnly => Err(ApiError::BadGtin(
            "books and periodicals are not looked up".to_owned(),
        )),
        Lookup::Refuse(why) => Err(ApiError::BadGtin(why.to_owned())),
    }
}

/// One INFO line per request: method, path (no query), status, time taken,
/// and for lookups the source, the device's label and the cache result.
async fn log_request(req: Request, next: Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let started = Instant::now();
    let resp = next.run(req).await;
    let ms = started.elapsed().as_millis();
    let note = resp.extensions().get::<Note>();
    let source = note.map_or("-", |n| n.source);
    let device = note.and_then(|n| n.device.as_deref()).unwrap_or("-");
    let cache = match note.and_then(|n| n.cache) {
        Some(CacheStatus::Hit) => "hit",
        Some(CacheStatus::Miss) => "miss",
        None => "-",
    };
    let code = resp.extensions().get::<ErrorCode>().map_or("-", |c| c.0);
    tracing::info!(
        %method,
        path,
        status = resp.status().as_u16(),
        ms,
        source,
        device,
        cache,
        code,
        "request"
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(q: &str) -> Result<String, &'static str> {
        gtin_param(Some(q))
            .map(|g| g.to_string())
            .map_err(|e| e.code())
    }

    #[test]
    fn gtin_parameter() {
        for ok in [
            "gtin=00009800895007",
            "gtin=0009800895007",
            "gtin=009800895007",
            "x=1&gtin=009800895007",
        ] {
            assert_eq!(code(ok), Ok("00009800895007".to_owned()), "{ok}");
        }
        for bad in [
            "",
            "gtin=",
            "upc=009800895007",
            "gtin=009800895008",
            "gtin=00980089500",
            "gtin=12345670",
            "gtin=0098008950070000",
            "gtin=00980089500x",
            "gtin=%30%30%39800895007",
            // A case pack, a coupon, a store's own code, a book.
            "gtin=10009800895004",
            "gtin=9812345678902",
            "gtin=0212345678909",
            "gtin=9780306406157",
        ] {
            assert_eq!(code(bad), Err("bad_gtin"), "{bad}");
        }
        assert!(gtin_param(None).is_err());
    }
}
