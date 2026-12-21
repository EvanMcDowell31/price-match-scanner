//! The scan screen (T33): flows 1, 2 and 8, the negative scan and typed fallback (docs/PLAN.md 7.3, A4).
//!
//! The camera is Chromium's fake device playing a Y4M file that pms-testkit
//! draws: a label on grey, drifting a little, with noise. The app sees a
//! 1280 x 720 stream; the tests show it on a landscape phone (844 x 390),
//! where the guide box holds the whole label. Before the app loads, a script
//! records every stream getUserMedia hands out, so a test can check each
//! track ended, and catches the scan result the moment it appears (a
//! retail code moves on to its product at once).

#![allow(
    clippy::unwrap_used,
    reason = "test setup: a failure here is the test's failure"
)]

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::page::AddScriptToEvaluateOnNewDocumentParams;
use pms_core::{Gtin14, Lookup, classify, normalize};
use pms_e2e::{Error, Launch, Result, Session, StaticServer, Tab};
use pms_testkit::corpus::clutter;
use pms_testkit::y4m::{HEIGHT, WIDTH, default_digits, fake_camera_frame, write_y4m};
use pms_testkit::{Encoded, Symbology, encode, encode_skipping_check_digit_validation};
use serde::Deserialize;

use crate::shell::{assert_only_static_server, wait_for_screen};
use crate::support::TempDir;

/// Frames per fake camera file: a 30 fps loop of two thirds of a second.
const FRAMES: u32 = 20;

/// How long a scan may take, from the tap to the product screen.
const SCAN_WAIT: Duration = Duration::from_secs(20);

/// How long a code that must not be accepted is watched (plan A4).
const NO_ACCEPT: Duration = Duration::from_secs(6);

/// Records the streams getUserMedia hands out, and the scan result.
const RECORDER: &str = r#"(() => {
  globalThis.__pmsStreams = [];
  const devices = navigator.mediaDevices;
  if (devices) {
    const open = devices.getUserMedia.bind(devices);
    devices.getUserMedia = async (constraints) => {
      globalThis.__pmsConstraints = JSON.stringify(constraints);
      const stream = await open(constraints);
      globalThis.__pmsStreams.push(stream);
      return stream;
    };
  }
  new MutationObserver(() => {
    const result = document.querySelector(".scan-result");
    if (result && !globalThis.__pmsResult) {
      globalThis.__pmsResult = {
        gtin: result.dataset.gtin,
        format: result.dataset.format,
        reads: Number(result.dataset.reads),
        decoder: result.dataset.decoder ?? null,
        text: result.textContent.trim(),
      };
    }
  }).observe(document, { subtree: true, childList: true, attributes: true });
})();"#;

/// Takes BarcodeDetector away, so the worker decodes whatever the
/// browser has.
const NO_DETECTOR: &str = "delete globalThis.BarcodeDetector;";

/// The book's note on its product screen, once it shows.
const BOOK_NOTE: &str = "document.querySelector('.product-note')?.textContent\
                         .toLowerCase().includes('book, not looked up')";

/// Keeps every worker the page starts, so a test can kill one.
const WORKERS: &str = r#"(() => {
  globalThis.__pmsWorkers = [];
  const Real = globalThis.Worker;
  globalThis.Worker = class extends Real {
    constructor(url, options) {
      super(url, options);
      globalThis.__pmsWorkers.push(this);
    }
  };
})();"#;

/// Kills the newest worker as a crash shows to the page: an error event.
async fn kill_worker(tab: &Tab) -> Result<()> {
    tab.run("globalThis.__pmsWorkers.at(-1).dispatchEvent(new ErrorEvent('error', { message: 'killed by the test' }))")
        .await
}

/// The scan result the recorder caught.
#[derive(Debug, Deserialize)]
struct Caught {
    gtin: String,
    format: String,
    reads: u32,
    decoder: Option<String>,
    text: String,
}

