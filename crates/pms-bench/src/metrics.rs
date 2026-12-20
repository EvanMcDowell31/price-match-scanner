//! Read rates, misreads, the accept-rule simulations and the timings, from
//! the per-frame results.

use pms_testkit::corpus::VARIANTS_PER_CODE;
use pms_testkit::{Degradation, FrameKind};
use serde::Serialize;

use crate::native::{FrameResult, Outcome};
use crate::rng::{Rng, child};
use crate::rule::{Rule, accepts, first_accept};
use crate::stats::{Timing, percentile};

/// When TryHarder is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Never.
    Off,
    /// Always.
    On,
    /// On alternate frames (docs/PLAN.md 2.3), the app's schedule and the
    /// gated one. For single frames, on odd corpus indices: a code has 9
    /// variants, so each variant gets it for every other code.
    Alternate,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::On, Mode::Alternate];

    /// TryHarder for frame (or stream position) `i`.
    pub fn try_harder(self, i: usize) -> bool {
        match self {
            Self::Off => false,
            Self::On => true,
            Self::Alternate => !i.is_multiple_of(2),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Alternate => "alternate",
        }
    }
}

/// What a decode of one frame counts as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// The right GTIN.
    Correct,
    /// Nothing read from a frame with a code.
    Missed,
    /// A wrong GTIN, check digit valid; on the negative set, any GTIN.
    Misread,
    /// Digits the app's normaliser refuses (never accepted).
    Refused,
    /// Nothing read from a frame that must not be accepted.
    Rejected,
}

pub fn classify(expected: Option<&pms_core::gtin::Gtin14>, outcome: &Outcome) -> Class {
    match (expected, outcome) {
        (Some(g), Outcome::Read(k)) if k.gtin == *g => Class::Correct,
        (_, Outcome::Read(_)) => Class::Misread,
        (_, Outcome::Refused { .. }) => Class::Refused,
        (Some(_), Outcome::Nothing) => Class::Missed,
        (None, Outcome::Nothing) => Class::Rejected,
    }
}

/// Counts for a set of frames.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counts {
    pub frames: usize,
    pub read: usize,
    pub missed: usize,
    pub misread: usize,
    pub refused: usize,
    /// `read / frames` for frames with a code; absent for the negative set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_rate: Option<f64>,
}

impl Counts {
    fn add(&mut self, c: Class) {
        self.frames += 1;
        match c {
            Class::Correct => self.read += 1,
            Class::Missed => self.missed += 1,
            Class::Misread => self.misread += 1,
            Class::Refused => self.refused += 1,
            Class::Rejected => {}
        }
    }

