//! The scan screen (T33): the camera from a tap, the guide box, torch and
//! zoom, the two-read accept, and typed entry (docs/PLAN.md 1.3 steps 1–3, 2.4).
//!
//! A code, scanned or typed, goes through [`pms_core::normalize`] and then
//! [`outcome`]: a retail code opens its product (`#/p/<gtin14>`); a book
//! says so; restricted, coupon, sample and case-pack codes get a plain
//! message and no lookup. Typed entry is always on the screen; an 8-digit
//! number asks which kind it is and never guesses.

use leptos::ev::SubmitEvent;
use leptos::html::{Div, Input, Video};
use leptos::prelude::*;
use pms_core::{Gtin14, GtinError, Lookup, Symbology, classify, normalize};

use crate::camera::{self, Camera, DecoderKind, Hooks, Phase, Scanned};
use crate::route::Route;
use crate::state::{AppState, use_app_state};
use crate::ui::ScreenHeading;

/// What an ISBN or ISSN gets: no price lookup, in the product screen's
/// words.
pub use crate::lookup::BOOK;

/// The question an 8-digit typed number asks.
pub const EIGHT_QUESTION: &str = "Small-package UPC-E or EAN-8?";

/// Where a code goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Look it up: its product screen.
    Product(Gtin14),
    /// An ISBN or ISSN: its product screen, which says [`BOOK`] and looks
    /// nothing up.
    Book,
    /// Not looked up, with the reason.
    Refused(&'static str),
}

/// What happens to a code (plan 1.3 step 3).
pub fn outcome(gtin: &Gtin14) -> Outcome {
    match classify(gtin).lookup() {
        Lookup::Retail => Outcome::Product(gtin.clone()),
        Lookup::BookOnly => Outcome::Book,
        Lookup::Refuse(why) => Outcome::Refused(why),
    }
}

/// A typed number, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Typed {
    Code(Gtin14),
    /// Eight digits: UPC-E or EAN-8? The user says which.
    Eight(String),
    /// What is wrong with it.
    Problem(String),
}

/// Reads typed entry: the digits, with any spaces and hyphens left out,
/// through the same normaliser as a scan.
pub fn read_typed(input: &str) -> Typed {
    let digits: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if digits.is_empty() {
        return Typed::Problem("Type the number under the barcode first.".to_owned());
    }
    match normalize(&digits, None) {
        Ok(gtin) => Typed::Code(gtin),
        Err(GtinError::AmbiguousEight) => Typed::Eight(digits),
        Err(err) => Typed::Problem(typed_problem(&err)),
    }
}

/// Reads 8 typed digits as the kind the user chose.
///
/// # Errors
/// What to tell the user when the digits aren't that kind of number.
pub fn read_eight(digits: &str, symbology: Symbology) -> Result<Gtin14, String> {
    normalize(digits, Some(symbology)).map_err(|_| {
        let other = if symbology == Symbology::UpcE {
            Symbology::Ean8
        } else {
            Symbology::UpcE
        };
        format!(
            "That isn't a valid {} number. Check the digits, or choose {}.",
            symbology.name(),
            other.name()
        )
    })
}

/// A typed number's problem, in plain words.
fn typed_problem(err: &GtinError) -> String {
    match err {
        GtinError::NotDigits => "Use digits only: the number printed under the barcode.".to_owned(),
        GtinError::NotGtinLength(n) => format!(
            "That has {n} digit{}. A barcode number has 8, 12, 13 or 14: type every digit under \
             the barcode.",
            if *n == 1 { "" } else { "s" }
        ),
        GtinError::CheckDigit { .. } | GtinError::UpcECheckDigit { .. } => {
            "That number doesn't add up: a digit may be wrong or missing. Check it against the \
             barcode."
                .to_owned()
        }
        _ => "That isn't a barcode number this app can look up. Check the digits under the \
              barcode."
            .to_owned(),
    }
}