/// A fake camera file in `dir`: `frames` drawn by `frame`.
fn camera_file(
    dir: &TempDir,
    name: &str,
    frame: impl Fn(u32) -> std::result::Result<image::GrayImage, pms_testkit::Error>,
) -> PathBuf {
    let path = dir.path().join(format!("{name}.y4m"));
    let mut out = BufWriter::new(File::create(&path).unwrap());
    write_y4m(&mut out, (0..FRAMES).map(frame)).unwrap();
    path
}

/// The fake camera showing `encoded`.
fn label_file(dir: &TempDir, name: &str, encoded: &Encoded) -> PathBuf {
    camera_file(dir, name, |index| fake_camera_frame(encoded, 7, index))
}

/// The key the app should reach for `digits` read as `symbology`.
fn key(symbology: Symbology, digits: &str) -> Gtin14 {
    let symbology = match symbology {
        Symbology::Ean13 => pms_core::Symbology::Ean13,
        Symbology::Ean8 => pms_core::Symbology::Ean8,
        Symbology::UpcA => pms_core::Symbology::UpcA,
        Symbology::UpcE => pms_core::Symbology::UpcE,
    };
    normalize(digits, Some(symbology)).unwrap()
}

/// `body` with its GS1 check digit.
fn with_check(body: &str) -> String {
    let digits: Vec<u8> = body.bytes().map(|b| b - b'0').collect();
    format!("{body}{}", pms_core::check_digit(&digits))
}

/// `text` as a JavaScript string literal.
fn js(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

/// Opens the scan screen on a landscape phone, with `scripts` run before
/// the app's own.
async fn open_scan(session: &Session, server: &StaticServer, scripts: &[&str]) -> Result<Tab> {
    let tab = session.open("about:blank").await?;
    for script in scripts {
        tab.page()
            .execute(AddScriptToEvaluateOnNewDocumentParams::new(*script))
            .await?;
    }
    tab.page()
        .execute(SetDeviceMetricsOverrideParams::new(844, 390, 1.0, true))
        .await?;
    tab.goto(&server.url("#/scan")).await?;
    wait_for_screen(&tab, "Scan").await?;
    Ok(tab)
}

/// Taps Start camera.
async fn start_camera(tab: &Tab) -> Result<()> {
    tab.wait_for_text(".scan-toggle", "Start camera").await?;
    tab.click(".scan-toggle").await
}

/// Waits for an accepted code to open its product, and returns what the
/// scan screen showed for it.
async fn scanned(tab: &Tab) -> Result<Caught> {
    tab.wait_for_within("location.hash.startsWith('#/p/')", SCAN_WAIT)
        .await?;
    wait_for_screen(tab, "Product").await?;
    tab.eval("globalThis.__pmsResult").await
}

/// Every track the page opened, with its state.
async fn tracks(tab: &Tab) -> Result<Vec<String>> {
    tab.eval("globalThis.__pmsStreams.flatMap((stream) => stream.getTracks()).map((track) => track.readyState)")
        .await
}

/// Fails unless the page opened a camera and every track of it has ended.
async fn assert_camera_off(tab: &Tab, when: &str) -> Result<()> {
    let states = tracks(tab).await?;
    if states.is_empty() || states.iter().any(|state| state != "ended") {
        return Err(Error::new(format!(
            "{when}: the camera's tracks are {states:?}"
        )));
    }
    Ok(())
}

/// Watches the scan screen for `limit`: whether a code was accepted (a
/// result shown, or a product opened). Resolves early on an accept.
async fn accepted_within(tab: &Tab, limit: Duration) -> Result<bool> {
    tab.eval(&format!(
        r##"new Promise((resolve) => {{
  const accepted = () => Boolean(document.querySelector(".scan-result")) || location.hash.startsWith("#/p/");
  if (accepted()) {{ resolve(true); return; }}
  const observer = new MutationObserver(() => {{ if (accepted()) finish(true); }});
  const timer = setTimeout(() => finish(false), {ms});
  function finish(found) {{ observer.disconnect(); clearTimeout(timer); resolve(found); }}
  observer.observe(document, {{ subtree: true, childList: true, attributes: true }});
}})"##,
        ms = limit.as_millis()
    ))
    .await
}

