//! The browser's request to the relay (docs/PLAN.md 6.1). It carries the
//! device's relay token, never a provider key: those stay in the relay's secrets.

use pms_core::{Gtin14, SourceId};
use serde::{Deserialize, Serialize};

use crate::common::{Headers, bad_json, classify_status, is_success};
use crate::{HttpRequest, RelayReply, SourceError, SourceReply};

/// `GET /v1/health`.
pub const HEALTH_PATH: &str = "/v1/health";

/// The `code` of every error body the relay sends (docs/PLAN.md 6.2). The
/// relay builds its replies from these and [`parse`] reads them, so the two
/// sides name each failure the same way.
pub mod code {
    /// 400: the `gtin` is missing, malformed or of a kind that isn't looked up.
    pub const BAD_GTIN: &str = "bad_gtin";
    /// 401: no token, or one the relay doesn't know.
    pub const UNAUTHORIZED: &str = "unauthorized";
    /// 403: the browser's origin isn't on the relay's list.
    pub const ORIGIN_NOT_ALLOWED: &str = "origin_not_allowed";
    /// 429 with `Retry-After`: this device's own limit.
    pub const RATE_LIMITED: &str = "rate_limited";
    /// 404: no such endpoint.
    pub const NOT_FOUND: &str = "not_found";
    /// 405: the relay answers GET.
    pub const METHOD_NOT_ALLOWED: &str = "method_not_allowed";
    /// 503: the source is switched off on this relay.
    pub const SOURCE_OFF: &str = "source_off";
    /// 503 with `Retry-After`: the upstream answered 429.
    pub const UPSTREAM_RATE_LIMITED: &str = "upstream_rate_limited";
    /// 503 with `Retry-After`: the relay's allowance for the upstream is used up.
    pub const UPSTREAM_QUOTA: &str = "upstream_quota";
    /// 502: the upstream refused the relay's key.
    pub const UPSTREAM_AUTH: &str = "upstream_auth";
    /// 503: the upstream is down, too slow or unreachable.
    pub const UPSTREAM_UNAVAILABLE: &str = "upstream_unavailable";
    /// 502: the upstream's body doesn't decode.
    pub const UPSTREAM_BAD_RESPONSE: &str = "upstream_bad_response";
    /// 502: any other 4xx from the upstream.
    pub const UPSTREAM_REJECTED: &str = "upstream_rejected";
}

/// The body of every error reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// The sources the relay serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelaySource {
    UpcItemDb,
    Keepa,
    BestBuy,
}

impl RelaySource {
    pub fn source(self) -> SourceId {
        match self {
            Self::UpcItemDb => SourceId::UpcItemDb,
            Self::Keepa => SourceId::Keepa,
            Self::BestBuy => SourceId::BestBuy,
        }
    }

    /// The endpoint's path, with no query.
    pub fn path(self) -> &'static str {
        match self {
            Self::UpcItemDb => "/v1/upcitemdb/lookup",
            Self::Keepa => "/v1/keepa/product",
            Self::BestBuy => "/v1/bestbuy/product",
        }
    }
}

/// `GET {relay}/v1/<source>/…?gtin=<14>` with `Authorization: Bearer <token>`.
pub fn request(relay_origin: &str, token: &str, source: RelaySource, gtin: &Gtin14) -> HttpRequest {
    let mut req = HttpRequest::get(format!(
        "{}{}?gtin={}",
        relay_origin.trim_end_matches('/'),
        source.path(),
        gtin
    ));
    req.headers = vec![("Authorization".to_owned(), format!("Bearer {token}"))];
    req
}

/// `GET {relay}/v1/health`: no token, nothing to read but the relay's state.
pub fn health_request(relay_origin: &str) -> HttpRequest {
    HttpRequest::get(format!(
        "{}{HEALTH_PATH}",
        relay_origin.trim_end_matches('/')
    ))
}

/// Whether a source is switched on in the relay's config.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceState {
    On,
    Off,
}

/// The relay's `GET /v1/health` reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Health {
    pub version: String,
    pub sources: HealthSources,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthSources {
    pub upcitemdb: SourceState,
    pub keepa: SourceState,
    pub bestbuy: SourceState,
}

