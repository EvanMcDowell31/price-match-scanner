//! The decoder worker in headless Chromium: a sample of Corpus S sent
//! through the real worker protocol (an `ImageBitmap` posted to the worker,
//! one reply back), timed in the page with `performance.now()`.
//!
//! The run copies the built site (`cargo xtask dist`) into a temp folder,
//! adds a blank page and the sample's frames, and serves that folder with
//! pms-e2e's static server. Nothing is written to `dist/` or `web/`. The
//! page's script is [`SETUP`], run through the harness like its own waits.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use pms_decoder::{DecodeOptions, Decoded, decode_luma};
use pms_e2e::{Launch, Session, StaticServer};
use pms_testkit::CorpusS;
use pms_testkit::corpus::TOTAL_FRAMES;
use serde::{Deserialize, Serialize};

use crate::metrics::{Mode, Named};
use crate::report::WasmRun;
use crate::stats::Timing;

/// Every 11th frame from frame 0: 500 of the 5,500, of every kind.
pub const SAMPLE_STEP: usize = 11;
/// The first frames of the sample are sent once more before the timed run,
/// and not counted, while the worker's wasm compiles and warms up.
pub const WARMUP_FRAMES: usize = 5;
/// Frames per call into the page.
const BATCH: usize = 25;
const MOUNT: &str = "/bench/";
const PAGE: &str = "bench.html";
const PAGE_HTML: &str = "<!doctype html>\n<html lang=\"en\">\n<meta charset=\"utf-8\">\n\
<title>pms-bench</title>\n<p>Decoder gate G1: the worker in headless Chromium.</p>\n</html>\n";

/// Starts the worker and waits for its "ready", then defines
/// `pmsBench.protocol()`, which sends "ping" and another string, and
/// `pmsBench.batch(frames)`: for each frame, fetch its grey bytes, make an
/// `ImageData`, and for each TryHarder value in `order` make an
/// `ImageBitmap`, post it (transferred) and wait for the reply. The round
/// trip runs from just before `postMessage` to the reply's `message` event.
const SETUP: &str = r#"(async () => {
  const worker = new Worker("./decoder-worker.js", { type: "module" });
  const pending = new Map();
  let failed = null;
  const ready = new Promise((resolve, reject) => {
    worker.onerror = (event) => {
      failed = new Error("the worker failed: " + (event.message || "no message"));
      reject(failed);
      for (const waiting of pending.values()) waiting.reject(failed);
      pending.clear();
    };
    worker.onmessage = (event) => {
      const now = performance.now();
      if (event.data === "ready") { resolve(); return; }
      const key = typeof event.data === "string" ? event.data : event.data.id;
      const waiting = pending.get(key);
      if (waiting) { pending.delete(key); waiting.resolve({ now, reply: event.data }); }
    };
  });
  let nextId = 1;
  async function image(frame) {
    const response = await fetch(`./frames/${frame.index}.grey`);
    if (!response.ok) throw new Error(`frame ${frame.index}: HTTP ${response.status}`);
    const grey = new Uint8Array(await response.arrayBuffer());
    if (grey.length !== frame.width * frame.height) throw new Error(`frame ${frame.index}: ${grey.length} bytes`);
    const rgba = new Uint8ClampedArray(grey.length * 4);
    for (let i = 0; i < grey.length; i++) {
      rgba[4 * i] = grey[i];
      rgba[4 * i + 1] = grey[i];
      rgba[4 * i + 2] = grey[i];
      rgba[4 * i + 3] = 255;
    }
    return new ImageData(rgba, frame.width, frame.height);
  }
  async function send(data, tryHarder) {
    if (failed) throw failed;
    const bitmap = await createImageBitmap(data);
    const id = nextId++;
    const answered = new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
    const start = performance.now();
    worker.postMessage({ id, bitmap, tryHarder }, [bitmap]);
    const { now, reply } = await answered;
    return {
      roundTripMs: now - start,
      workerMs: typeof reply.ms === "number" ? reply.ms : null,
      text: typeof reply.text === "string" ? reply.text : null,
      symbology: typeof reply.symbology === "string" ? reply.symbology : null,
      error: typeof reply.error === "string" ? reply.error : null,
    };
  }
  function answer(key, message) {
    if (failed) throw failed;
    const got = new Promise((resolve, reject) => pending.set(key, { resolve, reject }));
    worker.postMessage(message);
    const late = new Promise((_, reject) =>
      setTimeout(() => reject(new Error(`no reply to ${JSON.stringify(message)}`)), 5000));
    return Promise.race([got, late]);
  }
  window.pmsBench = {
    async protocol() {
      const ping = (await answer("ping", "ping")).reply;
      // Another string is a malformed request: an error reply with id NaN.
      const other = (await answer(NaN, "hello")).reply;
      return {
        ping: ping === "ping",
        otherString: Number.isNaN(other.id) && typeof other.error === "string" ? other.error : null,
      };
    },
    async batch(frames) {
      const out = [];
      for (const frame of frames) {
        const data = await image(frame);
        for (const tryHarder of frame.order) {
          out.push({ index: frame.index, tryHarder, ...(await send(data, tryHarder)) });
        }
      }
      return out;
    },
  };
  await ready;
  return true;
})()"#;