/// Types `code` into typed entry and taps Look up.
async fn type_code(tab: &Tab, code: &str) -> Result<()> {
    tab.run(&format!(
        r##"(() => {{
  const field = document.querySelector("#scan-code");
  field.value = {code};
  field.dispatchEvent(new Event("input", {{ bubbles: true }}));
}})()"##,
        code = js(code)
    ))
    .await?;
    tab.click(".scan-typed button[type='submit']").await
}

/// Flow 1 for one format: tap, two reads, the camera off, the product.
async fn scans(symbology: Symbology) -> Result<()> {
    let dir = TempDir::new("scan");
    let digits = default_digits(symbology);
    let clip = label_file(&dir, symbology.name(), &encode(symbology, digits).unwrap());
    let server = StaticServer::dist().await?;
    let session = Launch::new()
        .fake_camera(&clip)
        .open_sources_not_found()
        .start(&server)
        .await?;
    let tab = open_scan(&session, &server, &[RECORDER, NO_DETECTOR]).await?;
    tab.wait_for("document.querySelector('.scan')?.dataset.decoder === 'worker'")
        .await?;
    start_camera(&tab).await?;

    let caught = scanned(&tab).await?;
    let gtin = key(symbology, digits);
    assert_eq!(caught.gtin, gtin.as_str(), "{caught:?}");
    assert!(caught.reads >= 2, "{caught:?}");
    assert_eq!(caught.decoder.as_deref(), Some("worker"));
    assert_eq!(
        caught.format,
        match symbology {
            Symbology::Ean13 => "ean_13",
            Symbology::Ean8 => "ean_8",
            Symbology::UpcA => "upc_a",
            Symbology::UpcE => "upc_e",
        }
    );
    assert!(caught.text.contains(digits), "{caught:?}");
    let hash: String = tab.eval("location.hash").await?;
    assert_eq!(hash, format!("#/p/{gtin}"));
    assert_camera_off(&tab, "after the accept").await?;
    // The constraints of plan 2.4.
    let asked: serde_json::Value =
        serde_json::from_str(&tab.eval::<String>("globalThis.__pmsConstraints").await?).unwrap();
    assert_eq!(
        asked,
        serde_json::json!({
            "video": {
                "facingMode": { "ideal": "environment" },
                "width": { "ideal": 1280 },
                "height": { "ideal": 720 },
            },
            "audio": false,
        })
    );

    tab.assert_clean().await?;
    let log = session.close().await?;
    crate::support::assert_static_or_fixture(&log, &server);
    Ok(())
}

#[tokio::test]
async fn flow_1_scans_an_ean_13() -> Result<()> {
    scans(Symbology::Ean13).await
}

#[tokio::test]
async fn flow_1_scans_an_ean_8() -> Result<()> {
    scans(Symbology::Ean8).await
}

#[tokio::test]
async fn flow_1_scans_a_upc_a() -> Result<()> {
    scans(Symbology::UpcA).await
}

#[tokio::test]
async fn flow_1_scans_a_upc_e() -> Result<()> {
    scans(Symbology::UpcE).await
}

