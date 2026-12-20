//! A page, with CSP violations and console errors collected from the start,
//! and waits that resolve on DOM mutations or page events.

use std::fmt;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::log::{EventEntryAdded, LogEntryLevel};
use chromiumoxide::cdp::browser_protocol::page::AddScriptToEvaluateOnNewDocumentParams;
use chromiumoxide::cdp::browser_protocol::target::SetAutoAttachParams;
use chromiumoxide::cdp::js_protocol::runtime::{
    AddBindingParams, ConsoleApiCalledType, EvaluateParams, EventBindingCalled,
    EventConsoleApiCalled, EventExceptionThrown, ExceptionDetails, RemoteObject,
};
use chromiumoxide::error::CdpError;
use chromiumoxide::listeners::EventStream;
use chromiumoxide::page::ScreenshotParams;
use chromiumoxide::{Browser, Page};
use futures::{FutureExt as _, Stream, StreamExt as _};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::{Error, NetworkLog, Result, output};

/// The binding the page reports CSP violations through.
const REPORT: &str = "__pmsReport";

/// Runs before any script of every document in the tab.
const WATCH: &str = r#"addEventListener("securitypolicyviolation", (event) => {
  const report = globalThis.__pmsReport;
  if (typeof report === "function") {
    report(JSON.stringify({
      directive: event.effectiveDirective,
      blocked: event.blockedURI,
      source: event.sourceFile,
      line: event.lineNumber,
    }));
  }
}, true);"#;

/// How long a wait lasts before it fails.
const WAIT: Duration = Duration::from_secs(15);

/// What went wrong in a page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Problems {
    /// `securitypolicyviolation` events: directive, blocked URL and source.
    pub csp_violations: Vec<String>,
    /// `console.error` and `console.assert` calls, uncaught exceptions, and
    /// error-level log entries (failed loads, CSP refusals).
    pub console_errors: Vec<String>,
}

impl Problems {
    pub fn is_empty(&self) -> bool {
        self.csp_violations.is_empty() && self.console_errors.is_empty()
    }
}

impl fmt::Display for Problems {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for violation in &self.csp_violations {
            writeln!(f, "  CSP violation: {violation}")?;
        }
        for error in &self.console_errors {
            writeln!(f, "  console error: {error}")?;
        }
        Ok(())
    }
}

/// The service worker that controls a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceWorker {
    /// The registration's scope URL.
    pub scope: String,
    /// The controlling worker's script URL.
    pub script: String,
}

/// One tab. Events are drained on the test's task, after a round trip to
/// the page, so nothing the page did before the call is missed.
pub struct Tab {
    page: Page,
    log: NetworkLog,
    events: Mutex<Events>,
}

/// The page's event streams, and the problems drained from them so far.
struct Events {
    reports: EventStream<EventBindingCalled>,
    console: EventStream<EventConsoleApiCalled>,
    exceptions: EventStream<EventExceptionThrown>,
    entries: EventStream<EventEntryAdded>,
    problems: Problems,
}

impl Events {
    /// Moves what the streams hold into `problems`, and returns them all.
    fn drain(&mut self) -> Problems {
        for event in drain(&mut self.reports) {
            if event.name == REPORT {
                self.problems.csp_violations.push(violation(&event.payload));
            }
        }
        for event in drain(&mut self.console) {
            if matches!(
                event.r#type,
                ConsoleApiCalledType::Error | ConsoleApiCalledType::Assert
            ) {
                let text: Vec<String> = event.args.iter().map(remote_text).collect();
                self.problems.console_errors.push(text.join(" "));
            }
        }
        for event in drain(&mut self.exceptions) {
            self.problems
                .console_errors
                .push(exception_text(&event.exception_details));
        }
        for event in drain(&mut self.entries) {
            let entry = &event.entry;
            if entry.level == LogEntryLevel::Error {
                let url = entry.url.as_deref().unwrap_or_default();
                self.problems.console_errors.push(
                    format!("{} {} {url}", entry.source.as_ref(), entry.text)
                        .trim_end()
                        .to_owned(),
                );
            }
        }
        self.problems.clone()
    }
}

