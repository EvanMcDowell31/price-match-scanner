//! Words the engine's reasons are built from. Never "lowest" or "guaranteed"
//! (FTC 16 CFR 233).

use pms_core::{Channel, DealKind, OfferChannel, ProofForm};

/// "on store purchases" or "on online orders".
pub(super) fn on_channel(channel: Channel) -> &'static str {
    match channel {
        Channel::InStore => "on store purchases",
        Channel::Online => "on online orders",
    }
}

/// What the competitor's price is: "online prices" or "local ads".
pub(super) fn offer_kind(channel: OfferChannel) -> &'static str {
    match channel {
        OfferChannel::Online => "online prices",
        OfferChannel::LocalAd => "local ads",
    }
}

/// A form of proof, with its article: "a screenshot".
pub(super) fn proof_form(form: ProofForm) -> &'static str {
    match form {
        ProofForm::LivePage => "the live web page",
        ProofForm::Screenshot => "a screenshot",
        ProofForm::PrintedAd => "a printed ad",
        ProofForm::DigitalAd => "a digital ad",
        ProofForm::Printout => "a printout of the page",
        ProofForm::Photo => "a photo",
    }
}

/// A deal kind before the word "prices": "open-box prices".
pub(super) fn deal(kind: DealKind) -> &'static str {
    match kind {
        DealKind::Clearance => "clearance",
        DealKind::OpenBox => "open-box",
        DealKind::Refurbished => "refurbished",
        DealKind::Used => "used-item",
        DealKind::Coupon => "coupon",
        DealKind::Bundle => "bundle",
        DealKind::Rebate => "rebate",
        DealKind::LimitedTimeEvent => "limited-time event",
        DealKind::Rollback => "Rollback",
        DealKind::SpecialOrder => "special-order",
        DealKind::MemberPrice => "member",
    }
}

/// An age in whole units: "less than a minute", "12 minutes", "5 hours",
/// "3 days". Hours up to two days, then days.
pub(super) fn age(secs: i64) -> String {
    let secs = secs.max(0);
    if secs < 60 {
        "less than a minute".to_owned()
    } else if secs < 60 * 60 {
        count(secs / 60, "minute")
    } else if secs < 48 * 60 * 60 {
        count(secs / (60 * 60), "hour")
    } else {
        count(secs / (24 * 60 * 60), "day")
    }
}

/// "1 day", "2 days".
pub(super) fn count(n: i64, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit}")
    } else {
        format!("{n} {unit}s")
    }
}

/// Basis points as a percentage: 500 → "5%", 250 → "2.5%", 1 → "0.01%".
pub(super) fn percent(bp: u16) -> String {
    let (whole, frac) = (bp / 100, bp % 100);
    if frac == 0 {
        format!("{whole}%")
    } else {
        let digits = format!("{frac:02}");
        format!("{whole}.{}%", digits.trim_end_matches('0'))
    }
}

/// "a", "a or b", "a, b or c".
pub(super) fn join_or<S: AsRef<str>>(items: &[S]) -> String {
    match items {
        [] => String::new(),
        [one] => one.as_ref().to_owned(),
        [init @ .., last] => {
            let init: Vec<&str> = init.iter().map(AsRef::as_ref).collect();
            format!("{} or {}", init.join(", "), last.as_ref())
        }
    }
}
