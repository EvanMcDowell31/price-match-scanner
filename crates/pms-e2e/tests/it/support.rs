//! Temp folders, a test page, raw HTTP and saved output for the tests.

#![allow(
    clippy::unwrap_used,
    reason = "test helpers: a failure here is the test's failure"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::page::{FontSizes, SetFontSizesParams};
use pms_e2e::{Answer, Error, NetworkLog, Result, StaticServer, Tab};

// tokio's io-util comes with chromiumoxide's websocket client.
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

/// An external API the harness tests answer from fixtures. `.invalid`
/// never resolves, so nothing could reach a real host even without the
/// interception.
pub const API: &str = "https://api.fixture.invalid";

/// A page that allows `connect-src` to [`API`] only, and runs no script of
/// its own.
pub const PAGE: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'self'; connect-src 'self' https://api.fixture.invalid">
<title>Harness</title>
</head>
<body><h1>Harness</h1></body>
</html>
"#;

/// A module-less worker that fetches product 0004 from [`API`] and posts
/// back the product name or the error.
pub const WORKER: &str = r#"fetch("https://api.fixture.invalid/products/0004")
  .then((response) => response.json())
  .then((body) => postMessage(body.product.product_name), (error) => postMessage(String(error)));
"#;

/// A folder in the temp dir, deleted on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "pms-e2e-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// A folder holding [`PAGE`] as `index.html` and [`WORKER`] as
    /// `worker.js`.
    pub fn site() -> Self {
        let dir = Self::new("site");
        dir.write("index.html", PAGE);
        dir.write("worker.js", WORKER);
        dir
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A raw HTTP/1.1 response.
pub struct Response {
    pub status: u16,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// `GET path` from `origin` (`http://127.0.0.1:<port>`), sent byte for byte
/// as written: no client normalises the path first.
pub async fn get(origin: &str, path: &str) -> Response {
    let host = origin.strip_prefix("http://").unwrap();
    let mut stream = TcpStream::connect(host).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect();
    Response {
        status,
        headers,
        body: raw[end + 4..].to_vec(),
    }
}

/// The files the running test saved in its output folder, by name. The
/// folder is then removed, so a passing run leaves nothing for CI to upload.
pub fn take_output() -> BTreeMap<String, Vec<u8>> {
    let dir = pms_e2e::test_output_dir();
    let files = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            (name, std::fs::read(entry.path()).unwrap())
        })
        .collect();
    std::fs::remove_dir_all(&dir).unwrap();
    files
}

/// The text of the one saved file whose name ends with `suffix`.
pub fn saved_text(files: &BTreeMap<String, Vec<u8>>, suffix: &str) -> String {
    let found: Vec<_> = files
        .iter()
        .filter(|(name, _)| name.ends_with(suffix))
        .collect();
    assert_eq!(found.len(), 1, "{:?}", files.keys());
    String::from_utf8_lossy(found[0].1).into_owned()
}

/// A grey Y4M clip (`C420jpeg`, 30 fps) for the fake camera.
pub fn y4m(width: usize, height: usize, frames: usize) -> Vec<u8> {
    let mut clip = format!("YUV4MPEG2 W{width} H{height} F30:1 Ip A1:1 C420jpeg\n").into_bytes();
    let samples = width * height + 2 * (width / 2) * (height / 2);
    for _ in 0..frames {
        clip.extend_from_slice(b"FRAME\n");
        clip.extend(std::iter::repeat_n(128u8, samples));
    }
    clip
}

/// Makes the viewport a 320 × 568 phone.
pub async fn small_phone(tab: &Tab) -> Result<()> {
    tab.page()
        .execute(SetDeviceMetricsOverrideParams::new(320, 568, 2.0, true))
        .await?;
    let width: u32 = tab.eval("document.documentElement.clientWidth").await?;
    assert_eq!(width, 320);
    Ok(())
}