impl Health {
    pub fn state(&self, source: RelaySource) -> SourceState {
        match source {
            RelaySource::UpcItemDb => self.sources.upcitemdb,
            RelaySource::Keepa => self.sources.keepa,
            RelaySource::BestBuy => self.sources.bestbuy,
        }
    }
}

/// Reads the relay's reply to a lookup. A 200 is a [`RelayReply`]; an error
/// is mapped by its `code` (docs/PLAN.md 6.2, A7), with `Retry-After` for
/// waits. Status 0 (the browser couldn't read the reply) is `Blocked`.
pub fn parse(
    source: RelaySource,
    status: u16,
    headers: &[(String, String)],
    body: &str,
) -> Result<SourceReply, SourceError> {
    if is_success(status) {
        let reply: RelayReply = serde_json::from_str(body).map_err(|e| bad_json(&e))?;
        if reply.source != source.source() {
            return Err(SourceError::BadPayload(format!(
                "the relay answered for {:?}, not {:?}",
                reply.source,
                source.source()
            )));
        }
        return Ok(reply.into_reply());
    }
    Err(error(status, headers, body))
}

/// Reads the relay's reply to the health check.
pub fn parse_health(
    status: u16,
    headers: &[(String, String)],
    body: &str,
) -> Result<Health, SourceError> {
    if is_success(status) {
        return serde_json::from_str(body).map_err(|e| bad_json(&e));
    }
    Err(error(status, headers, body))
}

