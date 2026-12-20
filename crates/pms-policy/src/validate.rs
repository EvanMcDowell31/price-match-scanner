//! The importer's checks (docs/PLAN.md 3.4). Each failure names the retailer,
//! the field and the reason; the importer collects all of them and prints
//! them together instead of stopping at the first.

use std::fmt;

use jiff::civil::Date;

/// One reason the importer refuses to build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The retailer id, or the file name for a file-level problem.
    pub retailer: String,
    /// The research key or overlay rule, `-` for the whole file.
    pub field: String,
    pub reason: String,
}

impl Failure {
    pub fn new(retailer: &str, field: &str, reason: impl Into<String>) -> Self {
        Self {
            retailer: retailer.to_owned(),
            field: field.to_owned(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.retailer, self.field, self.reason)
    }
}

/// Every failure of one import, printed together.
#[derive(Clone, Debug, Default, PartialEq, Eq, thiserror::Error)]
pub struct Failures(pub Vec<Failure>);

impl fmt::Display for Failures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let n = self.0.len();
        writeln!(
            f,
            "the policy table can't be built: {n} problem{}",
            if n == 1 { "" } else { "s" }
        )?;
        for failure in &self.0 {
            writeln!(f, "  {failure}")?;
        }
        Ok(())
    }
}

impl Failures {
    /// True when some failure's text contains every one of `parts`. For tests.
    pub fn mention(&self, parts: &[&str]) -> bool {
        self.0.iter().any(|failure| {
            let text = failure.to_string();
            parts.iter().all(|p| text.contains(p))
        })
    }
}

/// Parses a `YYYY-MM-DD` date that exists in the calendar.
///
/// # Errors
/// Why the text is not such a date.
pub fn parse_date(text: &str) -> Result<Date, String> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        });
    let parts = shaped
        .then(|| {
            let year = text.get(0..4)?.parse::<i16>().ok()?;
            let month = text.get(5..7)?.parse::<i8>().ok()?;
            let day = text.get(8..10)?.parse::<i8>().ok()?;
            Some((year, month, day))
        })
        .flatten();
    let Some((year, month, day)) = parts else {
        return Err(format!("{text:?} is not a YYYY-MM-DD date"));
    };
    Date::new(year, month, day).map_err(|_| format!("{text:?} is not a date in the calendar"))
}

/// The host of an `https://` URL, or `None` when the text isn't one: another
/// scheme, no host, or whitespace, a user name or a port in the host.
pub fn https_host(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let clean =
        !host.is_empty() && !url.chars().any(char::is_whitespace) && !host.contains(['@', ':']);
    clean.then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_strict() {
        assert_eq!(
            parse_date("2026-12-20").unwrap(),
            jiff::civil::date(2026, 12, 20)
        );
        for bad in [
            "2026-02-30",
            "2026-13-01",
            "20261220",
            "2026-12-2",
            "2026/12/20",
            " 2026-12-20",
            "",
        ] {
            assert!(parse_date(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn https_hosts() {
        assert_eq!(
            https_host("https://www.bestbuy.com/site/x?st={q}"),
            Some("www.bestbuy.com")
        );
        assert_eq!(https_host("https://x.com"), Some("x.com"));
        for bad in [
            "http://x.com/",
            "https:///x",
            "https://a b.com/",
            "https://x.com:8443/",
            "https://u@x.com/",
            "ftp://x.com",
        ] {
            assert_eq!(https_host(bad), None, "{bad}");
        }
    }
}
