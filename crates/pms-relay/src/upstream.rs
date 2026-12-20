//! From a source's request and reply to the relay's answer: the request
//! builders and parsers are `pms_sources`'; this module points the request at
//! the configured base and sorts failures into the rows of docs/PLAN.md 6.2.

use pms_core::Gtin14;
use pms_sources::relay::RelaySource;
use pms_sources::{HttpRequest, SourceError, SourceReply, bestbuy, keepa, upcitemdb};

use crate::config::{Config, UpcItemDbMode, Upstreams};
use crate::error::UpstreamError;
use crate::limits::{QUOTA_FALLBACK, retry_secs};
use crate::outbound;

/// `Retry-After` for an upstream 429 that doesn't say how long.
pub const DEFAULT_RETRY_AFTER: u64 = 60;

/// The source's path segment, as in `/v1/<name>/…` and the logs.
pub fn name(source: RelaySource) -> &'static str {
    match source {
        RelaySource::UpcItemDb => "upcitemdb",
        RelaySource::Keepa => "keepa",
        RelaySource::BestBuy => "bestbuy",
    }
}

/// The fixed origin each source's builder writes.
pub fn origin(source: RelaySource) -> &'static str {
    match source {
        RelaySource::UpcItemDb => upcitemdb::ORIGIN,
        RelaySource::Keepa => keepa::ORIGIN,
        RelaySource::BestBuy => bestbuy::ORIGIN,
    }
}

fn base(upstreams: &Upstreams, source: RelaySource) -> &str {
    match source {
        RelaySource::UpcItemDb => &upstreams.upcitemdb,
        RelaySource::Keepa => &upstreams.keepa,
        RelaySource::BestBuy => &upstreams.bestbuy,
    }
}

/// Whether the source is configured: UPCitemdb in trial mode, the others
/// with a key.
pub fn is_on(config: &Config, source: RelaySource) -> bool {
    match source {
        RelaySource::UpcItemDb => config.upcitemdb == UpcItemDbMode::Trial,
        RelaySource::Keepa => config.keepa_key.is_some(),
        RelaySource::BestBuy => config.bestbuy_key.is_some(),
    }
}

/// Why no request was built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRequest {
    /// The source is off (no key, or UPCitemdb off).
    Off,
    /// The GTIN has no 12- or 13-digit spelling.
    NoSpelling,
}

/// The source's request, built by its `pms_sources` builder (so with the
/// real origin in the URL).
pub fn build(
    config: &Config,
    source: RelaySource,
    gtin: &Gtin14,
) -> Result<HttpRequest, NoRequest> {
    if !is_on(config, source) {
        return Err(NoRequest::Off);
    }
    let req = match source {
        RelaySource::UpcItemDb => upcitemdb::trial_request(gtin),
        RelaySource::Keepa => config
            .keepa_key
            .as_ref()
            .and_then(|k| keepa::request(k.expose(), gtin)),
        RelaySource::BestBuy => config
            .bestbuy_key
            .as_ref()
            .and_then(|k| bestbuy::request(k.expose(), gtin)),
    };
    req.ok_or(NoRequest::NoSpelling)
}

/// Points a built request at the configured base instead of the source's
/// origin. `None` when the URL isn't the builder's, or the result is not on
/// the outbound allowlist.
pub fn rebase(
    mut req: HttpRequest,
    upstreams: &Upstreams,
    source: RelaySource,
) -> Option<HttpRequest> {
    let rest = req.url.strip_prefix(origin(source))?;
    if !(rest.is_empty() || rest.starts_with(['/', '?'])) {
        return None;
    }
    let url = format!("{}{rest}", base(upstreams, source));
    if !outbound::allowed(&url) {
        return None;
    }
    req.url = url;
    Some(req)
}

/// The source's parser.
pub fn parse(
    source: RelaySource,
    gtin: &Gtin14,
    now: jiff::Timestamp,
    status: u16,
    headers: &[(String, String)],
    body: &str,
) -> Result<SourceReply, SourceError> {
    match source {
        RelaySource::UpcItemDb => upcitemdb::parse(gtin, now, status, headers, body),
        RelaySource::Keepa => keepa::parse(gtin, now, status, headers, body),
        RelaySource::BestBuy => bestbuy::parse(gtin, now, status, headers, body),
    }
}