/// Sends a code where it goes: its product, or a message on this screen.
/// `said` is what the live region says first (the scanned code).
fn arrive(state: AppState, message: RwSignal<Option<String>>, gtin: &Gtin14, said: Option<String>) {
    // Recorded in the store's `scans` (the last 200); a failure only warns.
    let scan = crate::store::ScanRecord {
        gtin14: gtin.clone(),
        scanned_at: jiff::Timestamp::now(),
        method: if said.is_some() {
            crate::store::ScanMethod::Camera
        } else {
            crate::store::ScanMethod::Typed
        },
    };
    leptos::task::spawn_local(async move {
        if let Err(err) = crate::store::app_store().record_scan(&scan).await {
            leptos::logging::warn!("The scan could not be recorded: {err}");
        }
    });
    let say = |text: &str| match &said {
        Some(said) => state.announce(format!("{said} {text}")),
        None => state.announce(text),
    };
    match outcome(gtin) {
        // A book opens its screen too: its note, the stores to check and
        // a price the shopper found.
        Outcome::Product(_) | Outcome::Book => {
            message.set(None);
            if let Some(said) = &said {
                state.announce(said.clone());
            }
            state.navigate(&Route::Product(gtin.clone()));
        }
        Outcome::Refused(why) => {
            message.set(Some(why.to_owned()));
            say(why);
        }
    }
}