impl Tab {
    pub(crate) async fn open(browser: &Browser, url: &str, log: NetworkLog) -> Result<Self> {
        let page = browser.new_page("about:blank").await?;
        // chromiumoxide auto-attaches to workers with waitForDebuggerOnStart
        // and resumes them, but a service worker started that way never
        // gets to install. Attach without the pause.
        let attach = SetAutoAttachParams::builder()
            .auto_attach(true)
            .wait_for_debugger_on_start(false)
            .flatten(true)
            .build()
            .map_err(Error::new)?;
        page.execute(attach).await?;
        let events = Events {
            reports: page.event_listener::<EventBindingCalled>().await?,
            console: page.event_listener::<EventConsoleApiCalled>().await?,
            exceptions: page.event_listener::<EventExceptionThrown>().await?,
            entries: page.event_listener::<EventEntryAdded>().await?,
            problems: Problems::default(),
        };
        let tab = Self {
            page,
            log,
            events: Mutex::new(events),
        };
        tab.page.execute(AddBindingParams::new(REPORT)).await?;
        tab.page
            .execute(AddScriptToEvaluateOnNewDocumentParams::new(WATCH))
            .await?;
        tab.goto(url).await?;
        Ok(tab)
    }

    /// The page, for CDP commands the harness doesn't wrap.
    pub fn page(&self) -> &Page {
        &self.page
    }

    /// Navigates and waits for the load event.
    pub async fn goto(&self, url: &str) -> Result<()> {
        self.page
            .goto(url)
            .await
            .map_err(|err| Error::new(format!("opening {url}: {err}")))?;
        Ok(())
    }

    /// Evaluates `expression`, awaiting it if it is a promise, and returns
    /// its value.
    pub async fn eval<T: DeserializeOwned>(&self, expression: &str) -> Result<T> {
        let value = self.evaluate(expression).await?;
        serde_json::from_value(value)
            .map_err(|err| Error::new(format!("{}: unexpected value: {err}", short(expression))))
    }

    /// Evaluates `expression` for its effect.
    pub async fn run(&self, expression: &str) -> Result<()> {
        self.evaluate(expression).await.map(drop)
    }

    async fn evaluate(&self, expression: &str) -> Result<serde_json::Value> {
        let params = EvaluateParams::builder()
            .expression(expression)
            .await_promise(true)
            .return_by_value(true)
            .build()
            .map_err(Error::new)?;
        let result = self
            .page
            .evaluate_expression(params)
            .await
            .map_err(|err| match err {
                CdpError::JavascriptException(details) => Error::new(format!(
                    "{}: {}",
                    short(expression),
                    exception_text(&details)
                )),
                other => Error::new(format!("{}: {other}", short(expression))),
            })?;
        Ok(result.value().cloned().unwrap_or_default())
    }

    /// Waits until the JavaScript expression `condition` is truthy,
    /// re-checking it on every DOM mutation.
    pub async fn wait_for(&self, condition: &str) -> Result<()> {
        self.wait_for_within(condition, WAIT).await
    }

    /// [`Tab::wait_for`] with its own time limit.
    pub async fn wait_for_within(&self, condition: &str, limit: Duration) -> Result<()> {
        if self.wait_until(condition, limit).await? {
            Ok(())
        } else {
            Err(self
                .fail(format!("waited {} ms for {condition}", limit.as_millis()))
                .await)
        }
    }