/// A scanned book opens its product screen, as a typed one does.
#[tokio::test]
async fn a_scanned_book_opens_its_screen() -> Result<()> {
    let dir = TempDir::new("scan");
    let clip = label_file(
        &dir,
        "book",
        &encode(Symbology::Ean13, "9780306406157").unwrap(),
    );
    let server = StaticServer::dist().await?;
    let session = Launch::new().fake_camera(&clip).start(&server).await?;
    let tab = open_scan(&session, &server, &[RECORDER, NO_DETECTOR]).await?;
    start_camera(&tab).await?;

    let caught = scanned(&tab).await?;
    assert_eq!(caught.gtin, "09780306406157", "{caught:?}");
    let hash: String = tab.eval("location.hash").await?;
    assert_eq!(hash, "#/p/09780306406157");
    tab.wait_for(BOOK_NOTE).await?;
    assert_camera_off(&tab, "after the book").await?;

    tab.assert_clean().await?;
    // A book is looked up nowhere.
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn flow_2_a_denied_camera_leaves_typed_entry() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new()
        .deny_camera()
        .open_sources_not_found()
        .start(&server)
        .await?;
    let tab = open_scan(&session, &server, &[RECORDER]).await?;
    start_camera(&tab).await?;

    tab.wait_for("document.querySelector('.scan-status')?.textContent.includes('Settings › Safari › Camera')")
        .await?;
    tab.wait_for("document.activeElement?.id === 'scan-code'")
        .await?;
    let camera: String = tab
        .eval("document.querySelector('.scan').dataset.camera")
        .await?;
    assert_eq!(camera, "off");
    assert_eq!(tracks(&tab).await?, Vec::<String>::new());

    // Typed as a user types it, and sent with the keyboard's Go.
    tab.page()
        .find_element("#scan-code")
        .await?
        .type_str("036000291452")
        .await?
        .press_key("Enter")
        .await?;
    wait_for_screen(&tab, "Product").await?;
    let hash: String = tab.eval("location.hash").await?;
    assert_eq!(hash, "#/p/00036000291452");

    tab.assert_clean().await?;
    let log = session.close().await?;
    crate::support::assert_static_or_fixture(&log, &server);
    Ok(())
}

/// A BarcodeDetector that reads `formats` and finds the EAN-13
/// 4006381333931 in every frame; it counts its calls.
fn detector_stub(formats: &[&str]) -> String {
    format!(
        r#"globalThis.BarcodeDetector = class {{
  static async getSupportedFormats() {{ return {formats}; }}
  constructor(options) {{ this.formats = options?.formats ?? []; }}
  async detect(source) {{
    globalThis.__pmsDetects = (globalThis.__pmsDetects ?? 0) + 1;
    return [{{ rawValue: "4006381333931", format: "ean_13", boundingBox: {{}}, cornerPoints: [] }}];
  }}
}};"#,
        formats = serde_json::to_string(formats).unwrap()
    )
}

