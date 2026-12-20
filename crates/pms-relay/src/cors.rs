//! CORS (docs/PLAN.md 6.1): exactly the configured origins. Any other
//! `Origin` gets 403 `origin_not_allowed`; a request with no `Origin` (curl,
//! a host's health check) may reach only `/v1/health`. CORS can't tell the
//! sites on one Pages origin apart, so the device token is the real gate.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::ApiError;
use crate::routes::HEALTH_PATH;
use crate::service::Relay;

/// How long a browser may reuse a preflight answer, in seconds.
pub const MAX_AGE: &str = "600";

fn vary_origin(resp: &mut Response) {
    resp.headers_mut()
        .append(header::VARY, HeaderValue::from_static("origin"));
}

fn refuse() -> Response {
    let mut resp = ApiError::OriginNotAllowed.into_response();
    vary_origin(&mut resp);
    resp
}

pub async fn cors(State(relay): State<Arc<Relay>>, req: Request, next: Next) -> Response {
    let Some(origin) = req.headers().get(header::ORIGIN).cloned() else {
        if req.uri().path() != HEALTH_PATH {
            return refuse();
        }
        let mut resp = next.run(req).await;
        vary_origin(&mut resp);
        return resp;
    };
    if !origin.to_str().is_ok_and(|o| relay.allows_origin(o)) {
        return refuse();
    }
    let preflight = req.method() == Method::OPTIONS
        && req
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
    let mut resp = if preflight {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        let h = resp.headers_mut();
        h.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET"),
        );
        h.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("authorization"),
        );
        h.insert(
            header::ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static(MAX_AGE),
        );
        resp
    } else {
        let mut resp = next.run(req).await;
        // Lets the app read how long to wait after a 429 or 503.
        resp.headers_mut().insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("retry-after"),
        );
        resp
    };
    resp.headers_mut()
        .insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    vary_origin(&mut resp);
    resp
}
