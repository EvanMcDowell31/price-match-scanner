//! Price-adjustment windows after a purchase (docs/PLAN.md 4.2), and the
//! calendar reminder for each.
//!
//! Every end is inclusive: a window of N days from day D closes on D + N, and
//! the card says "by <date>" (docs/PLAN.md 3.6). The notes are composed here
//! and never say "lowest" or "guaranteed"; the policy's quote and URL travel
//! verbatim in their own fields.

use jiff::Span;
use jiff::civil::Date;
use pms_core::RetailerId;
use serde::{Deserialize, Serialize};

use crate::ics::Reminder;
use crate::policy::{Credit, MemberTier, Policy, Tri, WindowKind, WindowStart};

/// A purchase, as far as its windows need it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Purchase {
    pub date: Date,
    /// The day the item arrived, for windows counted from receipt or delivery.
    pub received: Option<Date>,
    /// The shopper's member tier at the store, by the policy's name for it.
    pub member_tier: Option<String>,
}

/// What a window lets the shopper ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Adjustment {
    /// The store's own price drops after the purchase.
    OwnPriceDrop,
    /// A store sale starts soon after the purchase (Menards).
    SaleStart,
    /// A competitor's price drops after the purchase.
    CompetitorPriceDrop,
}

impl Adjustment {
    /// The kind in reminder uids: "own-price-drop", "sale-start",
    /// "competitor-price-drop".
    pub fn slug(self) -> &'static str {
        match self {
            Adjustment::OwnPriceDrop => "own-price-drop",
            Adjustment::SaleStart => "sale-start",
            Adjustment::CompetitorPriceDrop => "competitor-price-drop",
        }
    }
}

/// Which term set the close date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseBasis {
    /// The policy's standard number of days.
    Standard,
    /// The shopper's member tier's days.
    MemberTier,
    /// The holiday window, which ends later than the standard one.
    Holiday,
}

/// One window after a purchase.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub kind: Adjustment,
    pub store: RetailerId,
    pub store_name: String,
    /// The day the days count from.
    pub opens: Date,
    /// The last day, inclusive. `None`: the policy states no length, or its
    /// pages disagree on it (the notes say how).
    pub closes: Option<Date>,
    pub basis: CloseBasis,
    /// How the store pays an own-price adjustment.
    pub credit: Credit,
    /// Plain-English notes for the card and the reminder.
    pub notes: Vec<String>,
    /// The policy's quote, verbatim.
    pub quote: Option<String>,
    /// Where the quote comes from when it isn't `url`.
    pub quote_source: Option<String>,
    /// The policy page.
    pub url: Option<String>,
}

