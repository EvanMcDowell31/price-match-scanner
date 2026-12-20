//! Helpers the parsers share.

use jiff::{Timestamp, civil, tz::Offset};
use pms_core::{Gtin14, Product, ProductField, SourceId};

use crate::SourceError;

pub(crate) type Headers = [(String, String)];

/// Percent-encodes a query value: letters, digits and `-._~` stay.
pub(crate) fn enc(value: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const SET: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(value, SET).to_string()
}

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

/// The few HTML entities that turn up in merchant names (`Farm &amp; Home`).
pub(crate) fn decode_entities(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// 12 to 14 digits and nothing else: a barcode, not a model number. Inlined
/// until `pms_core::model::looks_like_upc` is merged.
pub(crate) fn looks_like_upc(s: &str) -> bool {
    (12..=14).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// A model number worth keeping: not empty, not the barcode in disguise.
pub(crate) fn usable_model(model: Option<&str>, gtin: &Gtin14) -> Option<String> {
    let m = clean(model)?;
    let same_code = m.bytes().all(|b| b.is_ascii_digit())
        && m.trim_start_matches('0') == gtin.as_str().trim_start_matches('0');
    (!looks_like_upc(&m) && !same_code).then_some(m)
}

pub(crate) fn ts_from_secs(s: i64) -> Option<Timestamp> {
    Timestamp::from_second(s).ok()
}

/// A Keepa time: minutes since 2011-01-01 00:00 UTC.
pub(crate) fn ts_from_keepa_minutes(m: i64) -> Option<Timestamp> {
    // 21 564 000 minutes from the Unix epoch to 2011-01-01.
    let unix_minutes = m.checked_add(21_564_000)?;
    ts_from_secs(unix_minutes.checked_mul(60)?)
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

/// A shipping line: "Free shipping", "$8.00 shipping", "US:::5.99 USD", "24.20".
/// `None` when it names another currency or isn't a price.
pub(crate) fn parse_shipping(text: &str, notes: &mut Vec<String>) -> Option<pms_core::Cents> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if t.to_ascii_lowercase().starts_with("free") {
        return Some(pms_core::Cents::ZERO);
    }
    let amount = if t.contains(':') {
        // "US:::5.99 USD" -> only US dollars.
        let last = t.rsplit(':').next()?.trim();
        let amount = last.strip_suffix("USD")?;
        if !t.starts_with("US:") {
            return None;
        }
        amount
    } else {
        t
    };
    let money = crate::decimal::parse_price_text(amount)?;
    if money.rounded {
        notes.push(format!("shipping rounded to cents: {t}"));
    }
    Some(money.cents)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keepa_time_zero_is_2011() {
        let ts = ts_from_keepa_minutes(0).unwrap();
        assert_eq!(ts.to_string(), "2011-01-01T00:00:00Z");
    }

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

    #[test]
    fn shipping_lines() {
        let mut n = Vec::new();
        assert_eq!(
            parse_shipping("Free Shipping", &mut n),
            Some(pms_core::Cents(0))
        );
        assert_eq!(
            parse_shipping("US:::5.99 USD", &mut n),
            Some(pms_core::Cents(599))
        );
        assert_eq!(parse_shipping("24.20", &mut n), Some(pms_core::Cents(2420)));
        assert_eq!(
            parse_shipping("$8.00 shipping", &mut n),
            Some(pms_core::Cents(800))
        );
        assert_eq!(
            parse_shipping("GB:Mainland UK:Standard:0.00 GBP", &mut n),
            None
        );
        assert_eq!(parse_shipping("", &mut n), None);
    }
}
