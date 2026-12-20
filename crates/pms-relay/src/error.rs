//! The relay's error replies: a status, a JSON body `{code, message}` and,
//! for waits, `Retry-After` (docs/PLAN.md 6.2).

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
pub use pms_sources::relay::ErrorBody;
use pms_sources::relay::code;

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
            Self::RateLimited { .. } => code::UPSTREAM_RATE_LIMITED,
            Self::Quota { .. } => code::UPSTREAM_QUOTA,
            Self::Auth => code::UPSTREAM_AUTH,
            Self::Unavailable => code::UPSTREAM_UNAVAILABLE,
            Self::BadResponse => code::UPSTREAM_BAD_RESPONSE,
            Self::Rejected => code::UPSTREAM_REJECTED,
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
            Self::BadGtin(_) => code::BAD_GTIN,
            Self::Unauthorized => code::UNAUTHORIZED,
            Self::OriginNotAllowed => code::ORIGIN_NOT_ALLOWED,
            Self::RateLimited { .. } => code::RATE_LIMITED,
            Self::NotFound => code::NOT_FOUND,
            Self::MethodNotAllowed => code::METHOD_NOT_ALLOWED,
            Self::SourceOff => code::SOURCE_OFF,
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