    fn finish(mut self, positive: bool) -> Self {
        if positive && self.frames > 0 {
            self.read_rate = Some(round4(self.read as f64 / self.frames as f64));
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Named<T> {
    pub name: String,
    #[serde(flatten)]
    pub value: T,
}

/// Single-frame results for one TryHarder mode.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModeMetrics {
    pub mode: Mode,
    pub clean: Counts,
    pub degraded: Counts,
    pub degraded_by_degradation: Vec<Named<Counts>>,
    pub degraded_by_symbology: Vec<Named<Counts>>,
    pub clutter: Counts,
    pub wrong_check_digit: Counts,
    /// Misreads over every frame (with a code or not).
    pub misreads: usize,
    /// Each misread: the frame id and the GTIN-14 read.
    pub misread_frames: Vec<[String; 2]>,
    pub frames: usize,
    pub misreads_per_1000: f64,
    /// Native decode time per frame, every frame.
    pub timing: Timing,
    pub timing_with_code: Timing,
    pub timing_without_code: Timing,
}

pub fn mode_metrics(results: &[FrameResult], mode: Mode) -> ModeMetrics {
    let mut clean = Counts::default();
    let mut degraded = Counts::default();
    let mut by_deg: Vec<(Degradation, Counts)> = Degradation::ALL
        .iter()
        .map(|d| (*d, Counts::default()))
        .collect();
    let mut by_sym: Vec<(pms_testkit::Symbology, Counts)> = pms_testkit::Symbology::ALL
        .iter()
        .map(|s| (*s, Counts::default()))
        .collect();
    let mut clutter = Counts::default();
    let mut wrong = Counts::default();
    let (mut all_ms, mut code_ms, mut none_ms) = (Vec::new(), Vec::new(), Vec::new());
    let mut misread_frames = Vec::new();

    for r in results {
        let a = r.attempt(mode.try_harder(r.index));
        let c = classify(r.expected.as_ref(), &a.outcome);
        if let (Class::Misread, Some(k)) = (c, a.outcome.key()) {
            misread_frames.push([r.id.clone(), k.gtin.as_str().to_owned()]);
        }
        all_ms.push(a.ms);
        if r.expected.is_some() {
            code_ms.push(a.ms);
        } else {
            none_ms.push(a.ms);
        }
        match r.kind {
            FrameKind::Clean => clean.add(c),
            FrameKind::Degraded(d) => {
                degraded.add(c);
                if let Some((_, k)) = by_deg.iter_mut().find(|(x, _)| *x == d) {
                    k.add(c);
                }
                if let Some((_, k)) = by_sym.iter_mut().find(|(x, _)| Some(*x) == r.symbology) {
                    k.add(c);
                }
            }
            FrameKind::Clutter => clutter.add(c),
            FrameKind::WrongCheckDigit => wrong.add(c),
        }
    }
    let frames = results.len();
    let misreads = misread_frames.len();
    ModeMetrics {
        mode,
        clean: clean.finish(true),
        degraded: degraded.finish(true),
        degraded_by_degradation: by_deg
            .into_iter()
            .map(|(d, c)| Named {
                name: d.name().to_owned(),
                value: c.finish(true),
            })
            .collect(),
        degraded_by_symbology: by_sym
            .into_iter()
            .map(|(s, c)| Named {
                name: s.name().to_owned(),
                value: c.finish(true),
            })
            .collect(),
        clutter: clutter.finish(false),
        wrong_check_digit: wrong.finish(false),
        misreads,
        misread_frames,
        frames,
        misreads_per_1000: if frames == 0 {
            0.0
        } else {
            round4(misreads as f64 * 1000.0 / frames as f64)
        },
        timing: Timing::of(&all_ms),
        timing_with_code: Timing::of(&code_ms),
        timing_without_code: Timing::of(&none_ms),
    }
}

/// How many shuffles of a code's 9 renders make one burst.
pub const BURST_SHUFFLES: usize = 3;

/// The positive bursts under one rule.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bursts {
    pub rule: Rule,
    pub codes: usize,
    pub frames_per_burst: usize,
    pub accepted: usize,
    pub not_accepted: usize,
    /// Accepts of a GTIN other than the code's.
    pub wrong_accepts: usize,
    /// Over every code; a burst that never accepts counts as more frames
    /// than any that did. `None` if the median burst never accepts.
    pub frames_to_accept_median: Option<usize>,
    pub frames_to_accept_p90: Option<usize>,
    pub frames_to_accept_max: Option<usize>,
    /// `[frames, bursts]`, frames from 2 up.
    pub frames_to_accept_histogram: Vec<[usize; 2]>,
}

/// Each code's burst: [`BURST_SHUFFLES`] seeded shuffles of its clean and 8
/// degraded renders back to back, TryHarder on alternate frames starting
/// with off, as the scan loop sends them.
pub fn burst_orders(seed: u64, codes: usize) -> Vec<Vec<usize>> {
    let mut rng = Rng::new(child(seed, 0xB0_0057));
    (0..codes)
        .map(|_| {
            let mut order = Vec::with_capacity(VARIANTS_PER_CODE * BURST_SHUFFLES);
            for _ in 0..BURST_SHUFFLES {
                let mut v: Vec<usize> = (0..VARIANTS_PER_CODE).collect();
                rng.shuffle(&mut v);
                order.extend(v);
            }
            order
        })
        .collect()
}

pub fn bursts(results: &[FrameResult], orders: &[Vec<usize>], rule: Rule) -> Bursts {
    let mut ftas: Vec<Option<usize>> = Vec::with_capacity(orders.len());
    let mut wrong = 0;
    for (code, order) in orders.iter().enumerate() {
        let frames: Vec<&FrameResult> = order
            .iter()
            .map(|v| &results[code * VARIANTS_PER_CODE + v])
            .collect();
        let reads = frames
            .iter()
            .enumerate()
            .map(|(i, f)| f.attempt(Mode::Alternate.try_harder(i)).outcome.key());
        let first = first_accept(reads, rule);
        if let Some((_, k)) = &first
            && Some(&k.gtin) != frames[0].expected.as_ref()
        {
            wrong += 1;
        }
        ftas.push(first.map(|(n, _)| n));
    }
    let per = orders.first().map_or(0, Vec::len);
    // A burst that never accepts sorts after every one that did.
    let never = (per + 1) as f64;
    let values: Vec<f64> = ftas.iter().map(|f| f.map_or(never, |n| n as f64)).collect();
    let rank = |p| {
        percentile(&values, p)
            .filter(|v| *v < never)
            .map(|v| v as usize)
    };
    let mut histogram = Vec::new();
    for n in 2..=per {
        let count = ftas.iter().filter(|f| **f == Some(n)).count();
        if count > 0 {
            histogram.push([n, count]);
        }
    }
    let accepted = ftas.iter().filter(|f| f.is_some()).count();
    Bursts {
        rule,
        codes: orders.len(),
        frames_per_burst: per,
        accepted,
        not_accepted: orders.len() - accepted,
        wrong_accepts: wrong,
        frames_to_accept_median: rank(50.0),
        frames_to_accept_p90: rank(90.0),
        frames_to_accept_max: ftas.iter().flatten().max().copied(),
        frames_to_accept_histogram: histogram,
    }
}

/// How often each wrong-check-digit frame repeats in its burst.
pub const WRONG_DIGIT_REPEATS: usize = 12;

/// The negative set under one rule.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Negative {
    pub rule: Rule,
    /// The clutter frames as one stream, in a seeded order.
    pub clutter_frames: usize,
    pub clutter_accepts: usize,
    /// Each wrong-check-digit code held in view for a burst.
    pub wrong_digit_codes: usize,
    pub wrong_digit_frames_per_burst: usize,
    pub wrong_digit_accepts: usize,
}

