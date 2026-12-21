//! The words for each source and its state (docs/PLAN.md 1.3 step 6, A7):
//! what it is called, whether it is set up and what turns it on, and what
//! happened when it was asked.

use pms_core::SourceId;
use pms_sources::SourceError;

/// Where a source stands in one lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceState {
    /// Not set up (zero-key mode): the words say what turns it on, as in
    /// "add a SearchApi key in Settings".
    NotSetUp(&'static str),
    /// Not asked in this lookup, and why, as in "not needed: Open Food Facts
    /// knew this item".
    Skipped(&'static str),
    /// Asked; no answer yet.
    Waiting,
    /// It knows the item. `offers` is how many prices it gave (0 for a
    /// source that gives none, such as Open Food Facts). The answer may be
    /// saved data: see the status's `saved`.
    Found { offers: usize },
    /// It doesn't know the item.
    NotFound,
    /// The browser is offline, so it wasn't asked.
    Offline,
    /// It was asked and failed.
    Failed(SourceError),
    /// The app refused to send the request (a bug, never the user's doing).
    Refused,
}

impl SourceState {
    /// The state in plain words: "not set up: add a SearchApi key in
    /// Settings", "waiting", "3 prices", "not found", "offline", "rate
    /// limited, try again in 40 s", …
    pub fn words(&self) -> String {
        match self {
            SourceState::NotSetUp(how) => format!("not set up: {how}"),
            SourceState::Skipped(why) => (*why).to_owned(),
            SourceState::Waiting => "waiting".to_owned(),
            SourceState::Found { offers: 0 } => "found the item".to_owned(),
            SourceState::Found { offers: 1 } => "1 price".to_owned(),
            SourceState::Found { offers } => format!("{offers} prices"),
            SourceState::NotFound => "not found".to_owned(),
            SourceState::Offline => "offline".to_owned(),
            SourceState::Failed(err) => failure_words(err),
            SourceState::Refused => "not sent: the app stopped the request".to_owned(),
        }
    }

    /// Still to answer.
    pub fn is_waiting(&self) -> bool {
        matches!(self, SourceState::Waiting)
    }
}

/// What a failed source's state says, in plain words.
pub fn failure_words(err: &SourceError) -> String {
    match err {
        SourceError::NotFound => "not found".to_owned(),
        SourceError::RateLimited {
            retry_after: Some(secs),
        } => format!("rate limited, try again in {secs} s"),
        SourceError::RateLimited { retry_after: None } => {
            "rate limited, try again in a minute".to_owned()
        }
        SourceError::Unavailable => "not answering, try again later".to_owned(),
        SourceError::AuthFailed => "key refused: check it in Settings".to_owned(),
        SourceError::QuotaExhausted => "allowance used up: check the plan".to_owned(),
        SourceError::BadPayload(_) => "gave an answer the app can't read".to_owned(),
        SourceError::Blocked => "blocked by the browser".to_owned(),
    }
}

/// The source's name, as its users know it.
pub(crate) fn name(source: SourceId) -> &'static str {
    match source {
        SourceId::OpenFoodFacts => "Open Food Facts",
        SourceId::OpenProductsFacts => "Open Products Facts",
        SourceId::OpenBeautyFacts => "Open Beauty Facts",
        SourceId::OpenPrices => "Open Prices",
        SourceId::UpcItemDb => "UPCitemdb",
        SourceId::SearchApi => "SearchApi",
        SourceId::Serper => "Serper",
        SourceId::Keepa => "Keepa",
        SourceId::BestBuy => "Best Buy",
        SourceId::Typed => "Your prices",
    }
}

// What turns a source on ("not set up: …").
pub(crate) const ADD_SEARCHAPI_KEY: &str = "add a SearchApi key in Settings";
pub(crate) const ALLOW_SEARCHAPI_CALLS: &str = "allow SearchApi calls per scan in Settings";
pub(crate) const TURN_ON_SERPER: &str = "turn on Serper in Settings";
pub(crate) const ADD_SERPER_KEY: &str = "add a Serper key in Settings";
pub(crate) const ADD_RELAY: &str = "add a relay in Settings";
pub(crate) const ADD_RELAY_OR_UPCITEMDB_KEY: &str = "add a relay or a UPCitemdb key in Settings";
pub(crate) const TURN_ON_BEST_BUY: &str = "turn on Best Buy in Settings";
pub(crate) const ADD_RELAY_FOR_BEST_BUY: &str = "add a relay and turn on Best Buy in Settings";

// Why a source wasn't asked.
pub(crate) const OFF_KNEW_IT: &str = "not needed: Open Food Facts knew this item";
pub(crate) const NOT_FOR_BOOKS: &str = "not asked: books aren't looked up";
pub(crate) const NOT_FOR_THIS_CODE: &str = "not asked: this code isn't looked up";
pub(crate) const NO_SEARCH_TEXT: &str = "not asked: nothing to search for";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_errors_read_plainly() {
        let cases = [
            (SourceError::NotFound, "not found"),
            (
                SourceError::RateLimited {
                    retry_after: Some(40),
                },
                "rate limited, try again in 40 s",
            ),
            (
                SourceError::RateLimited { retry_after: None },
                "rate limited, try again in a minute",
            ),
            (SourceError::Unavailable, "not answering, try again later"),
            (SourceError::AuthFailed, "key refused: check it in Settings"),
            (
                SourceError::QuotaExhausted,
                "allowance used up: check the plan",
            ),
            (
                SourceError::BadPayload("expected value at line 1 column 1".to_owned()),
                "gave an answer the app can't read",
            ),
            (SourceError::Blocked, "blocked by the browser"),
        ];
        for (err, words) in cases {
            assert_eq!(failure_words(&err), words, "{err:?}");
        }
    }

    #[test]
    fn states_read_plainly() {
        let cases = [
            (
                SourceState::NotSetUp(ADD_SEARCHAPI_KEY),
                "not set up: add a SearchApi key in Settings",
            ),
            (SourceState::Skipped(OFF_KNEW_IT), OFF_KNEW_IT),
            (SourceState::Waiting, "waiting"),
            (SourceState::Found { offers: 0 }, "found the item"),
            (SourceState::Found { offers: 1 }, "1 price"),
            (SourceState::Found { offers: 3 }, "3 prices"),
            (SourceState::NotFound, "not found"),
            (SourceState::Offline, "offline"),
            (
                SourceState::Failed(SourceError::Blocked),
                "blocked by the browser",
            ),
            (
                SourceState::Refused,
                "not sent: the app stopped the request",
            ),
        ];
        for (state, words) in cases {
            assert_eq!(state.words(), words, "{state:?}");
        }
        assert!(SourceState::Waiting.is_waiting());
        assert!(!SourceState::Offline.is_waiting());
    }

    #[test]
    fn the_words_never_quote_what_a_source_sent() {
        let words = failure_words(&SourceError::BadPayload("SENTINEL-KEY-123".to_owned()));
        assert!(!words.contains("SENTINEL"));
    }
}
