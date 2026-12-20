//! The verdict chip (T36), shared by the product screen and the card: "Will
//! match", "Check first" or "Won't match", always a word plus an icon, never
//! colour alone, with "the store decides at the register" (docs/PLAN.md A5).
//!
//! The words come from [`Outcome::label`] and [`STORE_DECIDES`]; the reasons
//! are the engine's own text, never reworded. The main reason is the first
//! one whose severity sets the outcome; the others sit behind "Why", in rule
//! order.

use leptos::prelude::*;
use pms_policy::{Outcome, Reason, STORE_DECIDES, Severity, Verdict};

/// The shape of an outcome's icon. The three differ without colour: a
/// circle with a tick, a triangle with a mark, a square with a cross.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconShape {
    Circle,
    Triangle,
    Square,
}

/// The icon for `outcome`.
pub fn icon_for(outcome: Outcome) -> IconShape {
    match outcome {
        Outcome::WillMatch => IconShape::Circle,
        Outcome::CheckFirst => IconShape::Triangle,
        Outcome::WontMatch => IconShape::Square,
    }
}

/// The style class for `outcome`, which sets its accent colour.
pub fn class_for(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::WillMatch => "verdict verdict-will-match",
        Outcome::CheckFirst => "verdict verdict-check-first",
        Outcome::WontMatch => "verdict verdict-wont-match",
    }
}

/// The severity that sets `verdict`'s outcome: the worst of its reasons.
fn deciding_severity(verdict: &Verdict) -> Option<Severity> {
    verdict.reasons.iter().map(|r| r.severity).max()
}

/// The main reason: the first, in rule order, whose severity sets the
/// outcome. `None` when the verdict has no reasons.
pub fn main_reason(verdict: &Verdict) -> Option<&Reason> {
    let severity = deciding_severity(verdict)?;
    verdict.reasons.iter().find(|r| r.severity == severity)
}

/// Every reason but the main one, in rule order: what "Why" shows.
pub fn why_reasons(verdict: &Verdict) -> Vec<&Reason> {
    let main = main_reason(verdict);
    verdict
        .reasons
        .iter()
        .filter(|r| main.is_none_or(|m| !std::ptr::eq(*r, m)))
        .collect()
}

/// The chip's icon, drawn inline. Hidden from assistive technology: the
/// word beside it says the same.
#[component]
fn Icon(shape: IconShape) -> impl IntoView {
    let mark = match shape {
        IconShape::Circle => view! {
            <circle cx="12" cy="12" r="10" />
            <polyline points="7,12.5 10.5,16 17,8.5" />
        }
        .into_any(),
        IconShape::Triangle => view! {
            <polygon points="12,2.5 22.5,21 1.5,21" />
            <line x1="12" y1="9.5" x2="12" y2="14.5" />
            <line x1="12" y1="17.5" x2="12" y2="17.6" />
        }
        .into_any(),
        IconShape::Square => view! {
            <rect x="3" y="3" width="18" height="18" rx="2" />
            <line x1="8" y1="8" x2="16" y2="16" />
            <line x1="16" y1="8" x2="8" y2="16" />
        }
        .into_any(),
    };
    view! {
        <svg
            class="verdict-icon"
            viewBox="0 0 24 24"
            width="32"
            height="32"
            fill="none"
            stroke="currentColor"
            stroke-width="2.5"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
            focusable="false"
        >
            {mark}
        </svg>
    }
}

/// What a chip shows, as plain data: the component draws exactly this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChipParts {
    /// Style classes, which set the accent colour.
    pub class: &'static str,
    pub icon: IconShape,
    /// The outcome's word, from [`Outcome::label`].
    pub label: &'static str,
    /// [`STORE_DECIDES`].
    pub note: &'static str,
    /// The main reason's text.
    pub main: Option<String>,
    /// The other reasons' text, in rule order, for "Why".
    pub why: Vec<String>,
}

/// What `verdict`'s chip shows.
pub fn chip_parts(verdict: &Verdict) -> ChipParts {
    ChipParts {
        class: class_for(verdict.outcome),
        icon: icon_for(verdict.outcome),
        label: verdict.outcome.label(),
        note: STORE_DECIDES,
        main: main_reason(verdict).map(|r| r.text.clone()),
        why: why_reasons(verdict)
            .into_iter()
            .map(|r| r.text.clone())
            .collect(),
    }
}

