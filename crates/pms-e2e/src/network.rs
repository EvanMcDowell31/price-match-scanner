//! Every request the browser makes is paused (CDP `Fetch.enable` on the
//! browser target, so pages, workers and service workers alike) and answered
//! here: sent on to the static server, answered from a fixture, or failed.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chromiumoxide::Binary;
use chromiumoxide::Browser;
use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EventRequestPaused, FailRequestParams, FulfillRequestParams, HeaderEntry,
};
use chromiumoxide::cdp::browser_protocol::network::ErrorReason;
use chromiumoxide::listeners::EventStream;
use futures::{FutureExt as _, StreamExt as _};
use tokio::sync::oneshot;

use crate::{Error, Result};

/// A canned answer for external requests whose URL matches a pattern.
#[derive(Clone, Debug)]
pub struct Fixture {
    method: String,
    pattern: String,
    status: u16,
    content_type: String,
    body: Vec<u8>,
}

impl Fixture {
    /// Answers `GET` requests whose whole URL matches `pattern` with the
    /// bytes of `file`, status 200. In the pattern, `*` stands for any run
    /// of characters, slashes included. The content type follows the file's
    /// extension (`.json` is `application/json`).
    pub fn file(pattern: &str, file: impl AsRef<Path>) -> Result<Self> {
        let file = file.as_ref();
        let body = std::fs::read(file)
            .map_err(|err| Error::new(format!("fixture {}: {err}", file.display())))?;
        Ok(Self::bytes(pattern, content_type(file), body))
    }

    /// Answers `GET` requests matching `pattern` with `body`.
    pub fn bytes(pattern: &str, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            method: "GET".to_owned(),
            pattern: pattern.to_owned(),
            status: 200,
            content_type: content_type.to_owned(),
            body: body.into(),
        }
    }

    /// Matches `method` instead of `GET`.
    pub fn method(mut self, method: &str) -> Self {
        self.method = method.to_ascii_uppercase();
        self
    }

    /// Answers with `status` instead of 200.
    pub fn status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }

    fn matches(&self, method: &str, url: &str) -> bool {
        self.method.eq_ignore_ascii_case(method) && glob(&self.pattern, url)
    }
}

