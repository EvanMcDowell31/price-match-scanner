//! The browser side of [`super::send`]: one `fetch` with fixed options and an
//! 8 s limit. Never logs or formats a URL, header or body.

use std::cell::Cell;
use std::rc::Rc;

use pms_sources::{HttpRequest, Method, SourceError};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AbortController, Headers, ReferrerPolicy, RequestCache, RequestCredentials, RequestInit,
    RequestMode, RequestRedirect, Response,
};

use super::{Reply, SendError, TIMEOUT_MS};

const UNAVAILABLE: SendError = SendError::Source(SourceError::Unavailable);

fn offline() -> bool {
    web_sys::window().is_some_and(|window| !window.navigator().on_line())
}

/// Builds the request options. `credentials: "omit"` (no cookies), no
/// referrer, CORS, no cache, and a redirect is an error: no source needs one,
/// and one could carry a key to another origin.
fn options(request: &HttpRequest, controller: &AbortController) -> Result<RequestInit, JsValue> {
    let init = RequestInit::new();
    init.set_method(match request.method {
        Method::Get => "GET",
        Method::Post => "POST",
    });
    init.set_credentials(RequestCredentials::Omit);
    init.set_referrer_policy(ReferrerPolicy::NoReferrer);
    init.set_mode(RequestMode::Cors);
    init.set_cache(RequestCache::NoStore);
    init.set_redirect(RequestRedirect::Error);
    init.set_signal(Some(&controller.signal()));
    let headers = Headers::new()?;
    for (name, value) in &request.headers {
        headers.append(name, value)?;
    }
    init.set_headers(&headers);
    if let Some(body) = &request.body {
        init.set_body(&JsValue::from_str(body));
    }
    Ok(init)
}

fn header_list(response: &Response) -> Vec<(String, String)> {
    let Ok(Some(entries)) = js_sys::try_iter(&response.headers()) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let pair = js_sys::Array::from(&entry);
            Some((pair.get(0).as_string()?, pair.get(1).as_string()?))
        })
        .collect()
}

/// Sends the request; the caller has checked the binding and the budget.
pub(super) async fn fetch(request: &HttpRequest) -> Result<Reply, SendError> {
    let window = web_sys::window().ok_or(UNAVAILABLE)?;
    if offline() {
        return Err(SendError::Offline);
    }
    let controller = AbortController::new().map_err(|_| UNAVAILABLE)?;
    let init = options(request, &controller).map_err(|_| UNAVAILABLE)?;

    let timed_out = Rc::new(Cell::new(false));
    let on_timeout = {
        let timed_out = Rc::clone(&timed_out);
        let controller = controller.clone();
        Closure::once(move || {
            timed_out.set(true);
            controller.abort();
        })
    };
    let timer = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(
            on_timeout.as_ref().unchecked_ref(),
            i32::try_from(TIMEOUT_MS).unwrap_or(i32::MAX),
        )
        .map_err(|_| UNAVAILABLE)?;

    let outcome = read(&window, &request.url, &init).await;
    window.clear_timeout_with_handle(timer);
    drop(on_timeout);

    match outcome {
        _ if timed_out.get() => Err(UNAVAILABLE),
        Ok(reply) => Ok(reply),
        Err(Failure::Network) if offline() => Err(SendError::Offline),
        // A `TypeError` (CORS, DNS, a refused redirect): the parsers say Blocked.
        Err(Failure::Network) => Ok(Reply {
            status: 0,
            headers: Vec::new(),
            body: String::new(),
        }),
        Err(Failure::Body) => Err(UNAVAILABLE),
    }
}

enum Failure {
    Network,
    Body,
}

async fn read(window: &web_sys::Window, url: &str, init: &RequestInit) -> Result<Reply, Failure> {
    let response = JsFuture::from(window.fetch_with_str_and_init(url, init))
        .await
        .map_err(|_| Failure::Network)?;
    let response: Response = response.dyn_into().map_err(|_| Failure::Network)?;
    let text = response.text().map_err(|_| Failure::Body)?;
    let body = JsFuture::from(text)
        .await
        .ok()
        .and_then(|text| text.as_string())
        .ok_or(Failure::Body)?;
    Ok(Reply {
        status: response.status(),
        headers: header_list(&response),
        body,
    })
}
