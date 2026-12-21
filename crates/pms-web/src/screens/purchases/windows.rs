//! A purchase's windows as words (docs/PLAN.md 4.2): what the engine says,
//! counted from `today`. Pure, so native tests can drive it.

use jiff::civil::Date;
use pms_core::{Channel, RetailerId};
use pms_policy::policy::Credit;
use pms_policy::{Adjustment, Purchase, Table, Window, windows};

use crate::store::PurchaseRecord;

/// Where a window stands on a given day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Open through its last day; 0 days left is the last day itself.
    Open { days_left: i64 },
    /// The last day was `days_ago` days ago.
    Closed { days_ago: i64 },
    /// The policy gives no last day.
    Unknown,
}

/// One window of one purchase, ready to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRow {
    /// "Price adjustment at Best Buy".
    pub title: String,
    pub standing: Standing,
    /// The last day, when there is one.
    pub last_day: Option<Date>,
    /// Plain words for the standing: "26 days left", "Closed", "Check the
    /// store's policy".
    pub status: String,
    /// "Last day: Friday, January 15, 2027", or "Check the store's policy".
    pub last_day_text: String,
    /// How the store pays, in the policy's words.
    pub paid_as: String,
    pub notes: Vec<String>,
    /// A calendar reminder exists for it.
    pub has_reminder: bool,
}

/// Days from `today` to `closes`: 0 on the last day, negative after it.
pub fn days_left(today: Date, closes: Date) -> i64 {
    today
        .until(closes)
        .map_or(i64::MIN, |span| i64::from(span.get_days()))
}

/// Where a window with last day `closes` stands on `today`.
pub fn standing(today: Date, closes: Option<Date>) -> Standing {
    match closes {
        None => Standing::Unknown,
        Some(closes) => match days_left(today, closes) {
            days_left if days_left >= 0 => Standing::Open { days_left },
            days => Standing::Closed {
                days_ago: days.saturating_neg(),
            },
        },
    }
}

/// "Friday, January 15, 2027".
pub fn long_date(date: Date) -> String {
    date.strftime("%A, %B %-d, %Y").to_string()
}

fn plural(n: i64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("{n} {one}")
    } else {
        format!("{n} {many}")
    }
}

fn status_words(standing: Standing) -> String {
    match standing {
        Standing::Open { days_left: 0 } => "Last day is today".to_owned(),
        Standing::Open { days_left } => format!("{} left", plural(days_left, "day", "days")),
        Standing::Closed { days_ago: 1 } => "Closed yesterday".to_owned(),
        Standing::Closed { days_ago } => {
            format!("Closed {} ago", plural(days_ago, "day", "days"))
        }
        Standing::Unknown => "Check the store's policy".to_owned(),
    }
}

fn paid_as(window: &Window) -> String {
    match (window.kind, window.credit) {
        (Adjustment::CompetitorPriceDrop, _) | (_, Credit::Unstated) => {
            "The policy doesn't say whether it pays a refund or store credit.".to_owned()
        }
        (_, Credit::Refund) => "The policy pays the difference as a refund.".to_owned(),
        (_, Credit::StoreCredit) => {
            "The policy pays the difference as store credit, not a refund.".to_owned()
        }
    }
}

fn title(window: &Window) -> String {
    let store = &window.store_name;
    match window.kind {
        Adjustment::OwnPriceDrop => format!("{store}'s own price adjustment"),
        Adjustment::SaleStart => format!("{store}'s sale-start adjustment"),
        Adjustment::CompetitorPriceDrop => format!("{store} matching a competitor's lower price"),
    }
}

fn row(window: &Window, today: Date) -> WindowRow {
    let standing = standing(today, window.closes);
    let last_day_text = match window.closes {
        Some(day) => format!("Last day: {}", long_date(day)),
        None => "Check the store's policy".to_owned(),
    };
    let mut notes = window.notes.clone();
    // The "paid as" line already says it.
    notes.retain(|note| !note.ends_with("as store credit, not a refund."));
    WindowRow {
        title: title(window),
        standing,
        last_day: window.closes,
        status: status_words(standing),
        last_day_text,
        paid_as: paid_as(window),
        notes,
        has_reminder: window.closes.is_some(),
    }
}

