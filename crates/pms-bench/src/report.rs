//! The gate's verdict and the two report files.

use serde::Serialize;

use crate::metrics::{Bursts, Mode, ModeMetrics, Named, Negative};
use crate::rule::Rule;
use crate::stats::Timing;

/// Corpus S as run.
#[derive(Clone, Debug, Serialize)]
pub struct CorpusInfo {
    pub codes: usize,
    pub codes_per_symbology: usize,
    pub frames_with_code: usize,
    pub clean_frames: usize,
    pub degraded_frames: usize,
    pub degradations: Vec<&'static str>,
    pub clutter_frames: usize,
    pub wrong_check_digit_frames: usize,
    pub frame_size: [u32; 2],
    pub module_px: [u32; 2],
}

#[derive(Clone, Debug, Serialize)]
pub struct Rxing {
    pub version: &'static str,
    pub features: Vec<&'static str>,
    pub native_bench_extra_features: Vec<&'static str>,
}

/// The wasm run in headless Chromium.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Wasm {
    NotRun { reason: String },
    Run(Box<WasmRun>),
}

#[derive(Clone, Debug, Serialize)]
pub struct WasmRun {
    pub browser: String,
    /// The decoder build that ran: its file in the site, and its raw size
    /// (`cargo xtask dist` prints the gzip size against the budget).
    pub decoder_wasm: String,
    pub decoder_wasm_bytes: u64,
    pub sample: String,
    /// Frames in the sample, each sent with TryHarder off and on.
    pub frames: usize,
    /// Timed requests, and the warm-up requests sent before them.
    pub requests: usize,
    pub warmup_requests: usize,
    /// Page-timed: `postMessage` of the bitmap to the reply, per mode.
    pub round_trip: Vec<Named<Timing>>,
    /// The `ms` the worker reports, per mode.
    pub worker: Vec<Named<Timing>>,
    /// Replies equal to the native result for the same frame and mode.
    pub same_as_native: usize,
    pub differ_from_native: Vec<String>,
    /// After "ready": "ping" came back as "ping", and another string got
    /// this error reply with id NaN (`None`: it didn't).
    pub ping: bool,
    pub other_string_reply: Option<String>,
    /// Error replies, protocol misses, and errors the page logged.
    pub errors: Vec<String>,
}

/// One threshold.
#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub threshold: String,
    pub value: String,
    /// `None`: not measured in this run.
    pub pass: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub gate: &'static str,
    pub date: String,
    pub seed: u64,
    pub rxing: Rxing,
    pub cpu: String,
    pub reference: &'static str,
    pub corpus: CorpusInfo,
    pub schedule: Schedule,
    pub single_frame: Vec<ModeMetrics>,
    pub bursts: Vec<Bursts>,
    pub negative: Vec<Negative>,
    pub wasm: Wasm,
    pub tuning_note: &'static str,
    pub tuning: Vec<Try>,
    pub checks: Vec<Check>,
    pub verdict: &'static str,
}

/// How the streams were simulated, in words.
#[derive(Clone, Debug, Serialize)]
pub struct Schedule {
    pub try_harder: &'static str,
    pub accept_rule: &'static str,
    pub bursts: String,
    pub negative: String,
}

pub const REFERENCE: &str = "none: no reference decoder was run (the lead's call: nothing fetched \
from npm), so G1 gates on the absolute thresholds only";

/// A TryHarder scan tried while tuning, scored with TryHarder on alternate
/// frames.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Try {
    pub try_harder: &'static str,
    pub degraded_read_rate: f64,
    pub blur_read_rate: f64,
    /// In all 5,500 frames.
    pub misreads: usize,
    /// Of those, in the 4,500 frames with a code.
    pub misreads_in_frames_with_code: usize,
    /// What pms-decoder now does.
    pub chosen: bool,
}

pub const TUNING_NOTE: &str = "TryHarder scans tried while tuning, with seed 2026 and TryHarder \
on alternate frames: measured during development, not re-run by this gate. Each kept the clean \
frames at 100% read with 0 misreads, and had 0 wrong accepts in the bursts and the negative set \
under both readings. In these 360-row frames a middle band's rows are the first rows of the full \
scan, in the same order and binarised the same way, so a band can only lose reads and misreads \
against the full scan, never gain one.";

