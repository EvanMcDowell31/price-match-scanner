//! `.ics` reminders: one all-day event per purchase window, on its close date,
//! with an alarm at 09:00 two days before.
//!
//! Pure text: no I/O, no clock. The caller passes the `DTSTAMP` instant.

use std::fmt::Write as _;

/// The suffix the writer appends to every [`Reminder::uid`].
const UID_DOMAIN: &str = "price-match-scanner";
/// Longest physical line, in octets, not counting the CRLF.
const MAX_LINE: usize = 75;

/// One all-day reminder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    /// Unique per purchase and window kind, e.g. "p42-own-price-drop".
    /// ASCII letters, digits and '-' only; the writer appends "@price-match-scanner".
    pub uid: String,
    /// The window's close date; the all-day event falls on it.
    pub date: jiff::civil::Date,
    pub summary: String,
    /// Plain text, may hold newlines. The caller puts the policy quote and URL here.
    pub description: String,
    pub url: Option<String>,
}

/// Why a calendar could not be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IcsError {
    #[error("reminder uid {0:?} must be non-empty ASCII letters, digits and '-'")]
    BadUid(String),
    #[error("reminder url {0:?} must start with https:// and hold no control character")]
    BadUrl(String),
    #[error("reminder date {0} has no following day")]
    DateOutOfRange(jiff::civil::Date),
}

/// Writes a `VCALENDAR` with one `VEVENT` per reminder, in the order given.
/// Every line ends CRLF. `stamp` becomes each event's `DTSTAMP`.
///
/// # Errors
/// [`IcsError`] for a bad uid or URL, or a date with no next day.
pub fn calendar(reminders: &[Reminder], stamp: jiff::Timestamp) -> Result<String, IcsError> {
    let dtstamp = stamp.strftime("%Y%m%dT%H%M%SZ").to_string();
    let mut out = String::new();
    for line in [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//price-match-scanner//EN",
        "CALSCALE:GREGORIAN",
        "METHOD:PUBLISH",
    ] {
        push_line(&mut out, line);
    }
    for r in reminders {
        event(&mut out, r, &dtstamp)?;
    }
    push_line(&mut out, "END:VCALENDAR");
    Ok(out)
}

fn event(out: &mut String, r: &Reminder, dtstamp: &str) -> Result<(), IcsError> {
    if r.uid.is_empty() || !r.uid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(IcsError::BadUid(r.uid.clone()));
    }
    if let Some(url) = &r.url
        && (!url.starts_with("https://") || url.chars().any(char::is_control))
    {
        return Err(IcsError::BadUrl(url.clone()));
    }
    let next = r
        .date
        .tomorrow()
        .map_err(|_| IcsError::DateOutOfRange(r.date))?;
    let summary = escape(&r.summary);

    push_line(out, "BEGIN:VEVENT");
    push_line(out, &format!("UID:{}@{UID_DOMAIN}", r.uid));
    push_line(out, &format!("DTSTAMP:{dtstamp}"));
    push_line(
        out,
        &format!("DTSTART;VALUE=DATE:{}", r.date.strftime("%Y%m%d")),
    );
    push_line(
        out,
        &format!("DTEND;VALUE=DATE:{}", next.strftime("%Y%m%d")),
    );
    push_line(out, &format!("SUMMARY:{summary}"));
    push_line(out, &format!("DESCRIPTION:{}", escape(&r.description)));
    if let Some(url) = &r.url {
        push_line(out, &format!("URL:{url}"));
    }
    push_line(out, "TRANSP:TRANSPARENT");
    push_line(out, "BEGIN:VALARM");
    push_line(out, "ACTION:DISPLAY");
    push_line(out, &format!("DESCRIPTION:{summary}"));
    // 09:00 two days before an all-day event that starts at 00:00.
    push_line(out, "TRIGGER:-PT39H");
    push_line(out, "END:VALARM");
    push_line(out, "END:VEVENT");
    Ok(())
}

/// Folds one logical line and ends it with CRLF.
fn push_line(out: &mut String, line: &str) {
    fold_into(out, line);
}