/// The engine's windows for `purchase`, with its reminders' plain-words
/// versions; and the engine's own [`Window`]s for the calendar.
pub fn engine_windows(table: &Table, purchase: &PurchaseRecord) -> Vec<Window> {
    let Some(policy) = table.policy(&purchase.store) else {
        return Vec::new();
    };
    let input = Purchase {
        date: purchase.purchased_on,
        received: purchase.received_on,
        member_tier: purchase.member_tier.clone(),
    };
    windows(policy, &input)
}

/// The rows to show for `purchase` on `today`. A store with no policy in the
/// table, or a policy with no window after purchase, gets one row that says
/// to check the store's policy.
pub fn rows(table: &Table, purchase: &PurchaseRecord, today: Date) -> Vec<WindowRow> {
    let found = engine_windows(table, purchase);
    if found.is_empty() {
        return vec![WindowRow {
            title: format!(
                "Price adjustments at {}",
                store_name(table, &purchase.store)
            ),
            standing: Standing::Unknown,
            last_day: None,
            status: status_words(Standing::Unknown),
            last_day_text: "Check the store's policy".to_owned(),
            paid_as: "No window after a purchase is listed for this store.".to_owned(),
            notes: Vec::new(),
            has_reminder: false,
        }];
    }
    found.iter().map(|w| row(w, today)).collect()
}

/// The store's name, or its id when the table doesn't know it.
pub fn store_name(table: &Table, id: &RetailerId) -> String {
    table
        .policy(id)
        .map(|p| p.name.clone())
        .or_else(|| table.retailer(id).map(|r| r.name.clone()))
        .unwrap_or_else(|| id.to_string())
}

