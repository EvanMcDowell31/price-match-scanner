//! Purchase windows and their reminders (docs/PLAN.md 4.2 and 4.3). Every end
//! is inclusive: N days from day D close on D + N.

use jiff::civil::{Date, date};
use jiff::{Span, Timestamp};
use pms_core::RetailerId;
use pms_policy::ics::calendar;
use pms_policy::{Adjustment, CloseBasis, Policy, Purchase, Window, table, windows};

fn policy(id: &str) -> &'static Policy {
    table().policy(&RetailerId::new(id).unwrap()).unwrap()
}

/// Bought and received on `day`, no member tier.
fn bought(day: Date) -> Purchase {
    Purchase {
        date: day,
        received: Some(day),
        member_tier: None,
    }
}

fn find(store: &str, purchase: &Purchase, kind: Adjustment) -> Window {
    windows(policy(store), purchase)
        .into_iter()
        .find(|w| w.kind == kind)
        .unwrap_or_else(|| panic!("{store} has no {kind:?} window"))
}

fn own(store: &str, purchase: &Purchase) -> Window {
    find(store, purchase, Adjustment::OwnPriceDrop)
}

#[test]
fn win_bestbuy_holiday_2026_11_15() {
    let w = own("best-buy", &bought(date(2026, 11, 15)));
    assert_eq!(w.closes, Some(date(2027, 1, 15)));
    assert_eq!(w.basis, CloseBasis::Holiday);
    assert!(
        !w.notes.iter().any(|n| n.contains("No claim deadline")),
        "Best Buy publishes one: {:?}",
        w.notes
    );
}

#[test]
fn win_bestbuy_2026_10_29() {
    let w = own("best-buy", &bought(date(2026, 10, 29)));
    assert_eq!(w.closes, Some(date(2026, 11, 13)));
    assert_eq!(w.basis, CloseBasis::Standard);
}

#[test]
fn win_bestbuy_2027_01_05() {
    let w = own("best-buy", &bought(date(2027, 1, 5)));
    assert_eq!(w.closes, Some(date(2027, 1, 20)));
    assert_eq!(w.basis, CloseBasis::Standard);
}

#[test]
fn win_bestbuy_plus_2026_12_28() {
    let mut purchase = bought(date(2026, 12, 28));
    purchase.member_tier = Some("My Best Buy Plus or Total".into());
    let w = own("best-buy", &purchase);
    // 60 days beats the holiday's 2027-01-15.
    assert_eq!(w.closes, Some(date(2027, 2, 26)));
    assert_eq!(w.basis, CloseBasis::MemberTier);
    assert!(
        w.notes.iter().any(|n| n.contains("60 days")),
        "{:?}",
        w.notes
    );
}

#[test]
fn bestbuy_counts_from_the_day_received() {
    let purchase = Purchase {
        date: date(2027, 1, 2),
        received: Some(date(2027, 1, 5)),
        member_tier: None,
    };
    let w = own("best-buy", &purchase);
    assert_eq!(w.opens, date(2027, 1, 5));
    assert_eq!(w.closes, Some(date(2027, 1, 20)));
    // Not received yet: the purchase date stands in, and a note says so.
    let purchase = Purchase {
        received: None,
        ..purchase
    };
    let w = own("best-buy", &purchase);
    assert_eq!(w.opens, date(2027, 1, 2));
    assert_eq!(w.closes, Some(date(2027, 1, 17)));
    assert!(
        w.notes.iter().any(|n| n.contains("receive the item")),
        "{:?}",
        w.notes
    );
}

/// Changed by T24F: there was no competitor window. Best Buy's pages
/// disagree on it (0 days, at the time of sale, or the return period), so it
/// shows with a note, no close date and no reminder.
#[test]
fn bestbuy_competitor_window_is_a_note() {
    let all = windows(policy("best-buy"), &bought(date(2026, 12, 1)));
    assert_eq!(all.len(), 2, "{all:#?}");
    assert_eq!(all[0].kind, Adjustment::OwnPriceDrop);
    let w = &all[1];
    assert_eq!(w.kind, Adjustment::CompetitorPriceDrop);
    assert_eq!(w.closes, None);
    assert!(w.reminder("p1").is_none());
    assert_eq!(w.notes.len(), 1, "{:?}", w.notes);
    for part in ["only at the time of sale", "during the return period"] {
        assert!(w.notes[0].contains(part), "{part}: {:?}", w.notes);
    }
}