    /// Whether `condition` became truthy within `limit`.
    async fn wait_until(&self, condition: &str, limit: Duration) -> Result<bool> {
        let script = format!(
            r#"new Promise((resolve) => {{
  const ready = () => {{ try {{ return Boolean({condition}); }} catch (_) {{ return false; }} }};
  if (ready()) {{ resolve(true); return; }}
  const observer = new MutationObserver(() => {{ if (ready()) finish(true); }});
  const timer = setTimeout(() => finish(false), {ms});
  function finish(ok) {{ observer.disconnect(); clearTimeout(timer); resolve(ok); }}
  observer.observe(document, {{ subtree: true, childList: true, attributes: true, characterData: true }});
}})"#,
            ms = limit.as_millis()
        );
        self.eval::<bool>(&script).await
    }

    /// Waits for an element matching `selector`.
    pub async fn wait_for_selector(&self, selector: &str) -> Result<()> {
        self.wait_for(&format!("document.querySelector({})", js_string(selector)))
            .await
    }

    /// Waits until the trimmed text of the first element matching
    /// `selector` is `text`.
    pub async fn wait_for_text(&self, selector: &str, text: &str) -> Result<()> {
        let content = format!(
            "(document.querySelector({})?.textContent ?? \"\").trim()",
            js_string(selector)
        );
        let condition = format!("{content} === {}", js_string(text));
        if self.wait_until(&condition, WAIT).await? {
            return Ok(());
        }
        let found = self.eval::<String>(&content).await.unwrap_or_default();
        Err(self
            .fail(format!(
                "waited {} ms for {condition}; the text is {found:?}",
                WAIT.as_millis()
            ))
            .await)
    }

    /// Clicks the middle of the first element matching `selector`, as a
    /// user would (trusted mouse events).
    pub async fn click(&self, selector: &str) -> Result<()> {
        let element = match self.page.find_element(selector).await {
            Ok(element) => element,
            Err(err) => return Err(self.fail(format!("finding {selector}: {err}")).await),
        };
        if let Err(err) = element.click().await {
            return Err(self.fail(format!("clicking {selector}: {err}")).await);
        }
        Ok(())
    }

    /// Saves a PNG of the viewport as `<name>.png` in the test's folder
    /// ([`crate::test_output_dir`]) and returns its path.
    pub async fn screenshot(&self, name: &str) -> Result<PathBuf> {
        let png = self.page.screenshot(ScreenshotParams::default()).await?;
        let path = output::prepare()?.join(format!("{}.png", output::file_name(name)));
        fs::write(&path, png)?;
        Ok(path)
    }

    /// The error for a failed step, after saving a screenshot, the page's
    /// HTML and a report (the message, the page's URL, its problems and the
    /// requests so far) in the test's folder.
    async fn fail(&self, message: String) -> Error {
        match self.save_failure(&message).await {
            Ok(saved) => Error::new(format!("{message}\n  saved: {saved}")),
            Err(err) => Error::new(format!(
                "{message}\n  (saving the failure output failed: {err})"
            )),
        }
    }

    async fn save_failure(&self, message: &str) -> Result<String> {
        let dir = output::prepare()?;
        let stem = output::next_failure();
        let mut report = format!("{message}\n\n");
        match self.eval::<String>("location.href").await {
            Ok(url) => {
                let _ = writeln!(report, "page: {url}");
            }
            Err(err) => {
                let _ = writeln!(report, "page: unknown ({err})");
            }
        }
        match self.page.screenshot(ScreenshotParams::default()).await {
            Ok(png) => fs::write(dir.join(format!("{stem}.png")), png)?,
            Err(err) => {
                let _ = writeln!(report, "no screenshot: {err}");
            }
        }
        match self
            .eval::<String>("document.documentElement.outerHTML")
            .await
        {
            Ok(html) => fs::write(dir.join(format!("{stem}.html")), html)?,
            Err(err) => {
                let _ = writeln!(report, "no HTML: {err}");
            }
        }
        match self.problems().await {
            Ok(problems) if problems.is_empty() => {
                report.push_str("no CSP violations or console errors\n");
            }
            Ok(problems) => {
                let _ = write!(report, "problems:\n{problems}");
            }
            Err(err) => {
                let _ = writeln!(report, "problems unknown: {err}");
            }
        }
        let _ = write!(
            report,
            "requests so far:\n{}",
            output::requests_text(&self.log)
        );
        fs::write(dir.join(format!("{stem}.txt")), report)?;
        Ok(output::shown(&dir.join(format!("{stem}.*"))))
    }

    /// Waits until a service worker is active and controls the page.
    pub async fn service_worker(&self) -> Result<ServiceWorker> {
        #[derive(Deserialize)]
        struct Found {
            error: Option<String>,
            scope: Option<String>,
            script: Option<String>,
        }
        let script = format!(
            r#"(async () => {{
  const container = navigator.serviceWorker;
  if (!container) return {{ error: "navigator.serviceWorker is missing" }};
  const deadline = new Promise((resolve) => setTimeout(() => resolve(null), {ms}));
  const registration = await Promise.race([container.ready, deadline]);
  if (!registration) return {{ error: "no service worker became active" }};
  if (!container.controller) {{
    const changed = new Promise((resolve) =>
      container.addEventListener("controllerchange", () => resolve(true), {{ once: true }}));
    if (!(await Promise.race([changed, deadline.then(() => false)]))) {{
      return {{ error: "the active service worker does not control the page" }};
    }}
  }}
  return {{ scope: registration.scope, script: container.controller.scriptURL }};
}})()"#,
            ms = WAIT.as_millis()
        );
        let found = self.eval::<Found>(&script).await?;
        match (found.error, found.scope, found.script) {
            (None, Some(scope), Some(script)) => Ok(ServiceWorker { scope, script }),
            (error, _, _) => Err(self
                .fail(error.unwrap_or_else(|| "no service worker".to_owned()))
                .await),
        }
    }

    /// Every CSP violation and console error since the tab opened.
    pub async fn problems(&self) -> Result<Problems> {
        // The round trip: events the page sent before its reply are now in
        // the streams.
        self.run("0").await?;
        Ok(self
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain())
    }

    /// Fails if the page had any CSP violation or console error.
    pub async fn assert_clean(&self) -> Result<()> {
        let problems = self.problems().await?;
        if problems.is_empty() {
            Ok(())
        } else {
            Err(self
                .fail(format!("the page had problems:\n{problems}"))
                .await)
        }
    }
}