/// `#/scan`, the default screen.
#[component]
pub fn ScanScreen() -> impl IntoView {
    let state = use_app_state();
    let video = NodeRef::<Video>::new();
    let guide = NodeRef::<Div>::new();
    let field = NodeRef::<Input>::new();
    // The code the camera accepted last, until the camera starts again.
    let shown = RwSignal::new(None::<Scanned>);
    let message = RwSignal::new(None::<String>);
    let eight = RwSignal::new(None::<String>);
    let typed = RwSignal::new(String::new());

    let camera = Camera::new(
        video,
        guide,
        Hooks {
            on_accept: Box::new(move |scanned: Scanned| {
                let said = format!("Scanned {} ({}).", scanned.text, scanned.symbology.name());
                let gtin = scanned.gtin.clone();
                shown.set(Some(scanned));
                arrive(state, message, &gtin, Some(said));
            }),
            focus_typed: Box::new(move || {
                if let Some(Some(input)) = field.try_get_untracked()
                    && let Err(err) = input.focus()
                {
                    leptos::logging::warn!("focusing typed entry failed: {err:?}");
                }
            }),
            announce: Box::new(move |text| state.announce(text)),
        },
    );
    let ui = camera.ui;

    let toggle = move |_| {
        if ui.phase.get_untracked() == Phase::Off {
            shown.set(None);
            message.set(None);
            camera.start();
        } else {
            camera.stop();
        }
    };
    let on_submit = move |ev: SubmitEvent| {
        // The CSP allows no form submission; the page handles it.
        ev.prevent_default();
        eight.set(None);
        match read_typed(&typed.get_untracked()) {
            Typed::Code(gtin) => arrive(state, message, &gtin, None),
            Typed::Eight(digits) => {
                message.set(None);
                eight.set(Some(digits));
                state.announce(EIGHT_QUESTION);
            }
            Typed::Problem(problem) => {
                state.announce(problem.clone());
                message.set(Some(problem));
            }
        }
    };
    let choose = move |symbology: Symbology| {
        let Some(digits) = eight.get_untracked() else {
            return;
        };
        match read_eight(&digits, symbology) {
            Ok(gtin) => {
                eight.set(None);
                arrive(state, message, &gtin, None);
            }
            Err(problem) => {
                state.announce(problem.clone());
                message.set(Some(problem));
            }
        }
    };
    let has_torch = Memo::new(move |_| ui.torch.get().is_some());
    let zoom_range = Memo::new(move |_| ui.zoom.get().map(|zoom| zoom.range));

    view! {
        <ScreenHeading>"Scan"</ScreenHeading>
        <div
            class="scan"
            data-camera=move || ui.phase.get().as_str()
            data-decoder=move || ui.decoder.get().map(DecoderKind::as_str)
            data-frames=move || ui.frames.get().to_string()
            data-reads=move || ui.reads.get().to_string()
        >
            <div class="scan-view">
                <video
                    class="scan-video"
                    node_ref=video
                    playsinline
                    muted
                    autoplay
                    aria-hidden="true"
                ></video>
                <div class="scan-guide" node_ref=guide aria-hidden="true"></div>
            </div>
            <div class="scan-side">
                <div class="scan-controls">
                    <button type="button" class="scan-toggle" on:click=toggle>
                        {move || {
                            if ui.phase.get() == Phase::Off { "Start camera" } else { "Stop camera" }
                        }}
                    </button>
                    <Show when=move || has_torch.get()>
                        <button
                            type="button"
                            class="scan-torch"
                            aria-pressed=move || (ui.torch.get() == Some(true)).to_string()
                            on:click=move |_| camera.set_torch(ui.torch.get_untracked() != Some(true))
                        >
                            "Torch"
                        </button>
                    </Show>
                    {move || {
                        zoom_range
                            .get()
                            .map(|range| {
                                view! {
                                    <label class="scan-zoom">
                                        <span>"Zoom"</span>
                                        <input
                                            type="range"
                                            min=range.min.to_string()
                                            max=range.max.to_string()
                                            step=range.step.to_string()
                                            prop:value=move || {
                                                ui.zoom
                                                    .get()
                                                    .map_or(range.min, |zoom| zoom.value)
                                                    .to_string()
                                            }
                                            on:input=move |ev| {
                                                // The browser's number, not str::parse: that
                                                // would pull float parsing into the wasm.
                                                let value = event_target::<web_sys::HtmlInputElement>(&ev)
                                                    .value_as_number();
                                                if value.is_finite() {
                                                    camera.set_zoom(value);
                                                }
                                            }
                                        />
                                    </label>
                                }
                            })
                    }}
                </div>
                <p class="scan-status">
                    {move || {
                        camera::status(ui.phase.get(), ui.hint.get(), ui.problem.get()).to_owned()
                    }}
                </p>
                {move || {
                    shown
                        .get()
                        .map(|scanned| {
                            view! {
                                <p
                                    class="scan-result"
                                    data-gtin=scanned.gtin.to_string()
                                    data-format=scanned.symbology.as_str()
                                    data-reads=scanned.reads.to_string()
                                    data-decoder=move || ui.decoder.get().map(DecoderKind::as_str)
                                >
                                    {format!(
                                        "Scanned {} ({}).",
                                        scanned.text,
                                        scanned.symbology.name(),
                                    )}
                                </p>
                            }
                        })
                }}
                {move || message.get().map(|text| view! { <p class="scan-message">{text}</p> })}
                <form class="scan-typed" on:submit=on_submit>
                    <label for="scan-code">"Or type the number under the barcode"</label>
                    <div class="scan-typed-row">
                        <input
                            id="scan-code"
                            type="text"
                            inputmode="numeric"
                            autocomplete="off"
                            enterkeyhint="go"
                            spellcheck="false"
                            node_ref=field
                            bind:value=typed
                        />
                        <button type="submit">"Look up"</button>
                    </div>
                    <Show when=move || eight.with(Option::is_some)>
                        <fieldset class="scan-eight">
                            <legend>{EIGHT_QUESTION}</legend>
                            <button type="button" on:click=move |_| choose(Symbology::UpcE)>
                                "UPC-E"
                            </button>
                            <button type="button" on:click=move |_| choose(Symbology::Ean8)>
                                "EAN-8"
                            </button>
                        </fieldset>
                    </Show>
                </form>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gtin(digits: &str) -> Gtin14 {
        normalize(digits, None).unwrap()
    }

    /// `body` with its check digit.
    fn with_check(body: &str) -> String {
        let digits: Vec<u8> = body.bytes().map(|b| b - b'0').collect();
        format!("{body}{}", pms_core::check_digit(&digits))
    }

    #[test]
    fn retail_codes_open_their_product() {
        for code in ["4006381333931", "036000291452", "00036000291452"] {
            assert_eq!(outcome(&gtin(code)), Outcome::Product(gtin(code)), "{code}");
        }
        let upce = read_eight("04252614", Symbology::UpcE).unwrap();
        assert_eq!(outcome(&upce), Outcome::Product(upce.clone()));
        let ean8 = read_eight("96385074", Symbology::Ean8).unwrap();
        assert_eq!(outcome(&ean8), Outcome::Product(ean8.clone()));
    }

    #[test]
    fn books_are_not_looked_up() {
        // An ISBN (978) and an ISSN (977).
        for code in ["9780306406157", "9770317847001"] {
            assert_eq!(outcome(&gtin(code)), Outcome::Book, "{code}");
        }
        // A4's words, and the product screen's note word for word.
        assert!(BOOK.to_lowercase().contains("book, not looked up"));
        assert_eq!(BOOK, crate::lookup::Note::Book.text());
    }

    #[test]
    fn restricted_coupon_and_case_codes_are_refused() {
        let refused = |code: &str| match outcome(&gtin(code)) {
            Outcome::Refused(why) => why,
            other => panic!("{code}: {other:?}"),
        };
        // A store's own or by-weight code: UPC prefix 2, EAN-13 prefix 20-29.
        let rcn = refused(&with_check("21234567890"));
        assert!(rcn.contains("store's own or by-weight"), "{rcn}");
        assert_eq!(refused(&with_check("201234567890")), rcn);
        // A coupon.
        assert!(refused(&with_check("991234567890")).contains("coupon"));
        // A case of 12 cans of the UPC-A above.
        assert!(refused("10036000291459").contains("case"));
    }

    #[test]
    fn typed_entry_reads_like_a_scan() {
        assert_eq!(
            read_typed("036000291452"),
            Typed::Code(gtin("036000291452"))
        );
        assert_eq!(
            read_typed(" 0 36000-29145 2 "),
            Typed::Code(gtin("036000291452"))
        );
        assert_eq!(
            read_typed("4006381333931"),
            Typed::Code(gtin("4006381333931"))
        );
    }

    #[test]
    fn eight_digits_ask_and_never_guess() {
        assert_eq!(read_typed("04252614"), Typed::Eight("04252614".to_owned()));
        assert_eq!(read_typed("9638 5074"), Typed::Eight("96385074".to_owned()));
        assert_eq!(
            read_eight("04252614", Symbology::UpcE).unwrap().as_str(),
            "00042100005264"
        );
        assert_eq!(
            read_eight("96385074", Symbology::Ean8).unwrap().as_str(),
            "00000096385074"
        );
        // Number system 9 is no UPC-E.
        let wrong = read_eight("96385074", Symbology::UpcE).unwrap_err();
        assert_eq!(
            wrong,
            "That isn't a valid UPC-E number. Check the digits, or choose EAN-8."
        );
        let wrong = read_eight("04252613", Symbology::Ean8).unwrap_err();
        assert!(wrong.ends_with("or choose UPC-E."), "{wrong}");
    }

    #[test]
    fn typed_problems_in_plain_words() {
        let problem = |input: &str| match read_typed(input) {
            Typed::Problem(problem) => problem,
            other => panic!("{input}: {other:?}"),
        };
        assert_eq!(problem(""), "Type the number under the barcode first.");
        assert_eq!(problem("  -  "), "Type the number under the barcode first.");
        assert!(problem("03600029145x").starts_with("Use digits only"));
        assert!(problem("12345").starts_with("That has 5 digits."));
        assert!(problem("1").starts_with("That has 1 digit."));
        assert!(problem("036000291453").starts_with("That number doesn't add up"));
        assert!(problem("123456789012345").starts_with("That has 15 digits."));
    }
}