/// The windows `policy` gives `purchase`: the store's own window first
/// (price drop, or Menards' sale start), then the competitor window.
/// A window of 0 days is no window; one the policy doesn't state comes back
/// with no close date. A competitor window with a note on it comes back with
/// the note, and with no close date when it has no days (Best Buy).
pub fn windows(policy: &Policy, purchase: &Purchase) -> Vec<Window> {
    [
        own_window(policy, purchase),
        competitor_window(policy, purchase),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl Window {
    /// The reminder's title: "Last day to ask Best Buy for a price adjustment".
    pub fn summary(&self) -> String {
        let store = &self.store_name;
        match self.kind {
            Adjustment::OwnPriceDrop => format!("Last day to ask {store} for a price adjustment"),
            Adjustment::SaleStart => {
                format!("Last day a {store} sale can start for a price adjustment")
            }
            Adjustment::CompetitorPriceDrop => {
                format!("Last day to ask {store} to match a competitor's lower price")
            }
        }
    }

    /// An all-day reminder on the close date, with uid
    /// `<purchase_id>-<kind>` (the writer adds `@price-match-scanner`). The
    /// description holds the notes, then the quote and the policy page.
    /// `None` when the window has no close date.
    pub fn reminder(&self, purchase_id: &str) -> Option<Reminder> {
        let date = self.closes?;
        let mut lines = vec![format!("{} is {date}.", self.summary())];
        lines.extend(self.notes.iter().cloned());
        if let Some(quote) = &self.quote {
            lines.push(String::new());
            lines.push(format!("\u{201c}{quote}\u{201d}"));
            if let Some(source) = &self.quote_source {
                lines.push(format!("Quoted from {source}"));
            }
        }
        if let Some(url) = &self.url {
            lines.push(url.clone());
        }
        Some(Reminder {
            uid: format!("{purchase_id}-{}", self.kind.slug()),
            date,
            summary: self.summary(),
            description: lines.join("\n"),
            url: self.url.clone().filter(|u| u.starts_with("https://")),
        })
    }
}

/// The store's own window, if it has one.
fn own_window(p: &Policy, purchase: &Purchase) -> Option<Window> {
    let store = &p.name;
    let mut notes = Vec::new();
    let tier: Option<&MemberTier> = purchase
        .member_tier
        .as_deref()
        .and_then(|name| p.member_tiers.iter().find(|t| t.name == name));
    let tier_days = tier.and_then(|t| t.own_window_days);
    let days = tier_days.or(p.own_window.days);
    let opens = match (p.own_window.starts_from, purchase.received) {
        (WindowStart::Purchase, _) => purchase.date,
        (WindowStart::Receipt | WindowStart::Delivery, Some(received)) => received,
        (WindowStart::Receipt | WindowStart::Delivery, None) => {
            notes.push(
                "The days count from the day you receive the item; until you enter that day, they count from the purchase."
                    .to_owned(),
            );
            purchase.date
        }
    };
    let kind = match p.own_window.kind {
        WindowKind::AfterPurchase => Adjustment::OwnPriceDrop,
        WindowKind::SaleStartsWithin => Adjustment::SaleStart,
    };
    let standard = days.filter(|&d| d > 0).and_then(|d| add_days(opens, d));
    let holiday = match kind {
        Adjustment::OwnPriceDrop => holiday_close(p, purchase.date),
        Adjustment::SaleStart | Adjustment::CompetitorPriceDrop => None,
    };
    let standard_basis = if tier_days.is_some() {
        CloseBasis::MemberTier
    } else {
        CloseBasis::Standard
    };
    let (closes, basis) = match (standard, holiday) {
        (Some(s), Some(h)) if h > s => (Some(h), CloseBasis::Holiday),
        (Some(s), _) => (Some(s), standard_basis),
        (None, Some(h)) => (Some(h), CloseBasis::Holiday),
        (None, None) if days == Some(0) => return None,
        (None, None) => (None, standard_basis),
    };
    match (closes, basis) {
        (None, _) => notes.push(format!(
            "The policy doesn't state how long {store} adjusts prices after a purchase."
        )),
        (Some(_), CloseBasis::Holiday) => notes.extend(holiday_notes(p)),
        (Some(_), CloseBasis::MemberTier) => {
            if let (Some(t), Some(d)) = (tier, tier_days) {
                notes.push(format!("{d} days for {} members.", t.name));
            }
        }
        (Some(_), CloseBasis::Standard) => {}
    }
    if kind == Adjustment::SaleStart
        && let Some(d) = days.filter(|&d| d > 0)
    {
        notes.push(format!(
            "A {store} sale that starts within {d} days after the purchase qualifies."
        ));
    }
    if p.own_window.credit == Credit::StoreCredit {
        notes.push(format!(
            "{store} pays the difference as store credit, not a refund."
        ));
    }
    Some(window(p, kind, opens, closes, basis, notes))
}

/// The competitor window, if the policy has one of at least a day or a note
/// on it. The holiday stretches it only when the holiday covers competitors.
fn competitor_window(p: &Policy, purchase: &Purchase) -> Option<Window> {
    let note = p.competitor_window_note.clone();
    let Some(days) = p.competitor_window_days.filter(|&d| d > 0) else {
        // No days, but a note on them (Best Buy's pages disagree): the
        // window shows with the note and no close date.
        let mut w = window(
            p,
            Adjustment::CompetitorPriceDrop,
            purchase.date,
            None,
            CloseBasis::Standard,
            vec![note?],
        );
        w.credit = Credit::Unstated;
        return Some(w);
    };
    let standard = add_days(purchase.date, days)?;
    let holiday = p
        .holiday
        .filter(|h| h.competitors_included == Tri::Yes)
        .and_then(|_| holiday_close(p, purchase.date));
    let mut notes = vec![format!(
        "If a competitor's price drops within {days} days after the purchase, {} matches it.",
        p.name
    )];
    let (closes, basis) = match holiday {
        Some(h) if h > standard => {
            notes.extend(holiday_notes(p));
            (h, CloseBasis::Holiday)
        }
        _ => (standard, CloseBasis::Standard),
    };
    notes.extend(note);
    let mut w = window(
        p,
        Adjustment::CompetitorPriceDrop,
        purchase.date,
        Some(closes),
        basis,
        notes,
    );
    w.credit = Credit::Unstated;
    Some(w)
}

fn window(
    p: &Policy,
    kind: Adjustment,
    opens: Date,
    closes: Option<Date>,
    basis: CloseBasis,
    notes: Vec<String>,
) -> Window {
    Window {
        kind,
        store: p.id.clone(),
        store_name: p.name.clone(),
        opens,
        closes,
        basis,
        credit: p.own_window.credit,
        notes,
        quote: p.quote.clone(),
        quote_source: p.quote_source.clone(),
        url: p.policy_url.clone(),
    }
}

/// The holiday close for a purchase on `date`: `claim_by`, or
/// `price_drop_through` when no claim deadline is published.
fn holiday_close(p: &Policy, date: Date) -> Option<Date> {
    p.holiday
        .filter(|h| h.purchase_start <= date && date <= h.purchase_end)
        .map(|h| h.claim_by.unwrap_or(h.price_drop_through))
}

fn holiday_notes(p: &Policy) -> Vec<String> {
    let Some(h) = p.holiday else {
        return Vec::new();
    };
    let mut notes = vec![format!(
        "Bought between {} and {}, so the holiday terms apply: price drops through {} count.",
        h.purchase_start, h.purchase_end, h.price_drop_through
    )];
    if h.claim_by.is_none() {
        notes.push(format!(
            "No claim deadline is published; claim by {} to be safe.",
            h.price_drop_through
        ));
    }
    notes
}

fn add_days(date: Date, days: u16) -> Option<Date> {
    date.checked_add(Span::new().days(i64::from(days))).ok()
}
