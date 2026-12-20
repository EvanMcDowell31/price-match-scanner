//! Helpers the parsers share.

use jiff::{Timestamp, civil, tz::Offset};
use pms_core::{Product, ProductField, SourceId};

use crate::SourceError;

pub(crate) type Headers = [(String, String)];

/// First header called `name`, ignoring case.
pub(crate) fn header<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub(crate) fn is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

/// The class for a status that is not 2xx. `keyed` sources answer 401 and 403
/// when the key is refused; keyless ones are refusing us.
pub(crate) fn classify_status(status: u16, headers: &Headers, keyed: bool) -> SourceError {
    match status {
        0 => SourceError::Blocked,
        429 => SourceError::RateLimited {
            retry_after: header(headers, "retry-after").and_then(|v| v.trim().parse().ok()),
        },
        401 | 403 if keyed => SourceError::AuthFailed,
        401 | 403 => SourceError::Blocked,
        404 => SourceError::NotFound,
        408 | 500..=599 => SourceError::Unavailable,
        other => SourceError::BadPayload(format!("unexpected HTTP status {other}")),
    }
}

pub(crate) fn bad_json(e: &serde_json::Error) -> SourceError {
    SourceError::BadPayload(format!("body does not decode: {e}"))
}

/// Trims, and gives `None` for empty text.
pub(crate) fn clean(s: Option<&str>) -> Option<String> {
    s.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// A day, as noon UTC, so no US time zone moves it to another date.
pub(crate) fn ts_from_date(s: &str) -> Option<Timestamp> {
    let date: civil::Date = s.trim().parse().ok()?;
    Offset::UTC.to_timestamp(date.at(12, 0, 0, 0)).ok()
}

/// A zoned time (`...Z`), a time with no zone (read as UTC), or a bare date.
pub(crate) fn ts_lenient(s: &str) -> Option<Timestamp> {
    let s = s.trim();
    if s.len() == 10 {
        return ts_from_date(s);
    }
    if let Ok(ts) = s.parse::<Timestamp>() {
        return Some(ts);
    }
    if let Ok(dt) = s.parse::<civil::DateTime>() {
        return Offset::UTC.to_timestamp(dt).ok();
    }
    ts_from_date(s)
}

/// Sets a product field and records which source gave it. Empty text is skipped.
pub(crate) fn set_field(
    product: &mut Product,
    field: ProductField,
    value: Option<String>,
    source: SourceId,
) {
    let Some(value) = value else { return };
    let slot = match field {
        ProductField::Name => &mut product.name,
        ProductField::Brand => &mut product.brand,
        ProductField::Model => &mut product.model,
        ProductField::Size => &mut product.size,
        ProductField::Color => &mut product.color,
        ProductField::Category => &mut product.category,
    };
    *slot = Some(value);
    product.field_sources.push((field, source));
}

/// The host of a web address or a bare domain, lower case, without `www.`.
/// `None` when the text is not a domain (UPCitemdb sometimes puts a company
/// name in `domain`).
pub(crate) fn domain_of(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .unwrap_or(t);
    let host = t.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let ok = host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    ok.then(|| host.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_times() {
        assert_eq!(
            ts_from_date("2026-09-15").unwrap().to_string(),
            "2026-09-15T12:00:00Z"
        );
        assert_eq!(
            ts_lenient("2026-12-19T09:30:00").unwrap().to_string(),
            "2026-12-19T09:30:00Z"
        );
        assert_eq!(
            ts_lenient("2026-12-19T09:30:00-06:00").unwrap().to_string(),
            "2026-12-19T15:30:00Z"
        );
        assert!(ts_lenient("soon").is_none());
    }

    #[test]
    fn domains() {
        assert_eq!(domain_of("Walgreens.com").as_deref(), Some("walgreens.com"));
        assert_eq!(
            domain_of("https://www.safeway.com/stores/1").as_deref(),
            Some("safeway.com")
        );
        assert_eq!(domain_of("Groupon"), None);
        assert_eq!(domain_of("LEGO Brand Retail, Inc."), None);
    }
}