/// The verdict as a chip: its word and icon, "the store decides at the
/// register", the main reason, and the rest behind "Why".
#[component]
pub fn VerdictChip(verdict: Verdict) -> impl IntoView {
    let ChipParts {
        class,
        icon,
        label,
        note,
        main,
        why,
    } = chip_parts(&verdict);
    let why = (!why.is_empty()).then(|| {
        view! {
            <details class="verdict-why">
                <summary>"Why"</summary>
                <ul>
                    {why.into_iter().map(|text| view! { <li>{text}</li> }).collect_view()}
                </ul>
            </details>
        }
    });
    view! {
        <section class=class>
            <p class="verdict-word">
                <Icon shape=icon />
                <span class="verdict-label">{label}</span>
            </p>
            <p class="verdict-note">{note}</p>
            {main.map(|text| view! { <p class="verdict-reason">{text}</p> })}
            {why}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pms_policy::ReasonCode;

    /// A verdict with one reason of `code`, whose text is `text`.
    fn verdict_of(code: ReasonCode, text: &str) -> Verdict {
        let reasons = vec![Reason::new(code, text)];
        Verdict {
            outcome: Outcome::from_reasons(&reasons),
            reasons,
            suggestions: Vec::new(),
            ask: None,
            saving: None,
        }
    }

    #[test]
    fn every_reason_code_shows_a_word_an_icon_and_its_main_reason() {
        for code in ReasonCode::ALL {
            let text = format!("Engine text for {code:?}");
            let verdict = verdict_of(code, &text);
            let parts = chip_parts(&verdict);
            assert_eq!(parts.label, verdict.outcome.label(), "{code:?}");
            assert!(!parts.label.is_empty(), "{code:?}");
            assert_eq!(parts.note, STORE_DECIDES, "{code:?}");
            assert_eq!(parts.icon, icon_for(verdict.outcome), "{code:?}");
            assert_eq!(parts.class, class_for(verdict.outcome), "{code:?}");
            assert_eq!(parts.main.as_deref(), Some(text.as_str()), "{code:?}");
            assert!(parts.why.is_empty(), "{code:?}");
        }
    }

    #[test]
    fn the_outcome_follows_the_code_severity() {
        for code in ReasonCode::ALL {
            let want = match code.severity() {
                Severity::Block => Outcome::WontMatch,
                Severity::Check => Outcome::CheckFirst,
                Severity::Info => Outcome::WillMatch,
            };
            assert_eq!(chip_parts(&verdict_of(code, "x")).label, want.label());
        }
    }

    #[test]
    fn the_three_outcomes_differ_in_word_shape_and_class() {
        let outcomes = [Outcome::WillMatch, Outcome::CheckFirst, Outcome::WontMatch];
        for (i, a) in outcomes.iter().enumerate() {
            for b in &outcomes[i + 1..] {
                assert_ne!(a.label(), b.label());
                assert_ne!(icon_for(*a), icon_for(*b));
                assert_ne!(class_for(*a), class_for(*b));
            }
        }
        let labels: Vec<_> = outcomes.iter().map(|o| o.label()).collect();
        assert_eq!(labels, ["Will match", "Check first", "Won't match"]);
        assert_eq!(STORE_DECIDES, "the store decides at the register");
    }

    #[test]
    fn the_main_reason_is_the_first_that_sets_the_outcome() {
        let reasons = vec![
            Reason::new(ReasonCode::ModelMatched, "info one"),
            Reason::new(ReasonCode::StockUnconfirmed, "check one"),
            Reason::new(ReasonCode::OutOfStock, "block one"),
            Reason::new(ReasonCode::MarketplaceSeller, "block two"),
            Reason::new(ReasonCode::Limits, "info two"),
        ];
        let verdict = Verdict {
            outcome: Outcome::from_reasons(&reasons),
            reasons,
            suggestions: Vec::new(),
            ask: None,
            saving: None,
        };
        let parts = chip_parts(&verdict);
        assert_eq!(parts.label, "Won't match");
        assert_eq!(parts.main.as_deref(), Some("block one"));
        // The rest, in rule order, without the main reason.
        assert_eq!(
            parts.why,
            ["info one", "check one", "block two", "info two"]
        );
    }

    #[test]
    fn a_check_outcome_leads_with_its_first_check_reason() {
        let reasons = vec![
            Reason::new(ReasonCode::ModelMatched, "info"),
            Reason::new(ReasonCode::ShippingUnknown, "check a"),
            Reason::new(ReasonCode::ProofNeeded, "check b"),
        ];
        let verdict = Verdict {
            outcome: Outcome::from_reasons(&reasons),
            reasons,
            suggestions: Vec::new(),
            ask: None,
            saving: None,
        };
        let parts = chip_parts(&verdict);
        assert_eq!(parts.label, "Check first");
        assert_eq!(parts.main.as_deref(), Some("check a"));
        assert_eq!(parts.why, ["info", "check b"]);
    }

    #[test]
    fn a_verdict_without_reasons_is_will_match_with_no_reason_line() {
        let verdict = Verdict {
            outcome: Outcome::from_reasons(&[]),
            reasons: Vec::new(),
            suggestions: Vec::new(),
            ask: None,
            saving: None,
        };
        let parts = chip_parts(&verdict);
        assert_eq!(parts.label, "Will match");
        assert_eq!(parts.main, None);
        assert!(parts.why.is_empty());
    }

    #[test]
    fn the_chip_never_uses_banned_words() {
        for outcome in [Outcome::WillMatch, Outcome::CheckFirst, Outcome::WontMatch] {
            let words = format!("{} {STORE_DECIDES}", outcome.label()).to_lowercase();
            for banned in ["lowest", "cheapest", "best", "guarantee"] {
                assert!(!words.contains(banned), "{words}");
            }
        }
    }
}