/// A frame as the page gets it.
#[derive(Clone, Debug, Serialize)]
struct PageFrame {
    index: usize,
    width: u32,
    height: u32,
    /// TryHarder values in the order sent. The first decode of a frame is
    /// the one the alternate schedule uses, as in the native run.
    order: [bool; 2],
}

/// One reply, as the page measured it.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageResult {
    index: usize,
    try_harder: bool,
    round_trip_ms: f64,
    worker_ms: Option<f64>,
    text: Option<String>,
    symbology: Option<String>,
    error: Option<String>,
}

/// What the worker answered to "ping" and to another string.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtocolCheck {
    ping: bool,
    /// The error reply's text, when it came with id NaN.
    other_string: Option<String>,
}

/// A temp folder, deleted on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn create() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!("pms-bench-{}", std::process::id()));
        // Left by an earlier run that had the same process id.
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("frames")).map_err(|e| io(&path, &e))?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn io(path: &Path, err: &std::io::Error) -> String {
    tidy(&format!("{}: {err}", path.display()))
}

/// `text` with the home folder written as `~`, so no report names it.
pub fn tidy(text: &str) -> String {
    match std::env::var_os("HOME").and_then(|h| h.into_string().ok()) {
        Some(home) if !home.is_empty() => text.replace(&home, "~"),
        _ => text.to_owned(),
    }
}

/// The sample's corpus indices.
pub fn sample() -> Vec<usize> {
    (0..TOTAL_FRAMES).step_by(SAMPLE_STEP).collect()
}