pub const TUNING: [Try; 6] = [
    Try {
        try_harder: "rxing's own: every row, then the frame turned by 90 degrees",
        degraded_read_rate: 0.949,
        blur_read_rate: 0.65,
        misreads: 7,
        misreads_in_frames_with_code: 3,
        chosen: false,
    },
    Try {
        try_harder: "every row, no turned retry",
        degraded_read_rate: 0.949,
        blur_read_rate: 0.65,
        misreads: 7,
        misreads_in_frames_with_code: 3,
        chosen: false,
    },
    Try {
        try_harder: "every row of the middle half, no turned retry",
        degraded_read_rate: 0.93,
        blur_read_rate: 0.498,
        misreads: 3,
        misreads_in_frames_with_code: 3,
        chosen: false,
    },
    Try {
        try_harder: "every row of the middle three fifths, no turned retry",
        degraded_read_rate: 0.949,
        blur_read_rate: 0.65,
        misreads: 4,
        misreads_in_frames_with_code: 3,
        chosen: true,
    },
    Try {
        try_harder: "every row of the middle 70%, no turned retry",
        degraded_read_rate: 0.949,
        blur_read_rate: 0.65,
        misreads: 5,
        misreads_in_frames_with_code: 3,
        chosen: false,
    },
    Try {
        try_harder: "rxing's own, on every 4th frame instead of every 2nd",
        degraded_read_rate: 0.9368,
        blur_read_rate: 0.552,
        misreads: 4,
        misreads_in_frames_with_code: 3,
        chosen: false,
    },
];

pub const WASM_MEDIAN_MS: f64 = 30.0;
pub const WASM_P95_MS: f64 = 80.0;

fn mode(single: &[ModeMetrics], m: Mode) -> Option<&ModeMetrics> {
    single.iter().find(|x| x.mode == m)
}

fn pct(x: Option<f64>) -> String {
    x.map_or_else(|| "n/a".to_owned(), |r| format!("{:.2}%", r * 100.0))
}

pub fn checks(
    single: &[ModeMetrics],
    bursts: &[Bursts],
    negative: &[Negative],
    wasm: &Wasm,
) -> Vec<Check> {
    let mut out = Vec::new();
    let clean: Vec<String> = Mode::ALL
        .iter()
        .filter_map(|m| mode(single, *m))
        .map(|x| {
            format!(
                "{}: {} read, {} misread",
                x.mode.name(),
                pct(x.clean.read_rate),
                x.clean.misread
            )
        })
        .collect();
    let clean_ok = Mode::ALL.iter().all(|m| {
        mode(single, *m).is_some_and(|x| x.clean.read == x.clean.frames && x.clean.misread == 0)
    });
    out.push(Check {
        name: "clean frames (TryHarder off, on and alternate)".into(),
        threshold: "100% read, 0 misreads".into(),
        value: clean.join("; "),
        pass: Some(clean_ok),
    });

    let alt = mode(single, Mode::Alternate);
    let degraded = alt.and_then(|a| a.degraded.read_rate);
    out.push(Check {
        name: "degraded read rate (TryHarder alternate)".into(),
        threshold: ">= 90%".into(),
        value: pct(degraded),
        pass: Some(degraded.is_some_and(|r| r >= 0.90)),
    });

    let per_1000 = alt.map(|a| a.misreads_per_1000);
    out.push(Check {
        name: "misreads per 1,000 frames (TryHarder alternate, every frame)".into(),
        threshold: "<= 1".into(),
        value: alt.map_or_else(
            || "n/a".into(),
            |a| {
                format!(
                    "{} ({} in {}; {} of them in the {} frames with a code)",
                    a.misreads_per_1000,
                    a.misreads,
                    a.frames,
                    a.clean.misread + a.degraded.misread,
                    a.clean.frames + a.degraded.frames
                )
            },
        ),
        pass: Some(per_1000.is_some_and(|r| r <= 1.0)),
    });

    let wrong: usize = bursts.iter().map(|b| b.wrong_accepts).sum();
    out.push(Check {
        name: "wrong accepts in the bursts, two-read rule (both readings)".into(),
        threshold: "0".into(),
        value: bursts
            .iter()
            .map(|b| format!("{}: {}", b.rule.name(), b.wrong_accepts))
            .collect::<Vec<_>>()
            .join("; "),
        pass: Some(!bursts.is_empty() && wrong == 0),
    });

    let neg: usize = negative
        .iter()
        .map(|n| n.clutter_accepts + n.wrong_digit_accepts)
        .sum();
    out.push(Check {
        name: "negative set accepts, two-read rule (both readings)".into(),
        threshold: "0".into(),
        value: negative
            .iter()
            .map(|n| {
                format!(
                    "{}: {} clutter, {} wrong digit",
                    n.rule.name(),
                    n.clutter_accepts,
                    n.wrong_digit_accepts
                )
            })
            .collect::<Vec<_>>()
            .join("; "),
        pass: Some(!negative.is_empty() && neg == 0),
    });

    let strict = bursts.iter().find(|b| b.rule == Rule::ConsecutiveFrames);
    let fta = strict.and_then(|b| b.frames_to_accept_median);
    out.push(Check {
        name: "median frames-to-accept (consecutive frames, the slower reading)".into(),
        threshold: "<= 6".into(),
        value: fta.map_or_else(|| "never".into(), |n| n.to_string()),
        pass: Some(fta.is_some_and(|n| n <= 6)),
    });

    let (median, p95) = match wasm {
        Wasm::Run(w) => {
            let alt = w
                .round_trip
                .iter()
                .find(|t| t.name == Mode::Alternate.name());
            (alt.map(|t| t.value.median_ms), alt.map(|t| t.value.p95_ms))
        }
        Wasm::NotRun { .. } => (None, None),
    };
    out.push(Check {
        name: "wasm in headless Chromium, median per frame (round trip, TryHarder alternate)"
            .into(),
        threshold: format!("<= {WASM_MEDIAN_MS} ms"),
        value: median.map_or_else(|| "not run".into(), |m| format!("{m} ms")),
        pass: median.map(|m| m <= WASM_MEDIAN_MS),
    });
    out.push(Check {
        name: "wasm in headless Chromium, p95 per frame (round trip, TryHarder alternate)".into(),
        threshold: format!("<= {WASM_P95_MS} ms"),
        value: p95.map_or_else(|| "not run".into(), |m| format!("{m} ms")),
        pass: p95.map(|m| m <= WASM_P95_MS),
    });
    if let Wasm::Run(w) = wasm {
        out.push(Check {
            name: "wasm worker replies match the native decoder".into(),
            threshold: "every reply, no errors".into(),
            value: format!(
                "{} of {}, {} errors",
                w.same_as_native,
                w.requests,
                w.errors.len()
            ),
            pass: Some(w.same_as_native == w.requests && w.errors.is_empty()),
        });
    }
    out
}

