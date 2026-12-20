//! Prices as text to `Cents`, never through a float (docs/PLAN.md 5, "Money").

use pms_core::Cents;
use serde_json::value::RawValue;

/// A parsed price. `rounded` is set when the text had more than two decimals
/// and the extra digits were not all zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Money {
    pub cents: Cents,
    pub rounded: bool,
}

/// Parses plain decimal digits: `1299.99`, `1,299`, `.5`. More than two
/// decimals round half up.
fn parse_decimal(token: &str) -> Option<Money> {
    let (int_part, frac_part) = match token.split_once('.') {
        Some((i, f)) => (i, f),
        None => (token, ""),
    };
    if frac_part.contains(',') {
        return None;
    }
    let int_digits: String = int_part.chars().filter(|c| *c != ',').collect();
    if (int_digits.is_empty() && frac_part.is_empty())
        || !int_digits.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let mut cents: i64 = 0;
    for b in int_digits.bytes() {
        cents = cents.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
    }
    cents = cents.checked_mul(100)?;
    let frac = frac_part.as_bytes();
    let digit = |i: usize| frac.get(i).map_or(0, |b| i64::from(b - b'0'));
    cents = cents.checked_add(digit(0) * 10 + digit(1))?;
    let rounded = frac.iter().skip(2).any(|b| *b != b'0');
    if digit(2) >= 5 {
        cents = cents.checked_add(1)?;
    }
    Some(Money {
        cents: Cents(cents),
        rounded,
    })
}

/// Reads the first price in free text such as `$1,299.99`, `$399.99 now` or
/// `From $12`. Refuses text with a second number after the first (ranges,
/// "$5 + $3 shipping") and per-month instalments.
pub(crate) fn parse_price_text(text: &str) -> Option<Money> {
    let t = text.trim();
    if t.contains("/mo") {
        return None;
    }
    let bytes = t.as_bytes();
    let start = (0..bytes.len()).find(|&i| {
        bytes[i].is_ascii_digit()
            || (bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
    })?;
    if start > 0 && bytes[start - 1] == b'-' {
        return None;
    }
    let rest = &t[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.'))
        .unwrap_or(rest.len());
    if rest[end..].bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    parse_decimal(rest[..end].trim_end_matches(['.', ',']))
}

/// Reads a JSON price, a number or a string holding one, from its text as sent.
pub(crate) fn parse_json_price(raw: Option<&RawValue>) -> Option<Money> {
    let text = raw?.get().trim();
    if let Some(inner) = text.strip_prefix('"') {
        let s: String = serde_json::from_str(&format!("\"{inner}")).ok()?;
        return parse_price_text(&s);
    }
    if text.bytes().any(|b| matches!(b, b'e' | b'E' | b'-' | b'+')) {
        return None;
    }
    parse_decimal(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cents(s: &str) -> Option<(i64, bool)> {
        parse_price_text(s).map(|m| (m.cents.0, m.rounded))
    }

    #[test]
    fn plan_examples() {
        assert_eq!(cents("$1,299.99"), Some((129_999, false)));
        assert_eq!(cents("1299.9"), Some((129_990, false)));
        assert_eq!(cents("1,299"), Some((129_900, false)));
        assert_eq!(cents("$399.99 now"), Some((39_999, false)));
        assert_eq!(cents(".5"), Some((50, false)));
        assert_eq!(cents("0"), Some((0, false)));
    }

    #[test]
    fn more_than_two_decimals_round_half_up_and_flag() {
        assert_eq!(cents("1.005"), Some((101, true)));
        assert_eq!(cents("1.004"), Some((100, true)));
        assert_eq!(cents("1.0049999"), Some((100, true)));
        assert_eq!(cents("2.999"), Some((300, true)));
        // Trailing zeros are not extra precision.
        assert_eq!(cents("7.490"), Some((749, false)));
        assert_eq!(cents("7.4900"), Some((749, false)));
    }

    #[test]
    fn refuses_what_is_not_one_price() {
        for bad in [
            "",
            "free",
            "$",
            "$10 - $20",
            "$5 + $3 shipping",
            "$50/mo",
            "-5.00",
            "1.2.3",
            "99999999999999999999.00",
        ] {
            assert_eq!(cents(bad), None, "{bad}");
        }
    }

    #[test]
    fn json_numbers_are_read_as_text() {
        let num = |s: &str| {
            let raw: Box<RawValue> = serde_json::from_str(s).unwrap();
            parse_json_price(Some(&raw)).map(|m| (m.cents.0, m.rounded))
        };
        assert_eq!(num("7.49"), Some((749, false)));
        assert_eq!(num("249"), Some((24_900, false)));
        assert_eq!(num("0.1"), Some((10, false)));
        assert_eq!(num("19.999"), Some((2000, true)));
        assert_eq!(num("\"$12.50\""), Some((1250, false)));
        assert_eq!(num("\"\""), None);
        assert_eq!(num("null"), None);
        assert_eq!(num("1e3"), None);
        assert_eq!(num("-4.5"), None);
        assert_eq!(num("true"), None);
    }
}