/// Runs the sample through the worker of the site built in `dist`.
/// `progress` gets the number of frames done.
pub fn run(seed: u64, dist: &Path, progress: impl FnMut(usize)) -> Result<WasmRun, String> {
    let dir = TempDir::create()?;
    let (decoder_wasm, decoder_wasm_bytes) = copy_site(dist, &dir.0)?;
    std::fs::write(dir.0.join(PAGE), PAGE_HTML).map_err(|e| io(&dir.0, &e))?;

    let corpus = CorpusS::new(seed);
    let indices = sample();
    let mut frames = Vec::with_capacity(indices.len());
    let mut native: HashMap<(usize, bool), Option<Decoded>> = HashMap::new();
    for &index in &indices {
        let frame = corpus.frame(index).map_err(|e| e.to_string())?;
        let (width, height) = frame.image.dimensions();
        let luma = frame.image.as_raw();
        let path = dir.0.join("frames").join(format!("{index}.grey"));
        std::fs::write(&path, luma).map_err(|e| io(&path, &e))?;
        for try_harder in [false, true] {
            let decoded = decode_luma(width, height, luma, DecodeOptions { try_harder });
            native.insert((index, try_harder), decoded);
        }
        let first = Mode::Alternate.try_harder(index);
        frames.push(PageFrame {
            index,
            width,
            height,
            order: [first, !first],
        });
    }
    let warmup: Vec<PageFrame> = frames.iter().take(WARMUP_FRAMES).cloned().collect();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let Driven {
        browser,
        protocol,
        results,
        problems,
    } = runtime.block_on(in_browser(&dir.0, &frames, &warmup, progress))?;

    let mut run = WasmRun {
        browser,
        decoder_wasm,
        decoder_wasm_bytes,
        sample: format!(
            "every {SAMPLE_STEP}th Corpus S frame from frame 0, each sent with TryHarder off and \
             on (the alternate schedule's value first), after {WARMUP_FRAMES} warm-up frames \
             sent both ways and not counted"
        ),
        frames: frames.len(),
        requests: results.len(),
        warmup_requests: 2 * warmup.len(),
        round_trip: Vec::new(),
        worker: Vec::new(),
        same_as_native: 0,
        differ_from_native: Vec::new(),
        ping: protocol.ping,
        other_string_reply: protocol.other_string.clone(),
        errors: problems.iter().map(|p| tidy(p)).collect(),
    };
    if !protocol.ping {
        run.errors
            .push("the worker didn't answer \"ping\" with \"ping\"".to_owned());
    }
    if protocol.other_string.is_none() {
        run.errors
            .push("a string other than \"ping\" didn't get an error reply with id NaN".to_owned());
    }
    for mode in Mode::ALL {
        let used: Vec<&PageResult> = results
            .iter()
            .filter(|r| r.try_harder == mode.try_harder(r.index))
            .collect();
        let round_trip: Vec<f64> = used.iter().map(|r| r.round_trip_ms).collect();
        let worker: Vec<f64> = used.iter().filter_map(|r| r.worker_ms).collect();
        run.round_trip.push(Named {
            name: mode.name().to_owned(),
            value: Timing::of(&round_trip),
        });
        run.worker.push(Named {
            name: mode.name().to_owned(),
            value: Timing::of(&worker),
        });
    }
    for r in &results {
        let what = format!(
            "frame {} TryHarder {}",
            r.index,
            if r.try_harder { "on" } else { "off" }
        );
        if let Some(error) = &r.error {
            run.errors.push(tidy(&format!("{what}: {error}")));
            continue;
        }
        let wasm = match (&r.text, &r.symbology) {
            (Some(text), Some(symbology)) => Some((text.as_str(), symbology.as_str())),
            _ => None,
        };
        let want = native
            .get(&(r.index, r.try_harder))
            .and_then(|d| d.as_ref())
            .map(|d| (d.text.as_str(), d.symbology.as_str()));
        if wasm == want && r.text.is_some() == r.symbology.is_some() {
            run.same_as_native += 1;
        } else {
            run.differ_from_native.push(format!(
                "{what}: wasm {:?} {:?}, native {want:?}",
                r.text, r.symbology
            ));
        }
    }
    let expected = frames.len() * 2;
    if results.len() != expected {
        run.errors
            .push(format!("{} replies for {expected} requests", results.len()));
    }
    Ok(run)
}

/// Copies the site's files (not folders) into `to`. Returns the decoder's
/// wasm file name and size.
fn copy_site(dist: &Path, to: &Path) -> Result<(String, u64), String> {
    if !dist.join("decoder-worker.js").is_file() {
        return Err(tidy(&format!(
            "no built site in {}: run `cargo xtask dist` first",
            dist.display()
        )));
    }
    let mut decoder = None;
    let entries = std::fs::read_dir(dist).map_err(|e| io(dist, &e))?;
    for entry in entries {
        let entry = entry.map_err(|e| io(dist, &e))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let bytes = std::fs::copy(&path, to.join(&name)).map_err(|e| io(&path, &e))?;
        if name.starts_with("pms_decoder_bg.") && name.ends_with(".wasm") {
            decoder = Some((name, bytes));
        }
    }
    decoder.ok_or_else(|| tidy(&format!("no pms_decoder_bg.*.wasm in {}", dist.display())))
}