pub fn negative(results: &[FrameResult], seed: u64, rule: Rule) -> Negative {
    let clutter: Vec<&FrameResult> = results
        .iter()
        .filter(|r| r.kind == FrameKind::Clutter)
        .collect();
    let mut order: Vec<usize> = (0..clutter.len()).collect();
    Rng::new(child(seed, 0xC1_u64)).shuffle(&mut order);
    let reads = order.iter().enumerate().map(|(i, &c)| {
        clutter[c]
            .attempt(Mode::Alternate.try_harder(i))
            .outcome
            .key()
    });
    let clutter_accepts = accepts(reads, rule).len();

    let wrong: Vec<&FrameResult> = results
        .iter()
        .filter(|r| r.kind == FrameKind::WrongCheckDigit)
        .collect();
    let wrong_digit_accepts = wrong
        .iter()
        .map(|f| {
            let reads = (0..WRONG_DIGIT_REPEATS)
                .map(|i| f.attempt(Mode::Alternate.try_harder(i)).outcome.key());
            accepts(reads, rule).len()
        })
        .sum();
    Negative {
        rule,
        clutter_frames: clutter.len(),
        clutter_accepts,
        wrong_digit_codes: wrong.len(),
        wrong_digit_frames_per_burst: WRONG_DIGIT_REPEATS,
        wrong_digit_accepts,
    }
}