/// What is already in `stream`, without waiting.
fn drain<S: Stream + Unpin>(stream: &mut S) -> Vec<S::Item> {
    let mut items = Vec::new();
    while let Some(Some(item)) = stream.next().now_or_never() {
        items.push(item);
    }
    items
}

fn violation(payload: &str) -> String {
    #[derive(Deserialize)]
    struct Report {
        directive: String,
        blocked: String,
        source: Option<String>,
        line: Option<u64>,
    }
    match serde_json::from_str::<Report>(payload) {
        Ok(report) => {
            let mut text = format!("{} blocked {}", report.directive, report.blocked);
            if let Some(source) = report.source.filter(|source| !source.is_empty()) {
                text.push_str(&format!(" ({source}:{})", report.line.unwrap_or(0)));
            }
            text
        }
        Err(_) => payload.to_owned(),
    }
}

fn remote_text(object: &RemoteObject) -> String {
    match &object.value {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => object
            .description
            .clone()
            .unwrap_or_else(|| format!("{:?}", object.r#type)),
    }
}

fn exception_text(details: &ExceptionDetails) -> String {
    let description = details
        .exception
        .as_ref()
        .and_then(|exception| exception.description.as_deref())
        .unwrap_or_default();
    let place = details.url.as_deref().unwrap_or_default();
    format!("{} {description} {place}", details.text)
        .trim_end()
        .to_owned()
}

/// `text` as a JavaScript string literal.
fn js_string(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

/// The first line of a script, for error messages.
fn short(script: &str) -> String {
    let line = script.lines().next().unwrap_or_default();
    if line.len() < script.len() {
        format!("{line} …")
    } else {
        line.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn violations_read_as_one_line() {
        assert_eq!(
            violation(
                r#"{"directive":"connect-src","blocked":"https://x.test/","source":"https://a/s.js","line":3}"#
            ),
            "connect-src blocked https://x.test/ (https://a/s.js:3)"
        );
        assert_eq!(
            violation(r#"{"directive":"img-src","blocked":"data","source":"","line":0}"#),
            "img-src blocked data"
        );
        assert_eq!(violation("not json"), "not json");
    }

    #[test]
    fn strings_are_quoted_for_javascript() {
        assert_eq!(js_string(r#"a"b\c"#), r#""a\"b\\c""#);
        assert_eq!(js_string("</script>"), r#""</script>""#);
    }

    #[test]
    fn scripts_shorten_to_their_first_line() {
        assert_eq!(short("1 + 1"), "1 + 1");
        assert_eq!(short("a\nb"), "a …");
    }

    #[test]
    fn problems_list_one_per_line() {
        let problems = Problems {
            csp_violations: vec!["connect-src blocked x".into()],
            console_errors: vec!["boom".into()],
        };
        assert!(!problems.is_empty());
        assert_eq!(
            problems.to_string(),
            "  CSP violation: connect-src blocked x\n  console error: boom\n"
        );
        assert!(Problems::default().is_empty());
    }
}
