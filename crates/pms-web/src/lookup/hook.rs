//! A test hook, compiled only into `test-clock` builds so the end-to-end
//! tests can run a lookup before the product screen does. It is not an API:
//! nothing in the app calls it, and it is named so nobody mistakes it for one.
//!
//! `window.__pmsTestOnlyLookup(gtin, optionsJson)` starts a [`Lookup`] as
//! the product screen would, with [`LookupOptions`] as JSON, and resolves to
//! a JSON summary of its report once every source has answered, with one
//! `progress` entry per report the screen would have drawn.

use leptos::prelude::*;
use pms_core::{Cents, Gtin14, Offer, Product, SourceId};
use pms_sources::RawOffer;
use serde::Serialize;
use wasm_bindgen::prelude::*;

use super::{Lookup, LookupOptions, Report, Saved, SourceState, offline_banner};

#[derive(Serialize)]
struct Progress {
    waiting: usize,
    answered: usize,
    offers: usize,
}

#[derive(Serialize)]
struct SavedOut {
    day: String,
    fetched_at: String,
    stale: bool,
}

#[derive(Serialize)]
struct IdentityOut {
    product: Product,
    saved: Option<SavedOut>,
    credits: Vec<&'static str>,
}

#[derive(Serialize)]
struct OfferOut {
    id: String,
    offer: Offer,
    competitor_name: String,
    verdict: Option<&'static str>,
    ask: Option<Cents>,
    attribution: &'static str,
    saved: Option<SavedOut>,
    outdated: bool,
}

#[derive(Serialize)]
struct UnknownOut {
    offer: RawOffer,
    attribution: &'static str,
    saved: Option<SavedOut>,
}

#[derive(Serialize)]
struct SourceOut {
    source: SourceId,
    name: &'static str,
    state: &'static str,
    words: String,
    saved: Option<SavedOut>,
    notes: Vec<String>,
}

#[derive(Serialize)]
struct CheckOut {
    retailer: String,
    own_site: bool,
    links: Vec<String>,
}

#[derive(Serialize)]
struct Summary {
    progress: Vec<Progress>,
    code: String,
    offline: bool,
    finished: bool,
    saved_from: Option<String>,
    banner: String,
    notes: Vec<&'static str>,
    identity: Option<IdentityOut>,
    offers: Vec<OfferOut>,
    unknown_sellers: Vec<UnknownOut>,
    sources: Vec<SourceOut>,
    check_live: Vec<CheckOut>,
}

fn saved(saved: Option<Saved>) -> Option<SavedOut> {
    saved.map(|saved| SavedOut {
        day: saved.day.to_string(),
        fetched_at: saved.fetched_at.to_string(),
        stale: saved.stale,
    })
}

fn kind(state: &SourceState) -> &'static str {
    match state {
        SourceState::NotSetUp(_) => "not_set_up",
        SourceState::Skipped(_) => "skipped",
        SourceState::Waiting => "waiting",
        SourceState::Found { .. } => "found",
        SourceState::NotFound => "not_found",
        SourceState::Offline => "offline",
        SourceState::Failed(_) => "failed",
        SourceState::Refused => "refused",
    }
}

fn progress(report: &Report) -> Progress {
    let waiting = report
        .sources
        .iter()
        .filter(|s| s.state.is_waiting())
        .count();
    let answered = report
        .sources
        .iter()
        .filter(|s| {
            matches!(
                s.state,
                SourceState::Found { .. } | SourceState::NotFound | SourceState::Failed(_)
            )
        })
        .count();
    Progress {
        waiting,
        answered,
        offers: report.offers.len() + report.unknown_sellers.len(),
    }
}

fn summary(report: &Report, progress: Vec<Progress>) -> Summary {
    Summary {
        progress,
        code: format!("{:?}", report.code),
        offline: report.offline,
        finished: report.finished,
        saved_from: report.saved_from.map(|day| day.to_string()),
        banner: offline_banner(report.saved_from),
        notes: report.notes.iter().map(|note| note.text()).collect(),
        identity: report.identity.as_ref().map(|identity| IdentityOut {
            product: identity.product.clone(),
            saved: saved(identity.saved),
            credits: identity.credits.clone(),
        }),
        offers: report
            .offers
            .iter()
            .map(|line| OfferOut {
                id: line.id.as_str().to_owned(),
                offer: line.offer.clone(),
                competitor_name: line.competitor_name.clone(),
                verdict: line.verdict.as_ref().map(|v| v.outcome.label()),
                ask: line.verdict.as_ref().and_then(|v| v.ask),
                attribution: line.attribution,
                saved: saved(line.saved),
                outdated: line.outdated,
            })
            .collect(),
        unknown_sellers: report
            .unknown_sellers
            .iter()
            .map(|seller| UnknownOut {
                offer: seller.offer.clone(),
                attribution: seller.attribution,
                saved: saved(seller.saved),
            })
            .collect(),
        sources: report
            .sources
            .iter()
            .map(|status| SourceOut {
                source: status.source,
                name: status.name,
                state: kind(&status.state),
                words: status.state.words(),
                saved: saved(status.saved),
                notes: status.notes.clone(),
            })
            .collect(),
        check_live: report
            .check_live
            .iter()
            .map(|check| CheckOut {
                retailer: check.retailer.as_str().to_owned(),
                own_site: check.own_site,
                links: check.links.iter().map(|link| link.url.clone()).collect(),
            })
            .collect(),
    }
}

async fn run(gtin: String, options_json: String) -> Result<String, String> {
    let gtin = Gtin14::parse(&gtin).map_err(|err| format!("bad gtin: {err}"))?;
    let options: LookupOptions =
        serde_json::from_str(&options_json).map_err(|err| format!("bad options: {err}"))?;
    let (done, finished) = futures::channel::oneshot::channel::<Summary>();
    let owner = Owner::new();
    owner.with(|| {
        let report = Lookup::start(gtin, Signal::stored(options)).report();
        let mut seen = Vec::new();
        let mut done = Some(done);
        Effect::new(move |_| {
            report.with(|report| {
                seen.push(progress(report));
                if report.finished
                    && let Some(done) = done.take()
                {
                    let _ = done.send(summary(report, std::mem::take(&mut seen)));
                }
            });
        });
    });
    let summary = finished
        .await
        .map_err(|_| "the lookup was dropped".to_owned());
    owner.cleanup();
    serde_json::to_string(&summary?).map_err(|err| format!("encode: {err}"))
}

/// Runs when the module loads, next to the app's own `start`.
#[wasm_bindgen(start)]
fn install_lookup_hook() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let lookup = Closure::<dyn Fn(String, String) -> js_sys::Promise>::new(|gtin, options| {
        wasm_bindgen_futures::future_to_promise(async move {
            run(gtin, options)
                .await
                .map(|json| JsValue::from_str(&json))
                .map_err(|err| JsValue::from_str(&err))
        })
    });
    // Set once for the page's life.
    let _ = js_sys::Reflect::set(&window, &"__pmsTestOnlyLookup".into(), lookup.as_ref());
    lookup.forget();
}