fn content_type(file: &Path) -> &'static str {
    match file.extension().and_then(|ext| ext.to_str()) {
        Some("json") => "application/json",
        Some("html") => "text/html; charset=utf-8",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml",
        Some("csv") => "text/csv",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

/// Whether all of `text` matches `pattern`, where `*` matches any run of
/// characters.
fn glob(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else {
        return rest.is_empty();
    };
    for part in middle {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// What the harness did with a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Sent on to the static server.
    Server,
    /// Answered from a fixture.
    Fixture,
    /// A CORS preflight to a fixture's URL, answered with headers that
    /// allow the request.
    Preflight,
    /// External with no fixture: failed as `BlockedByClient`.
    Blocked,
}

/// One request, as the browser was about to send it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub url: String,
    /// CDP's resource type: `Document`, `Script`, `Fetch`, `Other`, …
    pub resource_type: String,
    pub answer: Answer,
}

/// Every request the browser sent towards the network, in order. Answers a
/// service worker gives from its cache never get here. Clones share one log.
#[derive(Clone, Debug, Default)]
pub struct NetworkLog(Arc<Mutex<Vec<Request>>>);

impl NetworkLog {
    pub fn requests(&self) -> Vec<Request> {
        self.lock().clone()
    }

    /// The external requests no fixture answered.
    pub fn blocked(&self) -> Vec<Request> {
        self.lock()
            .iter()
            .filter(|request| request.answer == Answer::Blocked)
            .cloned()
            .collect()
    }

    fn push(&self, request: Request) {
        self.lock().push(request);
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Request>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How the interceptor answers.
pub(crate) struct Rules {
    /// `http://127.0.0.1:<port>/`: the static server.
    local: String,
    fixtures: Vec<Fixture>,
}

enum Decision<'a> {
    Continue,
    Preflight,
    Fulfil(&'a Fixture),
    Block,
}

impl Decision<'_> {
    fn answer(&self) -> Answer {
        match self {
            Decision::Continue => Answer::Server,
            Decision::Preflight => Answer::Preflight,
            Decision::Fulfil(_) => Answer::Fixture,
            Decision::Block => Answer::Blocked,
        }
    }
}

impl Rules {
    pub(crate) fn new(local_origin: &str, fixtures: Vec<Fixture>) -> Self {
        Self {
            local: format!("{}/", local_origin.trim_end_matches('/')),
            fixtures,
        }
    }

    fn decide(&self, method: &str, url: &str) -> Decision<'_> {
        if url.starts_with(&self.local) {
            Decision::Continue
        } else if let Some(fixture) = self
            .fixtures
            .iter()
            .find(|fixture| fixture.matches(method, url))
        {
            Decision::Fulfil(fixture)
        } else if method.eq_ignore_ascii_case("OPTIONS")
            && self
                .fixtures
                .iter()
                .any(|fixture| glob(&fixture.pattern, url))
        {
            Decision::Preflight
        } else {
            Decision::Block
        }
    }
}

/// Answers paused requests until `stop` fires, then answers the ones
/// already queued and returns. Run it on the test's (current-thread)
/// runtime: after any browser round trip, every request paused before it is
/// queued here.
pub(crate) async fn intercept(
    browser: &Browser,
    mut paused: EventStream<EventRequestPaused>,
    rules: &Rules,
    log: &NetworkLog,
    mut stop: oneshot::Receiver<()>,
) {
    loop {
        tokio::select! {
            biased;
            event = paused.next() => match event {
                Some(event) => answer(browser, rules, log, &event).await,
                None => return,
            },
            _ = &mut stop => break,
        }
    }
    while let Some(Some(event)) = paused.next().now_or_never() {
        answer(browser, rules, log, &event).await;
    }
}

async fn answer(browser: &Browser, rules: &Rules, log: &NetworkLog, event: &EventRequestPaused) {
    let request = &event.request;
    let id = event.request_id.clone();
    let decision = rules.decide(&request.method, &request.url);
    log.push(Request {
        method: request.method.clone(),
        url: request.url.clone(),
        resource_type: event.resource_type.as_ref().to_owned(),
        answer: decision.answer(),
    });
    // A request can outlive its page; the browser then refuses the answer,
    // which is no concern of the test.
    let _ = match decision {
        Decision::Continue => browser
            .execute(ContinueRequestParams::new(id))
            .await
            .map(drop),
        Decision::Preflight => browser.execute(preflight(event)).await.map(drop),
        Decision::Fulfil(fixture) => browser.execute(fulfil(event, fixture)).await.map(drop),
        Decision::Block => browser
            .execute(FailRequestParams::new(id, ErrorReason::BlockedByClient))
            .await
            .map(drop),
    };
}

fn fulfil(event: &EventRequestPaused, fixture: &Fixture) -> FulfillRequestParams {
    let mut params = FulfillRequestParams::new(event.request_id.clone(), i64::from(fixture.status));
    params.response_headers = Some(vec![
        HeaderEntry::new("content-type", fixture.content_type.clone()),
        HeaderEntry::new("access-control-allow-origin", "*"),
        HeaderEntry::new("cache-control", "no-store"),
    ]);
    params.body = Some(Binary::from(STANDARD.encode(&fixture.body)));
    params
}

/// Allows whatever the preflight asks for.
fn preflight(event: &EventRequestPaused) -> FulfillRequestParams {
    let asked = |name: &str| {
        event
            .request
            .headers
            .inner()
            .as_object()
            .and_then(|headers| {
                headers
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
            })
            .and_then(|(_, value)| value.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    let mut params = FulfillRequestParams::new(event.request_id.clone(), 204);
    params.response_headers = Some(vec![
        HeaderEntry::new("access-control-allow-origin", "*"),
        HeaderEntry::new(
            "access-control-allow-methods",
            asked("access-control-request-method"),
        ),
        HeaderEntry::new(
            "access-control-allow-headers",
            asked("access-control-request-headers"),
        ),
        HeaderEntry::new("access-control-max-age", "0"),
    ]);
    params
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_stars_match_any_run() {
        assert!(glob("https://a.test/x", "https://a.test/x"));
        assert!(!glob("https://a.test/x", "https://a.test/xy"));
        assert!(glob("https://a.test/*", "https://a.test/p/1?q=2"));
        assert!(glob("*", ""));
        assert!(glob("https://*.test/*/1", "https://a.test/p/q/1"));
        assert!(!glob("https://*.test/*/1", "https://a.test/p/q/12"));
        assert!(glob("a*b*b", "abb"));
        assert!(!glob("a*bb*b", "abb"));
        assert!(!glob("https://a.test/*", "https://b.test/a.test/"));
    }

    #[test]
    fn rules_send_local_requests_on_and_fixtures_answer_the_rest() {
        let rules = Rules::new(
            "http://127.0.0.1:4000",
            vec![
                Fixture::bytes("https://api.test/items/*", "application/json", "{}"),
                Fixture::bytes("https://api.test/search", "application/json", "[]").method("post"),
            ],
        );
        let decide = |method, url| rules.decide(method, url).answer();
        assert_eq!(decide("GET", "http://127.0.0.1:4000/app/"), Answer::Server);
        assert_eq!(decide("GET", "http://127.0.0.1:40001/"), Answer::Blocked);
        assert_eq!(decide("GET", "https://api.test/items/7"), Answer::Fixture);
        assert_eq!(decide("POST", "https://api.test/items/7"), Answer::Blocked);
        assert_eq!(decide("POST", "https://api.test/search"), Answer::Fixture);
        assert_eq!(
            decide("OPTIONS", "https://api.test/search"),
            Answer::Preflight
        );
        assert_eq!(decide("GET", "https://shop.test/"), Answer::Blocked);
        assert_eq!(decide("OPTIONS", "https://shop.test/"), Answer::Blocked);
    }

    #[test]
    fn fixture_files_take_their_type_from_the_extension() {
        assert_eq!(content_type(Path::new("a/b.json")), "application/json");
        assert_eq!(content_type(Path::new("a/b")), "application/octet-stream");
        assert!(Fixture::file("x", "no/such/file.json").is_err());
    }
}