/// The 6.2 row for a parser's error on a reply with HTTP `status`. A quota
/// gets [`QUOTA_FALLBACK`] here; the caller puts in the reset time when it
/// knows it.
pub fn classify(status: u16, err: &SourceError) -> UpstreamError {
    match err {
        SourceError::RateLimited { retry_after } => UpstreamError::RateLimited {
            retry_after: retry_after.map_or(DEFAULT_RETRY_AFTER, u64::from).max(1),
        },
        SourceError::QuotaExhausted => UpstreamError::Quota {
            retry_after: retry_secs(QUOTA_FALLBACK),
        },
        SourceError::AuthFailed => UpstreamError::Auth,
        SourceError::Unavailable | SourceError::Blocked => UpstreamError::Unavailable,
        // The sources' "nothing found" is a 2xx shape; a bare 404 is a
        // rejected request.
        SourceError::NotFound => UpstreamError::Rejected,
        SourceError::BadPayload(_) if (400..500).contains(&status) => UpstreamError::Rejected,
        SourceError::BadPayload(_) => UpstreamError::BadResponse,
    }
}

/// The 6.2 row for a request that got no reply.
pub fn classify_transport(err: outbound::TransportError) -> UpstreamError {
    match err {
        outbound::TransportError::TooLarge | outbound::TransportError::Encoded => {
            UpstreamError::BadResponse
        }
        outbound::TransportError::NotAllowed
        | outbound::TransportError::Timeout
        | outbound::TransportError::Connect
        | outbound::TransportError::Failed => UpstreamError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bad(s: &str) -> SourceError {
        SourceError::BadPayload(s.to_owned())
    }

    #[test]
    fn the_6_2_table() {
        use UpstreamError::*;
        let rows: Vec<(u16, SourceError, UpstreamError)> = vec![
            (
                429,
                SourceError::RateLimited { retry_after: None },
                RateLimited { retry_after: 60 },
            ),
            (
                429,
                SourceError::RateLimited {
                    retry_after: Some(13),
                },
                RateLimited { retry_after: 13 },
            ),
            (
                429,
                SourceError::RateLimited {
                    retry_after: Some(0),
                },
                RateLimited { retry_after: 1 },
            ),
            (
                429,
                SourceError::QuotaExhausted,
                Quota { retry_after: 3600 },
            ),
            (401, SourceError::AuthFailed, Auth),
            (403, SourceError::AuthFailed, Auth),
            (500, SourceError::Unavailable, Unavailable),
            (0, SourceError::Blocked, Unavailable),
            (200, bad("body does not decode"), BadResponse),
            (302, bad("unexpected HTTP status 302"), BadResponse),
            (400, bad("unexpected HTTP status 400"), Rejected),
            (418, bad("unexpected HTTP status 418"), Rejected),
            (404, SourceError::NotFound, Rejected),
        ];
        for (status, err, want) in rows {
            assert_eq!(classify(status, &err), want, "{status} {err:?}");
        }
        for (err, want) in [
            (outbound::TransportError::Timeout, Unavailable),
            (outbound::TransportError::Connect, Unavailable),
            (outbound::TransportError::Failed, Unavailable),
            (outbound::TransportError::NotAllowed, Unavailable),
            (outbound::TransportError::TooLarge, BadResponse),
            (outbound::TransportError::Encoded, BadResponse),
        ] {
            assert_eq!(classify_transport(err), want);
        }
    }

    #[test]
    fn codes_and_statuses() {
        use UpstreamError::*;
        for (e, status, code) in [
            (RateLimited { retry_after: 1 }, 503, "upstream_rate_limited"),
            (Quota { retry_after: 1 }, 503, "upstream_quota"),
            (Auth, 502, "upstream_auth"),
            (Unavailable, 503, "upstream_unavailable"),
            (BadResponse, 502, "upstream_bad_response"),
            (Rejected, 502, "upstream_rejected"),
        ] {
            assert_eq!(e.status().as_u16(), status);
            assert_eq!(e.code(), code);
        }
    }
}
