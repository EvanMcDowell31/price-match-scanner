//! The decoder gate G1 (docs/PLAN.md 7.2 and A6): Corpus S decoded natively
//! with TryHarder off, on and on alternate frames; the two-read accept rule
//! simulated over bursts and the negative set; native timings; the worker
//! timed in headless Chromium; and the report.

pub mod machine;
pub mod metrics;
pub mod native;
pub mod report;
pub mod rng;
pub mod rule;
pub mod stats;
pub mod wasm;

use std::path::{Path, PathBuf};

use pms_testkit::corpus::{
    CLUTTER_FRAMES, CODES, CODES_PER_FORMAT, POSITIVE_FRAMES, WRONG_DIGIT_FRAMES,
};
use pms_testkit::{CorpusS, Degradation};

use crate::metrics::{BURST_SHUFFLES, Mode, WRONG_DIGIT_REPEATS};
use crate::native::FrameResult;
use crate::report::{CorpusInfo, Report, Rxing, Schedule, Wasm};
use crate::rule::Rule;

/// The corpus seed unless `--seed` says otherwise.
pub const DEFAULT_SEED: u64 = 2026;

/// Everything the native half measures.
pub struct Native {
    pub results: Vec<FrameResult>,
}

/// Renders and decodes the whole corpus. Prints progress to stderr.
pub fn run_native(seed: u64) -> Result<Native, String> {
    let corpus = CorpusS::new(seed);
    let total = corpus.len();
    let results = native::run_corpus(&corpus, |done| {
        if done.is_multiple_of(500) || done == total {
            eprintln!("pms-bench: decoded {done} of {total} frames");
        }
    })?;
    Ok(Native { results })
}

/// Builds the report from the native results and the wasm run.
pub fn report(seed: u64, date: &str, native: &Native, wasm: Wasm) -> Report {
    let r = &native.results;
    let single: Vec<_> = Mode::ALL
        .iter()
        .map(|m| metrics::mode_metrics(r, *m))
        .collect();
    let orders = metrics::burst_orders(seed, CODES);
    let bursts: Vec<_> = Rule::BOTH
        .iter()
        .map(|rule| metrics::bursts(r, &orders, *rule))
        .collect();
    let negative: Vec<_> = Rule::BOTH
        .iter()
        .map(|rule| metrics::negative(r, seed, *rule))
        .collect();
    let checks = report::checks(&single, &bursts, &negative, &wasm);
    let verdict = report::verdict(&checks);
    Report {
        gate: "G1",
        date: date.to_owned(),
        seed,
        rxing: Rxing {
            version: machine::RXING_VERSION,
            features: machine::RXING_FEATURES.to_vec(),
            native_bench_extra_features: machine::RXING_NATIVE_EXTRA_FEATURES.to_vec(),
        },
        cpu: machine::cpu_model(),
        reference: report::REFERENCE,
        corpus: CorpusInfo {
            codes: CODES,
            codes_per_symbology: CODES_PER_FORMAT,
            frames_with_code: POSITIVE_FRAMES,
            clean_frames: CODES,
            degraded_frames: POSITIVE_FRAMES - CODES,
            degradations: Degradation::ALL.iter().map(|d| d.name()).collect(),
            clutter_frames: CLUTTER_FRAMES,
            wrong_check_digit_frames: WRONG_DIGIT_FRAMES,
            frame_size: [960, 360],
            module_px: [2, 4],
        },
        schedule: Schedule {
            try_harder: "on alternate frames, as the scan loop does (docs/PLAN.md 2.3); \
                         single frames get it on odd corpus indices, streams on odd positions",
            accept_rule: "two consecutive reads with the same (GTIN-14, format) accept; \
                          'consecutive reads' skips frames with no read, 'consecutive frames' \
                          lets them break the pair; wrong accepts count under either, \
                          frames-to-accept is gated on the slower",
            bursts: format!(
                "each code's clean and 8 degraded renders in {BURST_SHUFFLES} seeded shuffles \
                 back to back ({} frames), TryHarder from the second frame on alternate frames.",
                BURST_SHUFFLES * pms_testkit::corpus::VARIANTS_PER_CODE
            ),
            negative: format!(
                "the {CLUTTER_FRAMES} clutter frames as one stream in a seeded order, and each \
                 of the {WRONG_DIGIT_FRAMES} wrong-check-digit codes held for \
                 {WRONG_DIGIT_REPEATS} frames."
            ),
        },
        single_frame: single,
        bursts,
        negative,
        wasm,
        tuning_note: report::TUNING_NOTE,
        tuning: report::TUNING.to_vec(),
        checks,
        verdict,
    }
}

/// Writes `decoder-report-<date>.json` and `.md` into `dir`.
pub fn write_report(dir: &Path, report: &Report) -> Result<[PathBuf; 2], String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let json = dir.join(format!("decoder-report-{}.json", report.date));
    let md = dir.join(format!("decoder-report-{}.md", report.date));
    let mut text = serde_json::to_string_pretty(report).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&json, text).map_err(|e| format!("{}: {e}", json.display()))?;
    std::fs::write(&md, report::markdown(report)).map_err(|e| format!("{}: {e}", md.display()))?;
    Ok([json, md])
}