#[tokio::test]
async fn flow_8_the_native_detector_only_with_all_four_formats() -> Result<()> {
    let dir = TempDir::new("scan");
    let upc_a = default_digits(Symbology::UpcA);
    let clip = label_file(&dir, "upc-a", &encode(Symbology::UpcA, upc_a).unwrap());
    let server = StaticServer::dist().await?;
    let session = Launch::new()
        .fake_camera(&clip)
        .open_sources_not_found()
        .start(&server)
        .await?;

    // All four: the stub reads, and its code wins over the camera's.
    let all = detector_stub(&["qr_code", "ean_13", "ean_8", "upc_a", "upc_e"]);
    let tab = open_scan(&session, &server, &[RECORDER, &all]).await?;
    tab.wait_for("document.querySelector('.scan')?.dataset.decoder === 'native'")
        .await?;
    start_camera(&tab).await?;
    let caught = scanned(&tab).await?;
    assert_eq!(caught.gtin, "04006381333931", "{caught:?}");
    assert_eq!(caught.decoder.as_deref(), Some("native"));
    assert!(caught.reads >= 2, "{caught:?}");
    let detects: u32 = tab.eval("globalThis.__pmsDetects ?? 0").await?;
    assert!(detects >= 2, "{detects} detects");
    assert_camera_off(&tab, "after a native accept").await?;
    tab.assert_clean().await?;

    // No upc_a (as Apple's Vision lists it): the worker reads the camera.
    let three = detector_stub(&["qr_code", "ean_13", "ean_8", "upc_e"]);
    let tab = open_scan(&session, &server, &[RECORDER, &three]).await?;
    tab.wait_for("document.querySelector('.scan')?.dataset.decoder === 'worker'")
        .await?;
    start_camera(&tab).await?;
    let caught = scanned(&tab).await?;
    assert_eq!(
        caught.gtin,
        key(Symbology::UpcA, upc_a).as_str(),
        "{caught:?}"
    );
    assert_eq!(caught.decoder.as_deref(), Some("worker"));
    let detects: u32 = tab.eval("globalThis.__pmsDetects ?? 0").await?;
    assert_eq!(detects, 0);
    assert_camera_off(&tab, "after a worker accept").await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    crate::support::assert_static_or_fixture(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a_dead_worker_is_replaced_quietly_once() -> Result<()> {
    let dir = TempDir::new("scan");
    let digits = default_digits(Symbology::Ean13);
    let clip = label_file(&dir, "ean-13", &encode(Symbology::Ean13, digits).unwrap());
    let server = StaticServer::dist().await?;
    let session = Launch::new()
        .fake_camera(&clip)
        .open_sources_not_found()
        .start(&server)
        .await?;
    let tab = open_scan(&session, &server, &[RECORDER, NO_DETECTOR, WORKERS]).await?;
    tab.wait_for("document.querySelector('.scan')?.dataset.decoder === 'worker'")
        .await?;
    let status = "document.querySelector('.scan-status').textContent.trim()";
    let idle: String = tab.eval(status).await?;

    // The first death: a new worker, and not a word about it.
    kill_worker(&tab).await?;
    tab.wait_for("globalThis.__pmsWorkers.length === 2").await?;
    assert_eq!(tab.eval::<String>(status).await?, idle);
    let decoder: String = tab
        .eval("document.querySelector('.scan').dataset.decoder")
        .await?;
    assert_eq!(decoder, "worker");

    // The second: the plain message, and typed entry takes the focus.
    kill_worker(&tab).await?;
    tab.wait_for_text(
        ".scan-status",
        "The barcode reader stopped working. Tap Start camera to try again, or type the number under the barcode below.",
    )
    .await?;
    tab.wait_for("document.activeElement?.id === 'scan-code'")
        .await?;

    // A tap tries a new worker, and it reads.
    start_camera(&tab).await?;
    let caught = scanned(&tab).await?;
    assert_eq!(caught.gtin, key(Symbology::Ean13, digits).as_str());
    let workers: u32 = tab.eval("globalThis.__pmsWorkers.length").await?;
    assert_eq!(workers, 3);
    assert_camera_off(&tab, "after the accept").await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    crate::support::assert_static_or_fixture(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a4_clutter_is_never_accepted() -> Result<()> {
    let dir = TempDir::new("scan");
    let clip = camera_file(&dir, "clutter", |index| {
        Ok(clutter(100 + u64::from(index), WIDTH, HEIGHT))
    });
    let server = StaticServer::dist().await?;
    let session = Launch::new().fake_camera(&clip).start(&server).await?;
    let tab = open_scan(&session, &server, &[RECORDER, NO_DETECTOR]).await?;
    start_camera(&tab).await?;
    tab.wait_for("document.querySelector('.scan')?.dataset.camera === 'live'")
        .await?;

    assert!(
        !accepted_within(&tab, NO_ACCEPT).await?,
        "clutter was accepted"
    );
    let frames: u32 = tab
        .eval("Number(document.querySelector('.scan').dataset.frames)")
        .await?;
    assert!(frames > 10, "only {frames} frames were decoded");
    // 4 s without a read: the hint. 10 s: typed entry takes the focus.
    tab.wait_for_text(
        ".scan-status",
        "Move the phone back a little and let the barcode fill the box.",
    )
    .await?;
    tab.wait_for("document.activeElement?.id === 'scan-code'")
        .await?;

    // Leaving the screen stops the camera.
    tab.click("nav a[href='#/purchases']").await?;
    wait_for_screen(&tab, "Purchases").await?;
    assert_camera_off(&tab, "after leaving the scan screen").await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a4_a_wrong_check_digit_is_never_accepted() -> Result<()> {
    let dir = TempDir::new("scan");
    // 4006381333931 with its last digit off by one.
    let wrong = encode_skipping_check_digit_validation(Symbology::Ean13, "4006381333932").unwrap();
    let clip = label_file(&dir, "wrong-check", &wrong);
    let server = StaticServer::dist().await?;
    let session = Launch::new().fake_camera(&clip).start(&server).await?;
    let tab = open_scan(&session, &server, &[RECORDER, NO_DETECTOR]).await?;
    start_camera(&tab).await?;
    tab.wait_for("document.querySelector('.scan')?.dataset.camera === 'live'")
        .await?;

    assert!(
        !accepted_within(&tab, NO_ACCEPT).await?,
        "a wrong check digit was accepted"
    );
    let (frames, reads): (u32, u32) = tab
        .eval("[Number(document.querySelector('.scan').dataset.frames), Number(document.querySelector('.scan').dataset.reads)]")
        .await?;
    assert!(frames > 10, "only {frames} frames were decoded");
    assert_eq!(reads, 0);

    // The page going out of view stops the camera; it stays off.
    tab.run(
        r#"Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
document.dispatchEvent(new Event("visibilitychange"));"#,
    )
    .await?;
    tab.wait_for("document.querySelector('.scan').dataset.camera === 'off'")
        .await?;
    assert_camera_off(&tab, "after the page was hidden").await?;
    tab.wait_for_text(".scan-toggle", "Start camera").await?;

    tab.assert_clean().await?;
    let log = session.close().await?;
    assert_only_static_server(&log, &server);
    Ok(())
}

#[tokio::test]
async fn a4_typed_books_coupons_and_store_codes() -> Result<()> {
    let server = StaticServer::dist().await?;
    let session = Launch::new()
        .open_sources_not_found()
        .start(&server)
        .await?;
    let tab = open_scan(&session, &server, &[RECORDER]).await?;

    // A book opens its screen as a retail code does: its note, then the
    // stores to check and a price found.
    type_code(&tab, "9780306406157").await?;
    wait_for_screen(&tab, "Product").await?;
    let hash: String = tab.eval("location.hash").await?;
    assert_eq!(hash, "#/p/09780306406157");
    tab.wait_for(BOOK_NOTE).await?;
    tab.wait_for_selector("#product-price").await?;
    tab.click("nav a[href='#/scan']").await?;
    wait_for_screen(&tab, "Scan").await?;

    let refused = |code: &str| match classify(&normalize(code, None).unwrap()).lookup() {
        Lookup::Refuse(why) => why.to_owned(),
        other => panic!("{code}: {other:?}"),
    };
    for code in [
        // A coupon.
        with_check("991234567890"),
        // A store's own or by-weight code, UPC and EAN-13.
        with_check("21234567890"),
        with_check("201234567890"),
    ] {
        type_code(&tab, &code).await?;
        let expected = refused(&code);
        tab.wait_for_text(".scan-message", &expected).await?;
    }
    let hash: String = tab.eval("location.hash").await?;
    assert_eq!(hash, "#/scan");

    // Eight digits ask, and never guess.
    type_code(&tab, "04252614").await?;
    tab.wait_for_text(".scan-eight legend", "Small-package UPC-E or EAN-8?")
        .await?;
    tab.click(".scan-eight button:first-of-type").await?;
    wait_for_screen(&tab, "Product").await?;
    let hash: String = tab.eval("location.hash").await?;
    assert_eq!(hash, "#/p/00042100005264");
    assert_eq!(tracks(&tab).await?, Vec::<String>::new());

    tab.assert_clean().await?;
    let log = session.close().await?;
    crate::support::assert_static_or_fixture(&log, &server);
    Ok(())
}
