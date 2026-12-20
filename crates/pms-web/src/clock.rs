//! Today: the browser's local calendar date, as a `jiff` civil date.
//!
//! In builds with the `test-clock` feature, and only there,
//! `?today=YYYY-MM-DD` in the page's URL overrides it, for window tests
//! (docs/PLAN.md A4). Such builds also mark `<html data-today="…">` with the
//! date in use (see `app.rs`), so a test can check the override took.

use jiff::civil::Date;

/// Today's date where the browser is. With the `test-clock` feature, the
/// page URL's `?today=` wins when it holds a valid date.
pub fn today() -> Date {
    #[cfg(all(feature = "test-clock", target_arch = "wasm32"))]
    if let Some(date) = web_sys::window()
        .and_then(|window| window.location().search().ok())
        .and_then(|search| today_from_query(&search))
    {
        return date;
    }
    system_today()
}

/// The calendar date in the browser's own time zone, from JavaScript's
/// `Date`: jiff here has no time zone database.
#[cfg(target_arch = "wasm32")]
fn system_today() -> Date {
    let now = js_sys::Date::new_0();
    local_date(now.get_full_year(), now.get_month(), now.get_date()).unwrap_or_else(utc_today)
}

/// Native builds have no browser: the UTC date.
#[cfg(not(target_arch = "wasm32"))]
fn system_today() -> Date {
    utc_today()
}

fn utc_today() -> Date {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .date()
}

/// The date JavaScript's `Date` getters describe: `getFullYear()`,
/// `getMonth()` (counted from 0) and `getDate()`. `None` if they name no
/// date.
pub fn local_date(year: u32, month0: u32, day: u32) -> Option<Date> {
    let year = i16::try_from(year).ok()?;
    let month = i8::try_from(month0.checked_add(1)?).ok()?;
    let day = i8::try_from(day).ok()?;
    Date::new(year, month, day).ok()
}

/// The date that `today=YYYY-MM-DD` names in a URL query (`location.search`,
/// with or without its `?`): the first `today` parameter, in exactly that
/// form, and a real date. Only test-clock builds use it.
#[cfg(any(test, feature = "test-clock"))]
pub fn today_from_query(query: &str) -> Option<Date> {
    let query = query.strip_prefix('?').unwrap_or(query);
    let value = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("today="))?;
    let bytes = value.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, &b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let year = value.get(..4)?.parse().ok()?;
    let month = value.get(5..7)?.parse().ok()?;
    let day = value.get(8..)?.parse().ok()?;
    Date::new(year, month, day).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn javascript_dates() {
        assert_eq!(local_date(2026, 11, 20), Some(date(2026, 12, 20)));
        assert_eq!(local_date(2026, 0, 1), Some(date(2026, 1, 1)));
        assert_eq!(local_date(2028, 1, 29), Some(date(2028, 2, 29)));
        assert_eq!(local_date(2026, 1, 29), None);
        assert_eq!(local_date(2026, 12, 1), None);
        assert_eq!(local_date(2026, 0, 0), None);
        assert_eq!(local_date(40_000, 0, 1), None);
        assert_eq!(local_date(2026, u32::MAX, 1), None);
    }

    #[test]
    fn today_is_a_plausible_date() {
        let today = today();
        assert!(today.year() >= 2026, "{today}");
    }

    #[test]
    fn the_test_clock_reads_today_from_the_query() {
        assert_eq!(
            today_from_query("?today=2026-12-20"),
            Some(date(2026, 12, 20))
        );
        assert_eq!(
            today_from_query("today=2027-01-31"),
            Some(date(2027, 1, 31))
        );
        assert_eq!(
            today_from_query("?x=1&today=2028-02-29&y"),
            Some(date(2028, 2, 29))
        );
        // The first wins.
        assert_eq!(
            today_from_query("?today=2026-03-01&today=2025-01-01"),
            Some(date(2026, 3, 1))
        );
    }

    #[test]
    fn the_test_clock_refuses_anything_else() {
        for query in [
            "",
            "?",
            "?today=",
            "?today",
            "?Today=2026-12-20",
            "?xtoday=2026-12-20",
            "?today=2026-1-5",
            "?today=20261220",
            "?today=2026/12/20",
            "?today=2026-12-20T00:00",
            "?today=+2026-12-20",
            "?today=2026-12-2a",
            "?today=2026%2D12%2D20",
            "?today=2026-02-30",
            "?today=2026-13-01",
            "?today=2026-00-10",
            "?today=2027-02-29",
            "?today=२०२६-१२-२०",
        ] {
            assert_eq!(today_from_query(query), None, "{query:?}");
        }
    }
}