/// What the browser's part brings back.
struct Driven {
    browser: String,
    protocol: ProtocolCheck,
    results: Vec<PageResult>,
    problems: Vec<String>,
}

/// The browser's part: start, check the protocol, warm up, run every batch,
/// close.
async fn in_browser(
    dir: &Path,
    frames: &[PageFrame],
    warmup: &[PageFrame],
    progress: impl FnMut(usize),
) -> Result<Driven, String> {
    let server = StaticServer::start(dir, MOUNT)
        .await
        .map_err(|e| e.to_string())?;
    let session = Launch::new()
        .start(&server)
        .await
        .map_err(|e| e.to_string())?;
    let driven = drive(&session, &server, frames, warmup, progress).await;
    let closed = session.close().await;
    let driven = driven?;
    closed.map_err(|e| e.to_string())?;
    Ok(driven)
}

async fn drive(
    session: &Session,
    server: &StaticServer,
    frames: &[PageFrame],
    warmup: &[PageFrame],
    mut progress: impl FnMut(usize),
) -> Result<Driven, String> {
    let browser = session
        .browser()
        .version()
        .await
        .map_err(|e| e.to_string())?
        .product;
    let tab = session
        .open(&server.url(PAGE))
        .await
        .map_err(|e| e.to_string())?;
    tab.eval::<bool>(SETUP).await.map_err(|e| e.to_string())?;
    let protocol: ProtocolCheck = tab
        .eval("window.pmsBench.protocol()")
        .await
        .map_err(|e| e.to_string())?;
    tab.eval::<Vec<PageResult>>(&batch(warmup)?)
        .await
        .map_err(|e| e.to_string())?;
    let mut results = Vec::with_capacity(frames.len() * 2);
    let mut done = 0;
    for chunk in frames.chunks(BATCH) {
        let replies: Vec<PageResult> = tab.eval(&batch(chunk)?).await.map_err(|e| e.to_string())?;
        results.extend(replies);
        done += chunk.len();
        progress(done);
    }
    let problems = tab.problems().await.map_err(|e| e.to_string())?;
    let mut listed = problems.csp_violations;
    listed.extend(problems.console_errors);
    Ok(Driven {
        browser,
        protocol,
        results,
        problems: listed,
    })
}

/// The page call for `frames`.
fn batch(frames: &[PageFrame]) -> Result<String, String> {
    let json = serde_json::to_string(frames).map_err(|e| e.to_string())?;
    Ok(format!("window.pmsBench.batch({json})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_is_500_frames_of_every_kind() {
        let s = sample();
        assert_eq!(s.len(), 500);
        assert_eq!(s.first(), Some(&0));
        assert!(s.iter().any(|&i| i >= pms_testkit::corpus::POSITIVE_FRAMES));
        let odd = s.iter().filter(|&&i| Mode::Alternate.try_harder(i)).count();
        assert_eq!(odd, 250, "half the sample gets TryHarder when alternating");
    }

    #[test]
    fn page_calls_are_json() {
        let call = batch(&[PageFrame {
            index: 11,
            width: 960,
            height: 360,
            order: [true, false],
        }])
        .unwrap();
        assert_eq!(
            call,
            r#"window.pmsBench.batch([{"index":11,"width":960,"height":360,"order":[true,false]}])"#
        );
    }

    #[test]
    fn the_home_folder_is_never_named() {
        if let Some(home) = std::env::var_os("HOME").and_then(|h| h.into_string().ok())
            && !home.is_empty()
        {
            assert_eq!(tidy(&format!("{home}/x")), "~/x");
        }
    }
}