/// "pass" when every check passed, "fail" when any failed, otherwise
/// "incomplete" (a part wasn't run).
pub fn verdict(checks: &[Check]) -> &'static str {
    if checks.iter().any(|c| c.pass == Some(false)) {
        "fail"
    } else if checks.iter().all(|c| c.pass == Some(true)) {
        "pass"
    } else {
        "incomplete"
    }
}

/// The short Markdown report: the checks, the read rates, the timings.
pub fn markdown(r: &Report) -> String {
    let mut s = String::new();
    s.push_str(&format!("# Decoder gate G1, {}\n\n", r.date));
    s.push_str(&format!(
        "**Verdict: {}.** rxing {} ({}), Corpus S seed {}, {} frames, CPU {}. Reference \
         decoder: {}.\n\n",
        r.verdict.to_uppercase(),
        r.rxing.version,
        r.rxing.features.join(", "),
        r.seed,
        r.corpus.frames_with_code + r.corpus.clutter_frames + r.corpus.wrong_check_digit_frames,
        r.cpu,
        r.reference
    ));
    s.push_str("| Check | Threshold | Result | |\n|---|---|---|---|\n");
    for c in &r.checks {
        let mark = match c.pass {
            Some(true) => "pass",
            Some(false) => "**fail**",
            None => "not run",
        };
        s.push_str(&format!(
            "| {} | {} | {} | {mark} |\n",
            c.name, c.threshold, c.value
        ));
    }
    s.push_str("\n## Read rates by TryHarder mode\n\n");
    s.push_str(
        "| TryHarder | Clean | Degraded | Misreads / 1,000 | Native median | Native p95 |\n\
         |---|---|---|---|---|---|\n",
    );
    for m in &r.single_frame {
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} ms | {} ms |\n",
            m.mode.name(),
            pct(m.clean.read_rate),
            pct(m.degraded.read_rate),
            m.misreads_per_1000,
            m.timing.median_ms,
            m.timing.p95_ms
        ));
    }
    if let Some(alt) = r.single_frame.iter().find(|m| m.mode == Mode::Alternate) {
        s.push_str("\n## Degraded read rate, TryHarder alternate\n\n");
        s.push_str("| Degradation | Read | | Symbology | Read |\n|---|---|---|---|---|\n");
        let n = alt
            .degraded_by_degradation
            .len()
            .max(alt.degraded_by_symbology.len());
        for i in 0..n {
            let d = alt.degraded_by_degradation.get(i);
            let y = alt.degraded_by_symbology.get(i);
            s.push_str(&format!(
                "| {} | {} | | {} | {} |\n",
                d.map_or("", |x| x.name.as_str()),
                d.map_or(String::new(), |x| pct(x.value.read_rate)),
                y.map_or("", |x| x.name.as_str()),
                y.map_or(String::new(), |x| pct(x.value.read_rate)),
            ));
        }
    }
    s.push_str("\n## Two-read rule\n\n");
    s.push_str(
        "| Reading | Bursts accepted | Median / p90 / max frames | Wrong accepts | Clutter \
         accepts | Wrong-digit accepts |\n|---|---|---|---|---|---|\n",
    );
    for b in &r.bursts {
        let n = r.negative.iter().find(|n| n.rule == b.rule);
        let f = |x: Option<usize>| x.map_or_else(|| "never".to_owned(), |v| v.to_string());
        s.push_str(&format!(
            "| {} | {} of {} | {} / {} / {} | {} | {} | {} |\n",
            b.rule.name(),
            b.accepted,
            b.codes,
            f(b.frames_to_accept_median),
            f(b.frames_to_accept_p90),
            f(b.frames_to_accept_max),
            b.wrong_accepts,
            n.map_or(0, |n| n.clutter_accepts),
            n.map_or(0, |n| n.wrong_digit_accepts),
        ));
    }
    s.push_str(&format!(
        "\nTryHarder: {}. Bursts: {} Negative set: {}\n",
        r.schedule.try_harder, r.schedule.bursts, r.schedule.negative
    ));
    match &r.wasm {
        Wasm::Run(w) => {
            s.push_str(&format!(
                "\n## Wasm in headless Chromium\n\n{}, decoder `{}` ({} bytes raw). Sample: {} \
                 ({} frames, {} timed requests through the worker protocol). Round trip: from \
                 just before `postMessage` of the bitmap to the reply, timed in the page with \
                 `performance.now()`, which steps by 0.1 ms in a page that isn't cross-origin \
                 isolated; worker: the reply's `ms`. Replies equal to the native \
                 decoder's: {} of {}; errors: {}. Protocol: \"ready\" came; \"ping\" {}; \
                 another string {}.\n\n| TryHarder | Round-trip median | p95 | \
                 max | Worker median | p95 |\n|---|---|---|---|---|---|\n",
                w.browser,
                w.decoder_wasm,
                w.decoder_wasm_bytes,
                w.sample,
                w.frames,
                w.requests,
                w.same_as_native,
                w.requests,
                w.errors.len(),
                if w.ping {
                    "came back as \"ping\""
                } else {
                    "**did not come back**"
                },
                w.other_string_reply.as_ref().map_or_else(
                    || "**did not get an error reply**".to_owned(),
                    |e| format!("got the error reply \"{e}\" with id NaN")
                ),
            ));
            for t in &w.round_trip {
                let wk = w.worker.iter().find(|x| x.name == t.name);
                s.push_str(&format!(
                    "| {} | {} ms | {} ms | {} ms | {} | {} |\n",
                    t.name,
                    t.value.median_ms,
                    t.value.p95_ms,
                    t.value.max_ms,
                    wk.map_or(String::new(), |x| format!("{} ms", x.value.median_ms)),
                    wk.map_or(String::new(), |x| format!("{} ms", x.value.p95_ms)),
                ));
            }
        }
        Wasm::NotRun { reason } => {
            s.push_str(&format!(
                "\n## Wasm in headless Chromium\n\nNot run: {reason}.\n"
            ));
        }
    }
    s.push_str(&format!(
        "\n## Tuning\n\n{}\n\n| TryHarder scan | Degraded | Blur | Misreads | In frames with a \
         code | |\n|---|---|---|---|---|---|\n",
        r.tuning_note
    ));
    for t in &r.tuning {
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            t.try_harder,
            pct(Some(t.degraded_read_rate)),
            pct(Some(t.blur_read_rate)),
            t.misreads,
            t.misreads_in_frames_with_code,
            if t.chosen { "chosen" } else { "" }
        ));
    }
    s.push_str("\nEvery number is in the JSON report next to this file.\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(pass: Option<bool>) -> Check {
        Check {
            name: String::new(),
            threshold: String::new(),
            value: String::new(),
            pass,
        }
    }

    #[test]
    fn verdicts() {
        assert_eq!(verdict(&[check(Some(true))]), "pass");
        assert_eq!(verdict(&[check(Some(true)), check(None)]), "incomplete");
        assert_eq!(verdict(&[check(Some(false)), check(None)]), "fail");
    }

    #[test]
    fn checks_without_wasm_are_incomplete_not_failed() {
        let wasm = Wasm::NotRun {
            reason: "test".into(),
        };
        let c = checks(&[], &[], &[], &wasm);
        assert_eq!(c.iter().filter(|c| c.pass.is_none()).count(), 2);
        assert_eq!(verdict(&c), "fail", "no data fails the rest");
    }
}