#[test]
fn win_target_2026_11_01() {
    let w = own("target", &bought(date(2026, 11, 1)));
    assert_eq!(w.closes, Some(date(2026, 12, 24)));
    assert_eq!(w.basis, CloseBasis::Holiday);
    assert!(
        w.notes
            .iter()
            .any(|n| n == "No claim deadline is published; claim by 2026-12-24 to be safe."),
        "{:?}",
        w.notes
    );
}

#[test]
fn win_target_2026_12_24() {
    let w = own("target", &bought(date(2026, 12, 24)));
    assert_eq!(w.closes, Some(date(2027, 1, 7)));
    assert_eq!(w.basis, CloseBasis::Standard);
}

#[test]
fn win_target_2026_12_25() {
    let w = own("target", &bought(date(2026, 12, 25)));
    assert_eq!(w.closes, Some(date(2027, 1, 8)));
    assert_eq!(w.basis, CloseBasis::Standard);
}

#[test]
fn window_ends_are_inclusive() {
    let day = date(2026, 12, 25);
    let w = own("target", &bought(day));
    assert_eq!(w.opens, day);
    assert_eq!(w.closes, day.checked_add(Span::new().days(14)).ok());
}

#[test]
fn win_homedepot_2026_12_01() {
    let purchase = bought(date(2026, 12, 1));
    assert_eq!(
        own("home-depot", &purchase).closes,
        Some(date(2026, 12, 31))
    );
    let competitor = find("home-depot", &purchase, Adjustment::CompetitorPriceDrop);
    assert_eq!(competitor.closes, Some(date(2026, 12, 31)));
    assert_eq!(competitor.opens, date(2026, 12, 1));
}

#[test]
fn win_menards_2026_12_01() {
    let w = find("menards", &bought(date(2026, 12, 1)), Adjustment::SaleStart);
    assert_eq!(w.closes, Some(date(2026, 12, 15)));
    for note in ["within 14 days", "store credit"] {
        assert!(
            w.notes.iter().any(|n| n.contains(note)),
            "{note}: {:?}",
            w.notes
        );
    }
}

#[test]
fn zero_days_is_no_window() {
    // Walmart: 0 days after purchase, no holiday, no competitor window.
    assert_eq!(
        windows(policy("walmart"), &bought(date(2026, 12, 1))),
        Vec::new()
    );
}

#[test]
fn an_unstated_window_has_no_close_and_no_reminder() {
    let w = own("gamestop", &bought(date(2026, 12, 1)));
    assert_eq!(w.closes, None);
    assert!(w.reminder("p1").is_none());
}

#[test]
fn reminders_carry_the_uid_quote_and_page() {
    let p = policy("best-buy");
    let w = own("best-buy", &bought(date(2026, 12, 1)));
    let r = w.reminder("p42").unwrap();
    assert_eq!(r.uid, "p42-own-price-drop");
    assert_eq!(r.date, date(2027, 1, 15));
    assert_eq!(r.summary, "Last day to ask Best Buy for a price adjustment");
    assert_eq!(r.url, p.policy_url);
    assert!(r.description.contains(p.quote.as_deref().unwrap()));
    assert!(r.description.contains(p.policy_url.as_deref().unwrap()));

    let stamp: Timestamp = "2026-12-20T12:00:00Z".parse().unwrap();
    let competitor = find(
        "home-depot",
        &bought(date(2026, 12, 1)),
        Adjustment::CompetitorPriceDrop,
    )
    .reminder("p42")
    .unwrap();
    assert_eq!(competitor.uid, "p42-competitor-price-drop");
    let ics = calendar(&[r, competitor], stamp).unwrap();
    assert!(ics.contains("UID:p42-own-price-drop@price-match-scanner\r\n"));
    assert!(ics.contains("UID:p42-competitor-price-drop@price-match-scanner\r\n"));
    assert!(ics.contains("DTSTART;VALUE=DATE:20270115\r\n"), "{ics}");
    let unfolded = icalendar::parser::unfold(&ics);
    let parsed = icalendar::parser::read_calendar(&unfolded).unwrap();
    let events = parsed
        .components
        .iter()
        .filter(|c| c.name == "VEVENT")
        .count();
    assert_eq!(events, 2);
}
