//! The bench's per-frame run on one frame of each kind.

use pms_bench::native::{Outcome, run_frame};
use pms_testkit::corpus::{CLUTTER_FRAMES, POSITIVE_FRAMES};
use pms_testkit::{CorpusS, FrameKind};

#[test]
fn a_clean_frame_reads_its_expected_gtin_both_ways() {
    let corpus = CorpusS::new(pms_bench::DEFAULT_SEED);
    let r = run_frame(&corpus, 0).unwrap();
    assert_eq!(r.kind, FrameKind::Clean);
    let want = r.expected.clone().unwrap();
    for try_harder in [false, true] {
        let a = r.attempt(try_harder);
        assert!(a.ms >= 0.0);
        assert_eq!(a.outcome.key().map(|k| &k.gtin), Some(&want));
    }
}

#[test]
fn negative_frames_expect_and_read_nothing() {
    let corpus = CorpusS::new(pms_bench::DEFAULT_SEED);
    for (index, kind) in [
        (POSITIVE_FRAMES, FrameKind::Clutter),
        (POSITIVE_FRAMES + CLUTTER_FRAMES, FrameKind::WrongCheckDigit),
    ] {
        let r = run_frame(&corpus, index).unwrap();
        assert_eq!(r.kind, kind);
        assert_eq!(r.expected, None);
        for try_harder in [false, true] {
            let outcome = &r.attempt(try_harder).outcome;
            assert!(
                !matches!(outcome, Outcome::Read(_)),
                "{}: {outcome:?}",
                r.id
            );
        }
    }
}
