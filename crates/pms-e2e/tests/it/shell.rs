//! The app shell (T30): routes, history, focus, the "I'm at" picker, the
//! banners and the layout at 320 × 568.
//!
//! [`wait_for_screen`] knows a screen by the page title the shell sets
//! ("Purchases – Price Match Scanner"), not by its heading, so each screen
//! may word its own `h1`.

use std::time::Duration;

use pms_e2e::{Answer, Error, NetworkLog, Request, Result, StaticServer, Tab};

/// How long a screen change may take.
const SCREEN_WAIT: Duration = Duration::from_secs(15);

/// Waits until the page shows `screen` (its name in the page title), with
/// exactly one `h1` that is new since the last call and has the focus.
/// Re-checks on DOM mutations and focus changes, never by sleeping.
pub(crate) async fn wait_for_screen(tab: &Tab, screen: &str) -> Result<()> {
    let title = js(&format!("{screen} – Price Match Scanner"));
    let script = format!(
        r#"new Promise((resolve) => {{
  let done = false;
  const ready = () => {{
    const headings = document.querySelectorAll("h1");
    return document.title === {title} && headings.length === 1
      && document.activeElement === headings[0] && headings[0] !== globalThis.__pmsHeading;
  }};
  const check = () => {{ if (ready()) finish(true); }};
  const observer = new MutationObserver(check);
  const timer = setTimeout(() => finish(false), {ms});
  function finish(ok) {{
    if (done) return;
    done = true;
    observer.disconnect();
    removeEventListener("focusin", check, true);
    clearTimeout(timer);
    if (ok) globalThis.__pmsHeading = document.querySelector("h1");
    resolve(ok);
  }}
  observer.observe(document, {{ subtree: true, childList: true, attributes: true, characterData: true }});
  addEventListener("focusin", check, true);
  check();
}})"#,
        ms = SCREEN_WAIT.as_millis()
    );
    if tab.eval::<bool>(&script).await? {
        return Ok(());
    }
    let found: String = tab
        .eval(
            r#"(() => {
  const headings = [...document.querySelectorAll("h1")].map((h) => JSON.stringify(h.textContent.trim()));
  const focus = document.activeElement;
  return `title ${JSON.stringify(document.title)}, h1 ${headings.join(" ") || "none"}, `
    + `focus on ${focus ? focus.tagName.toLowerCase() + "." + [...focus.classList].join(".") : "nothing"}`;
})()"#,
        )
        .await?;
    // A wait that fails at once saves a screenshot, the HTML and a report.
    let saved = match tab.wait_for_within("false", Duration::ZERO).await {
        Err(err) => err.to_string(),
        Ok(()) => String::new(),
    };
    Err(Error::new(format!(
        "waited {} ms for the {screen} screen with its h1 focused; found {found}\n{saved}",
        SCREEN_WAIT.as_millis()
    )))
}

/// Every request in `log`, after checking each went to `server` and was
/// let through: nothing reached any other origin.
pub(crate) fn assert_only_static_server(log: &NetworkLog, server: &StaticServer) -> Vec<Request> {
    let requests = log.requests();
    let origin = format!("{}/", server.origin());
    let elsewhere: Vec<&Request> = requests
        .iter()
        .filter(|request| request.answer != Answer::Server || !request.url.starts_with(&origin))
        .collect();
    assert!(
        elsewhere.is_empty(),
        "requests beyond the static server: {elsewhere:#?}"
    );
    requests
}

/// `text` as a JavaScript string literal.
fn js(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}