/// "In store" or "Online".
pub fn channel_words(channel: Channel) -> &'static str {
    match channel {
        Channel::InStore => "In store",
        Channel::Online => "Online",
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use jiff::Timestamp;
    use jiff::civil::date;
    use pms_core::{Cents, Gtin14};
    use pms_policy::table;

    /// A purchase at `store` on `on`, nothing else set.
    pub fn record(store: &str, on: Date) -> PurchaseRecord {
        PurchaseRecord {
            id: "1".to_owned(),
            gtin14: Gtin14::parse("00012345678905").unwrap(),
            product_name: None,
            model: None,
            store: RetailerId::new(store).unwrap(),
            price_paid: Cents(10_000),
            purchased_on: on,
            channel: Channel::InStore,
            received_on: None,
            note: None,
            matched_offer: None,
            member_tier: None,
            saved_at: Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn days_left_counts_from_today_to_the_last_day() {
        let last = date(2027, 1, 15);
        assert_eq!(days_left(date(2026, 12, 20), last), 26);
        assert_eq!(days_left(last, last), 0);
        assert_eq!(days_left(date(2027, 1, 16), last), -1);
    }

    #[test]
    fn the_last_day_is_open_and_the_day_after_is_closed() {
        let last = Some(date(2027, 1, 15));
        assert_eq!(
            standing(date(2027, 1, 14), last),
            Standing::Open { days_left: 1 }
        );
        assert_eq!(
            standing(date(2027, 1, 15), last),
            Standing::Open { days_left: 0 }
        );
        assert_eq!(
            standing(date(2027, 1, 16), last),
            Standing::Closed { days_ago: 1 }
        );
        assert_eq!(
            standing(date(2027, 2, 1), last),
            Standing::Closed { days_ago: 17 }
        );
        assert_eq!(standing(date(2027, 1, 15), None), Standing::Unknown);
    }

    #[test]
    fn standings_read_in_plain_words() {
        assert_eq!(
            status_words(Standing::Open { days_left: 26 }),
            "26 days left"
        );
        assert_eq!(status_words(Standing::Open { days_left: 1 }), "1 day left");
        assert_eq!(
            status_words(Standing::Open { days_left: 0 }),
            "Last day is today"
        );
        assert_eq!(
            status_words(Standing::Closed { days_ago: 1 }),
            "Closed yesterday"
        );
        assert_eq!(
            status_words(Standing::Closed { days_ago: 3 }),
            "Closed 3 days ago"
        );
        assert_eq!(status_words(Standing::Unknown), "Check the store's policy");
    }

    #[test]
    fn dates_read_with_the_weekday() {
        assert_eq!(long_date(date(2027, 1, 15)), "Friday, January 15, 2027");
        assert_eq!(long_date(date(2026, 12, 5)), "Saturday, December 5, 2026");
    }

    #[test]
    fn a_store_with_two_windows_shows_both_with_their_last_days() {
        let purchase = record("home-depot", date(2026, 12, 1));
        let shown = rows(table(), &purchase, date(2026, 12, 20));
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].last_day, Some(date(2026, 12, 31)));
        assert_eq!(shown[0].status, "11 days left");
        assert_eq!(shown[1].last_day, Some(date(2026, 12, 31)));
        assert!(shown.iter().all(|row| row.has_reminder));
    }

    #[test]
    fn a_window_with_no_last_day_says_to_check_the_policy() {
        // Best Buy's competitor window has no days, only a note.
        let purchase = record("best-buy", date(2026, 12, 20));
        let shown = rows(table(), &purchase, date(2026, 12, 20));
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].last_day, Some(date(2027, 1, 15)));
        assert_eq!(shown[0].status, "26 days left");
        let competitor = &shown[1];
        assert_eq!(competitor.standing, Standing::Unknown);
        assert_eq!(competitor.last_day, None);
        assert_eq!(competitor.last_day_text, "Check the store's policy");
        assert!(!competitor.has_reminder);
        assert!(!competitor.notes.is_empty());
    }

    #[test]
    fn the_member_tier_saved_with_a_purchase_sets_the_stores_window() {
        // Best Buy: 15 days, which its holiday terms stretch to 15 January
        // for a purchase on 20 December; 60 days for its paid members.
        let mut purchase = record("best-buy", date(2026, 12, 20));
        purchase.member_tier = Some("My Best Buy Plus or Total".to_owned());
        let shown = rows(table(), &purchase, date(2026, 12, 20));
        assert_eq!(shown[0].last_day, Some(date(2027, 2, 18)));
        assert!(
            shown[0]
                .notes
                .iter()
                .any(|note| note == "60 days for My Best Buy Plus or Total members."),
            "{:?}",
            shown[0].notes
        );
        // A tier the policy doesn't list changes nothing.
        purchase.member_tier = Some("Gold".to_owned());
        let shown = rows(table(), &purchase, date(2026, 12, 20));
        assert_eq!(shown[0].last_day, Some(date(2027, 1, 15)));
    }

    #[test]
    fn a_closed_window_says_so() {
        let purchase = record("costco", date(2026, 6, 1));
        let shown = rows(table(), &purchase, date(2026, 7, 2));
        assert_eq!(shown[0].last_day, Some(date(2026, 7, 1)));
        assert_eq!(shown[0].status, "Closed yesterday");
    }

    #[test]
    fn store_credit_is_said_once_and_a_refund_is_never_promised() {
        let purchase = record("menards", date(2026, 6, 1));
        let shown = rows(table(), &purchase, date(2026, 6, 2));
        assert_eq!(
            shown[0].paid_as,
            "The policy pays the difference as store credit, not a refund."
        );
        assert!(
            shown[0]
                .notes
                .iter()
                .all(|note| !note.contains("store credit")),
            "{:?}",
            shown[0].notes
        );
        let unstated = rows(
            table(),
            &record("costco", date(2026, 6, 1)),
            date(2026, 6, 2),
        );
        assert_eq!(
            unstated[0].paid_as,
            "The policy doesn't say whether it pays a refund or store credit."
        );
    }

    #[test]
    fn a_store_the_table_lacks_gets_one_check_the_policy_row() {
        let purchase = record("zzz-no-such-store", date(2026, 6, 1));
        let shown = rows(table(), &purchase, date(2026, 6, 2));
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].standing, Standing::Unknown);
        assert!(!shown[0].has_reminder);
    }

    #[test]
    fn the_receipt_day_moves_a_window_that_counts_from_it() {
        let mut purchase = record("best-buy", date(2027, 2, 1));
        let shown = rows(table(), &purchase, date(2027, 2, 1));
        assert_eq!(shown[0].last_day, Some(date(2027, 2, 16)));
        purchase.received_on = Some(date(2027, 2, 5));
        let shown = rows(table(), &purchase, date(2027, 2, 1));
        assert_eq!(shown[0].last_day, Some(date(2027, 2, 20)));
    }
}