/// The class of a non-2xx reply: its `code` when the body has one we know,
/// else its status, as the other parsers do. The token is a key, so a bare
/// 401 or 403 is `AuthFailed`.
fn error(status: u16, headers: &Headers, body: &str) -> SourceError {
    let by_status = || classify_status(status, headers, true);
    if status == 0 {
        return SourceError::Blocked;
    }
    let Ok(err) = serde_json::from_str::<ErrorBody>(body) else {
        return by_status();
    };
    match err.code.as_str() {
        code::RATE_LIMITED | code::UPSTREAM_RATE_LIMITED => SourceError::RateLimited {
            retry_after: crate::common::header(headers, "retry-after")
                .and_then(|v| v.trim().parse().ok()),
        },
        code::UPSTREAM_QUOTA => SourceError::QuotaExhausted,
        code::UNAUTHORIZED => SourceError::AuthFailed,
        code::UPSTREAM_AUTH
        | code::UPSTREAM_UNAVAILABLE
        | code::UPSTREAM_REJECTED
        | code::SOURCE_OFF => SourceError::Unavailable,
        code::UPSTREAM_BAD_RESPONSE | code::BAD_GTIN => {
            SourceError::BadPayload(format!("relay {}: {}", err.code, err.message))
        }
        code::ORIGIN_NOT_ALLOWED => SourceError::Blocked,
        _ => by_status(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CacheStatus;
    use jiff::Timestamp;

    fn gtin() -> Gtin14 {
        Gtin14::parse("00009800895007").unwrap()
    }

    fn found_body(source: SourceId) -> String {
        let reply = RelayReply {
            source,
            fetched_at: Timestamp::UNIX_EPOCH,
            cache: CacheStatus::Miss,
            found: false,
            product: None,
            offers: Vec::new(),
            attribution: "ignored".to_owned(),
            notes: Vec::new(),
        };
        serde_json::to_string(&reply).unwrap()
    }

    fn body(code: &str) -> String {
        serde_json::to_string(&ErrorBody {
            code: code.to_owned(),
            message: "words".to_owned(),
        })
        .unwrap()
    }

    /// Status, headers, body and the class they must give.
    type Row = (u16, Vec<(String, String)>, String, SourceError);

    fn retry(secs: &str) -> Vec<(String, String)> {
        vec![("Retry-After".to_owned(), secs.to_owned())]
    }

    #[test]
    fn request_carries_the_token_and_no_key() {
        let req = request(
            "https://relay.example.net/",
            "tok",
            RelaySource::Keepa,
            &gtin(),
        );
        assert_eq!(
            req.url,
            "https://relay.example.net/v1/keepa/product?gtin=00009800895007"
        );
        assert_eq!(
            req.headers,
            [("Authorization".to_owned(), "Bearer tok".to_owned())]
        );
        let health = health_request("https://relay.example.net/");
        assert_eq!(health.url, "https://relay.example.net/v1/health");
        assert!(health.headers.is_empty());
    }

    #[test]
    fn the_relays_replies_by_class() {
        use SourceError as E;
        let rl = |retry_after| E::RateLimited { retry_after };
        let bad = |code: &str| E::BadPayload(format!("relay {code}: words"));
        // (status, headers, body, expected)
        let rows: Vec<Row> = vec![
            (429, retry("30"), body(code::RATE_LIMITED), rl(Some(30))),
            (429, vec![], body(code::RATE_LIMITED), rl(None)),
            (
                503,
                retry("60"),
                body(code::UPSTREAM_RATE_LIMITED),
                rl(Some(60)),
            ),
            (
                503,
                retry("900"),
                body(code::UPSTREAM_QUOTA),
                E::QuotaExhausted,
            ),
            (401, vec![], body(code::UNAUTHORIZED), E::AuthFailed),
            (502, vec![], body(code::UPSTREAM_AUTH), E::Unavailable),
            (
                503,
                vec![],
                body(code::UPSTREAM_UNAVAILABLE),
                E::Unavailable,
            ),
            (502, vec![], body(code::UPSTREAM_REJECTED), E::Unavailable),
            (503, vec![], body(code::SOURCE_OFF), E::Unavailable),
            (
                502,
                vec![],
                body(code::UPSTREAM_BAD_RESPONSE),
                bad(code::UPSTREAM_BAD_RESPONSE),
            ),
            (400, vec![], body(code::BAD_GTIN), bad(code::BAD_GTIN)),
            (403, vec![], body(code::ORIGIN_NOT_ALLOWED), E::Blocked),
            (0, vec![], String::new(), E::Blocked),
            // No code we know: by status.
            (404, vec![], body(code::NOT_FOUND), E::NotFound),
            (
                405,
                vec![],
                body(code::METHOD_NOT_ALLOWED),
                E::BadPayload("unexpected HTTP status 405".to_owned()),
            ),
            (503, vec![], body("something_new"), E::Unavailable),
            (429, retry("7"), body("something_new"), rl(Some(7))),
            (
                502,
                vec![],
                "<html>bad gateway</html>".to_owned(),
                E::Unavailable,
            ),
            (401, vec![], String::new(), E::AuthFailed),
        ];
        for (status, headers, text, want) in rows {
            assert_eq!(
                parse(RelaySource::Keepa, status, &headers, &text).unwrap_err(),
                want,
                "{status} {text}"
            );
            assert_eq!(
                parse_health(status, &headers, &text).unwrap_err(),
                want,
                "health {status} {text}"
            );
        }
    }

    #[test]
    fn a_good_reply_is_read_and_a_wrong_one_is_not() {
        let ok = parse(RelaySource::Keepa, 200, &[], &found_body(SourceId::Keepa)).unwrap();
        assert_eq!(ok.source, SourceId::Keepa);
        assert!(!ok.found);
        assert_eq!(ok.attribution, "Data by Keepa");
        // Another source's reply, or a body that isn't one.
        for text in [
            found_body(SourceId::BestBuy),
            "nope".to_owned(),
            "{}".to_owned(),
        ] {
            assert!(matches!(
                parse(RelaySource::Keepa, 200, &[], &text),
                Err(SourceError::BadPayload(_))
            ));
        }
    }

    #[test]
    fn health_is_read() {
        let health = parse_health(
            200,
            &[],
            r#"{"version":"0.1.0","sources":{"upcitemdb":"on","keepa":"off","bestbuy":"on"}}"#,
        )
        .unwrap();
        assert_eq!(health.version, "0.1.0");
        assert_eq!(health.state(RelaySource::UpcItemDb), SourceState::On);
        assert_eq!(health.state(RelaySource::Keepa), SourceState::Off);
        assert!(matches!(
            parse_health(200, &[], "{}"),
            Err(SourceError::BadPayload(_))
        ));
    }
}