/// Rounds to 4 decimals, for rates in the report.
pub fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Attempt, Key};
    use pms_core::gtin::{Gtin14, Symbology};

    fn key(g: &str) -> Key {
        Key {
            gtin: Gtin14::parse(g).unwrap(),
            symbology: Symbology::Ean13,
        }
    }

    fn frame(
        index: usize,
        kind: FrameKind,
        expected: Option<&str>,
        fast: Outcome,
        hard: Outcome,
    ) -> FrameResult {
        FrameResult {
            index,
            id: format!("f{index}"),
            kind,
            symbology: Some(pms_testkit::Symbology::Ean13),
            expected: expected.map(|g| Gtin14::parse(g).unwrap()),
            fast: Attempt {
                outcome: fast,
                ms: 1.0,
            },
            hard: Attempt {
                outcome: hard,
                ms: 3.0,
            },
        }
    }

    const G: &str = "04006381333931";
    const OTHER: &str = "04006381333948";

    #[test]
    fn classes() {
        let g = Gtin14::parse(G).unwrap();
        assert_eq!(classify(Some(&g), &Outcome::Read(key(G))), Class::Correct);
        assert_eq!(
            classify(Some(&g), &Outcome::Read(key(OTHER))),
            Class::Misread
        );
        assert_eq!(classify(Some(&g), &Outcome::Nothing), Class::Missed);
        assert_eq!(classify(None, &Outcome::Nothing), Class::Rejected);
        assert_eq!(classify(None, &Outcome::Read(key(G))), Class::Misread);
        let refused = Outcome::Refused {
            text: "1".into(),
            why: "x".into(),
        };
        assert_eq!(classify(None, &refused), Class::Refused);
    }

    #[test]
    fn alternate_mode_picks_odd_frames() {
        let modes: Vec<bool> = (0..4).map(|i| Mode::Alternate.try_harder(i)).collect();
        assert_eq!(modes, [false, true, false, true]);
        let r = [
            frame(
                0,
                FrameKind::Clean,
                Some(G),
                Outcome::Read(key(G)),
                Outcome::Read(key(G)),
            ),
            frame(
                1,
                FrameKind::Degraded(Degradation::Blur),
                Some(G),
                Outcome::Nothing,
                Outcome::Read(key(G)),
            ),
            frame(
                2,
                FrameKind::Clutter,
                None,
                Outcome::Nothing,
                Outcome::Read(key(OTHER)),
            ),
            frame(
                3,
                FrameKind::Clutter,
                None,
                Outcome::Nothing,
                Outcome::Read(key(OTHER)),
            ),
        ];
        let off = mode_metrics(&r, Mode::Off);
        assert_eq!((off.degraded.read, off.misreads), (0, 0));
        let on = mode_metrics(&r, Mode::On);
        assert_eq!((on.degraded.read, on.misreads), (1, 2));
        assert_eq!(on.misreads_per_1000, 500.0);
        let alt = mode_metrics(&r, Mode::Alternate);
        assert_eq!((alt.degraded.read, alt.misreads), (1, 1));
        assert_eq!(alt.degraded.read_rate, Some(1.0));
        assert_eq!(alt.timing.n, 4);
        assert_eq!(alt.timing_with_code.median_ms, 1.0);
    }

    #[test]
    fn burst_orders_are_seeded_shuffles_of_every_render() {
        let a = burst_orders(5, 3);
        assert_eq!(a, burst_orders(5, 3));
        assert_ne!(a, burst_orders(6, 3));
        for order in &a {
            assert_eq!(order.len(), VARIANTS_PER_CODE * BURST_SHUFFLES);
            for chunk in order.chunks(VARIANTS_PER_CODE) {
                let mut c = chunk.to_vec();
                c.sort_unstable();
                assert_eq!(c, (0..VARIANTS_PER_CODE).collect::<Vec<_>>());
            }
        }
    }
}
