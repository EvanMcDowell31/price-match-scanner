//! The importer's checks (docs/PLAN.md 3.4). Each failure names the retailer,
//! the field and the reason; the importer collects all of them and prints
//! them together instead of stopping at the first.
//!
//! The checks on one research row are here; the ones that need the registry
//! and the overlay (competitor resolution, scopes, overlay rules) run while
//! [`crate::compile`] builds each policy, and report the same way.

use std::fmt;

use jiff::civil::Date;
use pms_core::RetailerId;

use crate::overlay::Overlay;
use crate::policy::{Holiday, Tri};
use crate::raw::{self, Holiday2026};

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

/// Records failures for one retailer.
pub(crate) struct Checker<'a> {
    retailer: &'a str,
    out: &'a mut Vec<Failure>,
}

impl<'a> Checker<'a> {
    pub fn new(retailer: &'a str, out: &'a mut Vec<Failure>) -> Self {
        Self { retailer, out }
    }

    pub fn fail(&mut self, field: &str, reason: impl Into<String>) {
        self.out.push(Failure::new(self.retailer, field, reason));
    }

    /// A real `YYYY-MM-DD` date.
    pub fn date(&mut self, field: &str, text: &str) -> Option<Date> {
        match parse_date(text) {
            Ok(date) => Some(date),
            Err(reason) => {
                self.fail(field, reason);
                None
            }
        }
    }

    /// Window days: 0–365.
    pub fn days(&mut self, field: &str, days: Option<i64>) -> Option<u16> {
        let days = days?;
        match u16::try_from(days) {
            Ok(d) if d <= 365 => Some(d),
            _ => {
                self.fail(field, format!("{days} days is outside 0–365"));
                None
            }
        }
    }

    /// A distance: 1–1000 miles.
    pub fn miles(&mut self, field: &str, miles: i64) -> Option<u16> {
        match u16::try_from(miles) {
            Ok(m) if (1..=1000).contains(&m) => Some(m),
            _ => {
                self.fail(field, format!("{miles} miles is outside 1–1000"));
                None
            }
        }
    }

    /// Basis points: 1–10000.
    pub fn basis_points(&mut self, field: &str, bp: i64) -> Option<u16> {
        match u16::try_from(bp) {
            Ok(b) if (1..=10_000).contains(&b) => Some(b),
            _ => {
                self.fail(field, format!("{bp} basis points is outside 1–10000"));
                None
            }
        }
    }

