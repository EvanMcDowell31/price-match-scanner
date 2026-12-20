//! A test hook, compiled only into `test-clock` builds so the end-to-end
//! tests can drive the transport before any screen does. It is not an API:
//! nothing in the app calls it, and it is named so nobody mistakes it for one.
//!
//! `window.__pmsTestOnlyTransportSend(requestJson, purposeJson)` resolves to
//! a JSON string: `{"reply":{"status":…,"headers":[…],"body":"…"}}` or
//! `{"error":"offline" | "refused" | "unavailable" | "rate_limited" | …}`.
//! `window.__pmsTestOnlyBeginScan(searchapiCalls)` starts a scan.

use pms_sources::{HttpRequest, SourceError};
use serde::Serialize;
use wasm_bindgen::prelude::*;

use super::{Purpose, Reply, SendError};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Reply(Reply),
    Error(&'static str),
}

fn class(err: &SendError) -> &'static str {
    match err {
        SendError::Offline => "offline",
        SendError::Refused(_) => "refused",
        SendError::Source(SourceError::Unavailable) => "unavailable",
        SendError::Source(SourceError::RateLimited { .. }) => "rate_limited",
        SendError::Source(_) => "source_error",
    }
}

async fn run(request_json: String, purpose_json: String) -> Outcome {
    let (Ok(request), Ok(purpose)) = (
        serde_json::from_str::<HttpRequest>(&request_json),
        serde_json::from_str::<Purpose>(&purpose_json),
    ) else {
        return Outcome::Error("bad_input");
    };
    match super::send(&request, &purpose).await {
        Ok(reply) => Outcome::Reply(reply),
        Err(err) => Outcome::Error(class(&err)),
    }
}

/// Runs when the module loads, next to the app's own `start`.
#[wasm_bindgen(start)]
fn install_test_hook() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let send =
        Closure::<dyn Fn(String, String) -> js_sys::Promise>::new(|request_json, purpose_json| {
            wasm_bindgen_futures::future_to_promise(async move {
                let json = serde_json::to_string(&run(request_json, purpose_json).await)
                    .map_err(|_| JsValue::from_str("encode"))?;
                Ok(JsValue::from_str(&json))
            })
        });
    let begin = Closure::<dyn Fn(u32)>::new(super::begin_scan);
    // Set once for the page's life.
    let _ = js_sys::Reflect::set(&window, &"__pmsTestOnlyTransportSend".into(), send.as_ref());
    let _ = js_sys::Reflect::set(&window, &"__pmsTestOnlyBeginScan".into(), begin.as_ref());
    send.forget();
    begin.forget();
}
