//! The relay's error replies: a status, a JSON body `{code, message}` and,
//! for waits, `Retry-After` (docs/PLAN.md 6.2).

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

/// What went wrong upstream, one row of the plan's 6.2 table each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UpstreamError {
    /// The upstream answered 429.
    #[error("the upstream is rate limiting the relay")]
    RateLimited { retry_after: u64 },
    /// The relay's own budget for the upstream is used up, or the upstream
    /// says its allowance is.
    #[error("the relay's allowance for this upstream is used up")]
    Quota { retry_after: u64 },
    /// 401 or 403: the upstream refused the relay's key.
    #[error("the upstream refused the relay's key")]
    Auth,
    /// 5xx, the 8 s timeout, or a connect or TLS error.
    #[error("the upstream is unavailable")]
    Unavailable,
    /// A body that doesn't decode.
    #[error("the upstream's reply does not decode")]
    BadResponse,
    /// Any other 4xx.
    #[error("the upstream rejected the request")]
    Rejected,
}

impl UpstreamError {
    pub fn status(self) -> StatusCode {
        match self {
            Self::RateLimited { .. } | Self::Quota { .. } | Self::Unavailable => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            Self::Auth | Self::BadResponse | Self::Rejected => StatusCode::BAD_GATEWAY,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::RateLimited { .. } => "upstream_rate_limited",
            Self::Quota { .. } => "upstream_quota",
            Self::Auth => "upstream_auth",
            Self::Unavailable => "upstream_unavailable",
            Self::BadResponse => "upstream_bad_response",
            Self::Rejected => "upstream_rejected",
        }
    }

    pub fn retry_after(self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after } | Self::Quota { retry_after } => Some(retry_after),
            _ => None,
        }
    }
}

/// Every error reply.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    BadGtin(String),
    #[error("a device token is required: Authorization: Bearer <token>")]
    Unauthorized,
    #[error("this origin may not call the relay")]
    OriginNotAllowed,
    #[error("too many requests for this device token")]
    RateLimited { retry_after: u64 },
    #[error("no such endpoint")]
    NotFound,
    #[error("method not allowed: the relay answers GET")]
    MethodNotAllowed,
    #[error("this source is off on this relay")]
    SourceOff,
    #[error(transparent)]
    Upstream(#[from] UpstreamError),
}

impl ApiError {
    pub fn status(&self) -> StatusCode {
        match self {
            Self::BadGtin(_) => StatusCode::BAD_REQUEST,
            Self::Unauthorized => StatusCode::UNAUTHORIZED,
            Self::OriginNotAllowed => StatusCode::FORBIDDEN,
            Self::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::MethodNotAllowed => StatusCode::METHOD_NOT_ALLOWED,
            Self::SourceOff => StatusCode::SERVICE_UNAVAILABLE,
            Self::Upstream(e) => e.status(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::BadGtin(_) => "bad_gtin",
            Self::Unauthorized => "unauthorized",
            Self::OriginNotAllowed => "origin_not_allowed",
            Self::RateLimited { .. } => "rate_limited",
            Self::NotFound => "not_found",
            Self::MethodNotAllowed => "method_not_allowed",
            Self::SourceOff => "source_off",
            Self::Upstream(e) => e.code(),
        }
    }

    pub fn retry_after(&self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after } => Some(*retry_after),
            Self::Upstream(e) => e.retry_after(),
            _ => None,
        }
    }
}

/// The body of every error reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// The error's code, left on the response for the request log.
#[derive(Clone, Copy, Debug)]
pub struct ErrorCode(pub &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            code: self.code().to_owned(),
            message: self.to_string(),
        };
        let mut resp = (self.status(), Json(body)).into_response();
        let headers = resp.headers_mut();
        if let Some(secs) = self.retry_after() {
            headers.insert(header::RETRY_AFTER, HeaderValue::from(secs));
        }
        match self {
            Self::Unauthorized => {
                headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            }
            Self::MethodNotAllowed => {
                headers.insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
            }
            _ => {}
        }
        resp.extensions_mut().insert(ErrorCode(self.code()));
        resp
    }
}