    /// An `https://` URL.
    pub fn https(&mut self, field: &str, url: &str) -> bool {
        let ok = https_host(url).is_some();
        if !ok {
            self.fail(field, format!("{url:?} is not an https:// URL"));
        }
        ok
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

/// The facts of one research row that passed their checks.
#[derive(Clone, Debug, Default)]
pub(crate) struct RowFacts {
    pub checked: Option<Date>,
    pub policy_updated: Option<Date>,
    pub holiday: Option<Holiday>,
    pub own_days: Option<u16>,
    pub competitor_days: Option<u16>,
}

/// The checks on one research row alone: its id, dates, URL, consistency,
/// windows and quote.
pub(crate) fn check_row(row: &raw::Retailer, today: Date, out: &mut Vec<Failure>) -> RowFacts {
    let mut c = Checker::new(&row.id, out);
    if RetailerId::new(&row.id).is_err() {
        c.fail(
            "id",
            format!(
                "{:?} is not lower-case words joined by single hyphens",
                row.id
            ),
        );
    }
    if row.name.trim().is_empty() {
        c.fail("name", "is empty");
    }

    let checked = c.date("checked", &row.checked);
    if let Some(d) = checked
        && d > today
    {
        c.fail("checked", format!("{d} is after the build date {today}"));
    }
    let policy_updated = row
        .policy_updated
        .as_deref()
        .and_then(|text| c.date("policyUpdated", text));
    if let (Some(updated), Some(checked)) = (policy_updated, checked)
        && updated > checked
    {
        c.fail(
            "policyUpdated",
            format!("{updated} is after checked {checked}"),
        );
    }
    let holiday = match &row.holiday2026 {
        Some(Holiday2026::Holiday(h)) => check_holiday(&mut c, h),
        Some(Holiday2026::Note(note)) => {
            if note.trim().is_empty() {
                c.fail("holiday2026", "the note is empty");
            }
            None
        }
        None => None,
    };
    if let Some(url) = &row.policy_url {
        c.https("policyUrl", url);
    }

    let list = row.online_competitors.as_deref();
    match row.matches_competitors {
        Some(false) => {
            if !list.is_some_and(<[_]>::is_empty) {
                c.fail(
                    "onlineCompetitors",
                    "must be [] when matchesCompetitors is false",
                );
            }
            if row.local_competitor_ads == Some(true) {
                c.fail(
                    "localCompetitorAds",
                    "can't be true when matchesCompetitors is false",
                );
            }
        }
        None if list.is_some() => c.fail(
            "onlineCompetitors",
            "must be null when matchesCompetitors is null",
        ),
        Some(true) if list.is_none() => c.fail(
            "onlineCompetitors",
            "must be a list when matchesCompetitors is true",
        ),
        _ => {}
    }
    for entry in list.unwrap_or_default() {
        if entry.name.trim().is_empty() {
            c.fail("onlineCompetitors", "an entry has an empty name");
        }
    }

    let own_days = c.days("ownPriceDropWindowDays", row.own_price_drop_window_days);
    let competitor_days = c.days(
        "competitorPriceDropWindowDays",
        row.competitor_price_drop_window_days,
    );

    let matches_anything = [
        row.matches_competitors,
        row.matches_own_online,
        row.in_store,
        row.online,
    ]
    .contains(&Some(true));
    if matches_anything && row.quote.as_deref().is_none_or(|q| q.trim().is_empty()) {
        c.fail("quote", "a retailer that matches anything needs a quote");
    }

    RowFacts {
        checked,
        policy_updated,
        holiday,
        own_days,
        competitor_days,
    }
}

fn check_holiday(c: &mut Checker<'_>, h: &raw::Holiday) -> Option<Holiday> {
    let start = c.date("holiday2026.purchaseStart", &h.purchase_start);
    let end = c.date("holiday2026.purchaseEnd", &h.purchase_end);
    let through = c.date("holiday2026.priceDropThrough", &h.price_drop_through);
    let claim_by = match &h.claim_by {
        Some(text) => Some(c.date("holiday2026.claimBy", text)?),
        None => None,
    };
    let (start, end, through) = (start?, end?, through?);
    let mut ok = true;
    if start > end {
        c.fail(
            "holiday2026",
            format!("purchaseStart {start} is after purchaseEnd {end}"),
        );
        ok = false;
    }
    if end > through {
        c.fail(
            "holiday2026",
            format!("purchaseEnd {end} is after priceDropThrough {through}"),
        );
        ok = false;
    }
    if let Some(claim) = claim_by
        && claim < end
    {
        c.fail(
            "holiday2026",
            format!("claimBy {claim} is before purchaseEnd {end}"),
        );
        ok = false;
    }
    ok.then_some(Holiday {
        purchase_start: start,
        purchase_end: end,
        price_drop_through: through,
        claim_by,
        competitors_included: Tri::from(h.competitors_included),
    })
}

/// One rule's pins, with the field that names the rule.
struct Pinned<'a> {
    field: String,
    pins: &'a [String],
    /// Whether the rule must have at least one pin.
    required: bool,
}

/// Checks that every overlay rule has pins and that every pin occurs, exactly
/// and case-sensitively, in one string value of the research row.
pub(crate) fn check_pins(row: &raw::Retailer, overlay: &Overlay, out: &mut Vec<Failure>) {
    let texts = row.texts();
    let mut c = Checker::new(&row.id, out);
    for rule in pinned_rules(overlay) {
        if rule.required && rule.pins.is_empty() {
            c.fail(&rule.field, "the rule has no pins");
        }
        for pin in rule.pins {
            if pin.trim().is_empty() {
                c.fail(&rule.field, "a pin is empty");
            } else if !texts.iter().any(|t| t.contains(pin.as_str())) {
                c.fail(
                    &rule.field,
                    format!("pin {pin:?} does not occur in the research row"),
                );
            }
        }
    }
}

fn pinned_rules(o: &Overlay) -> Vec<Pinned<'_>> {
    let mut rules = Vec::new();
    if let Some(s) = &o.scope {
        rules.push(Pinned {
            field: "scope".into(),
            pins: &s.pins,
            required: s.rule != crate::overlay::ScopeKind::Named,
        });
    }
    let simple: [(&str, Option<&[String]>); 11] = [
        ("status", o.status.as_ref().map(|r| r.pins.as_slice())),
        (
            "quote_source",
            o.quote_source.as_ref().map(|r| r.pins.as_slice()),
        ),
        ("identity", o.identity.as_ref().map(|r| r.pins.as_slice())),
        ("shipping", o.shipping.as_ref().map(|r| r.pins.as_slice())),
        ("beat", o.beat.as_ref().map(|r| r.pins.as_slice())),
        ("window", o.window.as_ref().map(|r| r.pins.as_slice())),
        (
            "exclude_deals",
            o.exclude_deals.as_ref().map(|r| r.pins.as_slice()),
        ),
        (
            "exclude_retailers",
            o.exclude_retailers.as_ref().map(|r| r.pins.as_slice()),
        ),
        ("local_ads", o.local_ads.as_ref().map(|r| r.pins.as_slice())),
        (
            "refuses_competitors",
            o.refuses_competitors.as_ref().map(|r| r.pins.as_slice()),
        ),
        (
            "competitor_window",
            o.competitor_window.as_ref().map(|r| r.pins.as_slice()),
        ),
    ];
    for (field, pins) in simple {
        if let Some(pins) = pins {
            rules.push(Pinned {
                field: field.into(),
                pins,
                required: true,
            });
        }
    }
    if let Some(ads) = &o.local_ads
        && let Some(proof) = &ads.proof
    {
        rules.push(Pinned {
            field: "local_ads.proof".into(),
            pins: &proof.pins,
            required: false,
        });
    }
    if let Some(site) = &o.own_site {
        rules.push(Pinned {
            field: "own_site".into(),
            pins: &site.pins,
            required: true,
        });
        if let Some(proof) = &site.proof {
            rules.push(Pinned {
                field: "own_site.proof".into(),
                pins: &proof.pins,
                required: false,
            });
        }
    }
    for (side, set) in [
        ("proof.in_store", &o.proof.in_store),
        ("proof.online", &o.proof.online),
    ] {
        if let Some(set) = set {
            rules.push(Pinned {
                field: side.into(),
                pins: &set.pins,
                required: true,
            });
        }
    }
    for tier in &o.member_tiers {
        rules.push(Pinned {
            field: format!("member_tiers[{}]", tier.name),
            pins: &tier.pins,
            required: true,
        });
    }
    for (i, blackout) in o.blackouts.iter().enumerate() {
        rules.push(Pinned {
            field: format!("blackouts[{i}]"),
            pins: &blackout.pins,
            required: true,
        });
    }
    for entry in &o.competitor {
        let field = competitor_field(&entry.matches.0);
        if let Some(proof) = &entry.proof {
            rules.push(Pinned {
                field: format!("{field}.proof"),
                pins: &proof.pins,
                required: false,
            });
        }
        rules.push(Pinned {
            field,
            pins: &entry.pins,
            required: true,
        });
    }
    rules
}

/// How failures name a `[[competitor]]` entry.
pub(crate) fn competitor_field(matches: &[String]) -> String {
    format!("competitor[{}]", matches.join(", "))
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