/// RFC 5545 3.3.11 TEXT escaping. LF and CRLF become `\n`; every other control
/// character is dropped.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// RFC 5545 3.1 folding of one logical line (no CR or LF in it). Physical
/// lines hold at most 75 octets, a continuation's leading space included, and
/// are never split inside a UTF-8 sequence. Every line, the last too, ends CRLF.
fn fold_into(out: &mut String, line: &str) {
    let mut width = 0;
    for c in line.chars() {
        let n = c.len_utf8();
        if width + n > MAX_LINE {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += n;
    }
    // Writing to a String cannot fail.
    let _ = write!(out, "\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;
    use proptest::prelude::*;

    fn stamp() -> jiff::Timestamp {
        "2026-12-20T15:04:05Z".parse().expect("valid timestamp")
    }

    fn reminder(uid: &str) -> Reminder {
        Reminder {
            uid: uid.into(),
            date: date(2026, 12, 31),
            summary: "Ask for the price drop".into(),
            description: "Policy: 14 days.".into(),
            url: None,
        }
    }

    fn unfold(s: &str) -> String {
        s.replace("\r\n ", "")
    }

    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\\' {
                match it.next() {
                    Some('n') => out.push('\n'),
                    Some(o) => out.push(o),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    const GOLDEN: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
PRODID:-//price-match-scanner//EN\r\n\
CALSCALE:GREGORIAN\r\n\
METHOD:PUBLISH\r\n\
BEGIN:VEVENT\r\n\
UID:p42-own-price-drop@price-match-scanner\r\n\
DTSTAMP:20261220T150405Z\r\n\
DTSTART;VALUE=DATE:20261231\r\n\
DTEND;VALUE=DATE:20270101\r\n\
SUMMARY:Price drop window closes\r\n\
DESCRIPTION:Policy: \"14 days\"\\, ask at the desk.\\nSee the link.\r\n\
URL:https://example.com/policy\r\n\
TRANSP:TRANSPARENT\r\n\
BEGIN:VALARM\r\n\
ACTION:DISPLAY\r\n\
DESCRIPTION:Price drop window closes\r\n\
TRIGGER:-PT39H\r\n\
END:VALARM\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:p42-return@price-match-scanner\r\n\
DTSTAMP:20261220T150405Z\r\n\
DTSTART;VALUE=DATE:20270115\r\n\
DTEND;VALUE=DATE:20270116\r\n\
SUMMARY:Return window closes\r\n\
DESCRIPTION:Keep the receipt\\; bring the box.\r\n\
TRANSP:TRANSPARENT\r\n\
BEGIN:VALARM\r\n\
ACTION:DISPLAY\r\n\
DESCRIPTION:Return window closes\r\n\
TRIGGER:-PT39H\r\n\
END:VALARM\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn ics_golden() {
        let rs = [
            Reminder {
                uid: "p42-own-price-drop".into(),
                date: date(2026, 12, 31),
                summary: "Price drop window closes".into(),
                description: "Policy: \"14 days\", ask at the desk.\nSee the link.".into(),
                url: Some("https://example.com/policy".into()),
            },
            Reminder {
                uid: "p42-return".into(),
                date: date(2027, 1, 15),
                summary: "Return window closes".into(),
                description: "Keep the receipt; bring the box.".into(),
                url: None,
            },
        ];
        assert_eq!(calendar(&rs, stamp()).expect("writes"), GOLDEN);
    }

    #[test]
    fn empty_calendar_has_no_events() {
        let s = calendar(&[], stamp()).expect("writes");
        assert!(s.starts_with("BEGIN:VCALENDAR\r\n"));
        assert!(s.ends_with("END:VCALENDAR\r\n"));
        assert!(!s.contains("VEVENT"));
        assert!(icalendar::parser::read_calendar(&s).is_ok());
    }

    #[test]
    fn ics_folding_75() {
        let unit = "Price-match é日本😀 ends,soon;";
        let summary: String = unit.repeat(20);
        assert!(summary.chars().count() > 300);
        let mut r = reminder("p1-fold");
        r.summary = summary.clone();
        let s = calendar(&[r], stamp()).expect("writes");

        for line in s.split("\r\n") {
            assert!(line.len() <= 75, "line of {} octets: {line:?}", line.len());
            if line.starts_with(' ') {
                assert!(!line.starts_with("  "), "{line:?}");
            }
        }
        // Every physical line is valid UTF-8 on its own: the split is at char
        // boundaries, so re-checking the raw bytes of each line must succeed.
        for line in s.as_bytes().split(|&b| b == b'\n') {
            assert!(std::str::from_utf8(line).is_ok());
        }
        assert!(s.contains("\r\n "), "the long line must have been folded");
        let logical = unfold(&s);
        assert!(logical.contains(&format!("SUMMARY:{}\r\n", escape(&summary))));
    }

    #[test]
    fn ics_escaping() {
        assert_eq!(escape("a\\b;c,d\ne"), "a\\\\b\\;c\\,d\\ne");
        assert_eq!(escape("a\r\nb"), "a\\nb");
        assert_eq!(escape("a\rb\tc\u{7}d"), "abcd");
    }

    #[test]
    fn ics_parses() {
        let mut r = reminder("p42-own-price-drop");
        r.summary = "Drop; or, back\\slash 日本".into();
        r.description = "Line one, \"quoted\".\nLine two; https://example.com/x".into();
        r.url = Some("https://example.com/x".into());
        let s = calendar(std::slice::from_ref(&r), stamp()).expect("writes");

        let cal = icalendar::parser::read_calendar(&s).expect("parses");
        let ev = cal
            .components
            .iter()
            .find(|c| c.name == "VEVENT")
            .expect("one event");
        let text = |name: &str| {
            ev.find_prop(name)
                .expect("property present")
                .val
                .clone()
                .unescape_text()
                .as_str()
                .to_owned()
        };
        assert_eq!(text("UID"), "p42-own-price-drop@price-match-scanner");
        assert_eq!(text("DTSTART"), "20261231");
        assert_eq!(text("SUMMARY"), r.summary);
        assert_eq!(text("DESCRIPTION"), r.description);
        assert_eq!(text("URL"), "https://example.com/x");
    }

    #[test]
    fn bad_uids_are_refused() {
        for uid in ["", "has space", "line\nbreak", "ünï", "a@b", "a_b"] {
            assert_eq!(
                calendar(&[reminder(uid)], stamp()),
                Err(IcsError::BadUid(uid.into())),
                "{uid:?}"
            );
        }
        assert!(calendar(&[reminder("Ab-9")], stamp()).is_ok());
    }

    #[test]
    fn bad_urls_are_refused() {
        for url in [
            "http://example.com/",
            "https://example.com/\nX:y",
            "ftp://x",
            "",
        ] {
            let mut r = reminder("p1");
            r.url = Some(url.into());
            assert_eq!(
                calendar(&[r], stamp()),
                Err(IcsError::BadUrl(url.into())),
                "{url:?}"
            );
        }
    }

    #[test]
    fn last_day_has_no_next() {
        let mut r = reminder("p1");
        r.date = jiff::civil::Date::MAX;
        assert!(matches!(
            calendar(&[r], stamp()),
            Err(IcsError::DateOutOfRange(_))
        ));
    }

    proptest! {
        #[test]
        fn fold_then_unfold_is_identity(s in "[^\\r\\n]{0,400}") {
            let mut out = String::new();
            fold_into(&mut out, &s);
            prop_assert!(out.ends_with("\r\n"));
            for line in out.split("\r\n") {
                prop_assert!(line.len() <= 75);
            }
            let body = out.strip_suffix("\r\n").unwrap_or(&out);
            prop_assert_eq!(unfold(body), s);
        }

        #[test]
        fn unescape_inverts_escape(s in ".{0,200}") {
            let expected: String = s
                .chars()
                .filter(|&c| c == '\n' || !c.is_control())
                .collect();
            prop_assert_eq!(unescape(&escape(&s)), expected);
        }
    }
}