/// Sets the browser's default text size in px (16 is 100%), as a user's
/// text-size setting does, and waits a frame for the page to follow.
pub async fn text_size(tab: &Tab, px: i64) -> Result<()> {
    let sizes = FontSizes {
        standard: Some(px),
        fixed: None,
    };
    tab.page().execute(SetFontSizesParams::new(sizes)).await?;
    let root: String = tab
        .eval(
            "new Promise((resolve) => requestAnimationFrame(() =>
  resolve(getComputedStyle(document.documentElement).fontSize)))",
        )
        .await?;
    assert_eq!(root, format!("{px}px"));
    Ok(())
}

/// What sticks out sideways or scrolls sideways (the page, or any element),
/// and any case of the nav covering the focused element.
pub async fn fit_problems(tab: &Tab) -> Result<Vec<String>> {
    tab.eval(
        r#"(() => {
  const width = document.documentElement.clientWidth;
  const name = (el) => el.tagName.toLowerCase() + [...el.classList].map((c) => "." + c).join("");
  const found = [];
  if (document.documentElement.scrollWidth > width) {
    found.push(`the page is ${document.documentElement.scrollWidth} px wide in ${width} px`);
  }
  const focus = document.activeElement;
  const nav = document.querySelector(".app-nav");
  if (focus && focus !== document.body && nav && !nav.contains(focus) && !focus.closest("dialog")) {
    const a = focus.getBoundingClientRect();
    const b = nav.getBoundingClientRect();
    if (a.bottom > b.top && a.top < b.bottom && a.right > b.left && a.left < b.right) {
      found.push(`the nav covers the focused ${name(focus)}`);
    }
  }
  for (const el of document.querySelectorAll("body *")) {
    const box = el.getBoundingClientRect();
    if (box.width > 1 && box.height > 1 && (box.left < -0.5 || box.right > width + 0.5)) {
      found.push(`${name(el)} spans ${Math.round(box.left)} to ${Math.round(box.right)} px`);
    }
    const overflow = getComputedStyle(el).overflowX;
    if ((overflow === "auto" || overflow === "scroll") && el.scrollWidth > el.clientWidth) {
      found.push(`${name(el)} scrolls sideways`);
    }
  }
  return found;
})()"#,
    )
    .await
}

/// Fails if anything sticks out sideways or scrolls sideways, or if the nav
/// covers the focused element. Saves a screenshot named after `what` if so.
pub async fn assert_fits(tab: &Tab, what: &str) -> Result<()> {
    let found = fit_problems(tab).await?;
    if found.is_empty() {
        return Ok(());
    }
    let width: u32 = tab.eval("document.documentElement.clientWidth").await?;
    let shot = tab.screenshot(what).await?;
    Err(Error::new(format!(
        "{what} doesn't fit {width} px:\n  {}\n  screenshot: {}",
        found.join("\n  "),
        shot.display()
    )))
}

/// Checks every request went to the static server or was answered from a
/// fixture. (A request to anything else is failed by the harness, and
/// `Session::close` reports it.)
pub(crate) fn assert_static_or_fixture(log: &NetworkLog, server: &StaticServer) {
    let origin = format!("{}/", server.origin());
    let elsewhere: Vec<_> = log
        .requests()
        .into_iter()
        .filter(|request| match request.answer {
            Answer::Server => !request.url.starts_with(&origin),
            Answer::Fixture | Answer::Preflight => false,
            Answer::Blocked => true,
        })
        .collect();
    assert!(
        elsewhere.is_empty(),
        "requests that went neither to the static server nor to a fixture: {elsewhere:#?}"
    );
}

/// Picks the store whose name starts the header picker's list for `filter`.
pub(crate) async fn pick_store(tab: &Tab, filter: &str, name: &str) -> Result<()> {
    tab.click(".store-button").await?;
    tab.wait_for("document.querySelector('dialog.picker').open")
        .await?;
    tab.page()
        .find_element("#store-filter")
        .await?
        .click()
        .await?
        .type_str(filter)
        .await?;
    tab.wait_for_text(".picker-list li:first-child button", name)
        .await?;
    tab.click(".picker-list li:first-child button").await?;
    tab.wait_for_text(".store-button", &format!("I'm at {name}"))
        .await
}
