//! The two-read rule (docs/PLAN.md 1.3 step 2): a code is accepted when two
//! consecutive reads give the same `(gtin14, format)`.
//!
//! "Consecutive reads": a frame with no read doesn't break the pair, so
//! `X, -, X` accepts. Gate G1 measured this reading and the stricter one, in
//! which an empty frame breaks the pair; both had no wrong accepts, and this
//! one needed fewer frames (at most 3 against 4 in the bursts;
//! `bench/decoder-report-2026-12-20.md`). A read of another code, or of the
//! same GTIN in another format, starts a new pair.
//!
//! Every read goes through [`pms_core::normalize`] with its symbology, from the
//! worker and the native detector alike. A read that doesn't normalise (a
//! UPC-E with number system 1, say) counts as no read: it neither pairs nor
//! breaks a pair.

use pms_core::{Gtin14, Symbology, normalize};

/// An accepted code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scanned {
    pub gtin: Gtin14,
    pub symbology: Symbology,
    /// The digits as the decoder read them (a UPC-E's eight, say), for
    /// display.
    pub text: String,
    /// The reads counted until the accept, the pair included.
    pub reads: u32,
    /// The frames decoded until the accept.
    pub frames: u32,
}

/// What one decoded frame did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// No usable read.
    Nothing,
    /// A read, not yet a pair.
    Read,
    /// The second read of a pair: the code is accepted, and the rule starts
    /// afresh.
    Accepted(Scanned),
}

/// The rule's state over one camera session.
#[derive(Clone, Debug, Default)]
pub struct TwoReads {
    last: Option<(Gtin14, Symbology)>,
    reads: u32,
    frames: u32,
}

impl TwoReads {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one decoded frame: its read as `(digits, symbology)`, or `None`
    /// when the frame held no code.
    pub fn frame(&mut self, read: Option<(&str, Symbology)>) -> Step {
        self.frames = self.frames.saturating_add(1);
        let Some((text, symbology)) = read else {
            return Step::Nothing;
        };
        let Ok(gtin) = normalize(text, Some(symbology)) else {
            return Step::Nothing;
        };
        self.reads = self.reads.saturating_add(1);
        let key = (gtin, symbology);
        if self.last.as_ref() == Some(&key) {
            self.last = None;
            let (gtin, symbology) = key;
            return Step::Accepted(Scanned {
                gtin,
                symbology,
                text: text.trim().to_owned(),
                reads: self.reads,
                frames: self.frames,
            });
        }
        self.last = Some(key);
        Step::Read
    }

    /// Usable reads so far.
    pub fn reads(&self) -> u32 {
        self.reads
    }

    /// Frames decoded so far.
    pub fn frames(&self) -> u32 {
        self.frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EAN13: &str = "4006381333931";
    const UPCA: &str = "036000291452";

    fn ean(text: &str) -> Option<(&str, Symbology)> {
        Some((text, Symbology::Ean13))
    }

    /// The frame number (1-based) of each accept, and its GTIN.
    fn accepts<'a>(
        frames: impl IntoIterator<Item = Option<(&'a str, Symbology)>>,
    ) -> Vec<(u32, String)> {
        let mut rule = TwoReads::new();
        frames
            .into_iter()
            .filter_map(|read| match rule.frame(read) {
                Step::Accepted(scanned) => Some((scanned.frames, scanned.gtin.to_string())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn two_identical_reads_accept() {
        let mut rule = TwoReads::new();
        assert_eq!(rule.frame(ean(EAN13)), Step::Read);
        let Step::Accepted(scanned) = rule.frame(ean(EAN13)) else {
            panic!("no accept");
        };
        assert_eq!(
            scanned,
            Scanned {
                gtin: Gtin14::parse("04006381333931").unwrap(),
                symbology: Symbology::Ean13,
                text: EAN13.to_owned(),
                reads: 2,
                frames: 2,
            }
        );
    }

    #[test]
    fn a_frame_with_no_read_keeps_the_pair() {
        // The bench's rule::a_gap_counts_only_under_consecutive_frames, read
        // as consecutive reads: the first accept is at frame 3 (6 when a gap
        // breaks the pair), and frames 5 and 6 then make a new pair.
        let frames = [ean(EAN13), None, ean(EAN13), None, ean(EAN13), ean(EAN13)];
        let key = "04006381333931".to_owned();
        assert_eq!(accepts(frames), [(3, key.clone()), (6, key)]);
    }

    #[test]
    fn a_different_read_restarts_the_pair() {
        let other = "4006381333948";
        assert_eq!(
            accepts([ean(EAN13), ean(other), ean(EAN13), ean(EAN13)]),
            [(4, "04006381333931".to_owned())]
        );
        assert_eq!(
            accepts([ean(EAN13), ean(other), ean(EAN13), ean(other)]),
            []
        );
    }

    #[test]
    fn the_same_gtin_in_another_format_is_another_read() {
        // A UPC-A reported as UPC-A, then as its EAN-13 spelling: one GTIN-14,
        // two formats, so no pair.
        let frames = [
            Some((UPCA, Symbology::UpcA)),
            Some(("0036000291452", Symbology::Ean13)),
            Some((UPCA, Symbology::UpcA)),
        ];
        assert_eq!(accepts(frames), []);
        let frames = [
            Some((UPCA, Symbology::UpcA)),
            Some(("0036000291452", Symbology::UpcA)),
        ];
        assert_eq!(accepts(frames), [(2, "00036000291452".to_owned())]);
    }

    #[test]
    fn the_rule_starts_afresh_after_an_accept() {
        let frames = [ean(EAN13); 5];
        assert_eq!(
            accepts(frames),
            [
                (2, "04006381333931".to_owned()),
                (4, "04006381333931".to_owned())
            ]
        );
    }

    #[test]
    fn reads_that_dont_normalise_count_as_none() {
        let mut rule = TwoReads::new();
        assert_eq!(rule.frame(ean(EAN13)), Step::Read);
        // A wrong check digit, a UPC-E with number system 1, a wrong length:
        // none is a read, and none breaks the pair.
        assert_eq!(rule.frame(ean("4006381333932")), Step::Nothing);
        assert_eq!(
            rule.frame(Some(("14252614", Symbology::UpcE))),
            Step::Nothing
        );
        assert_eq!(rule.frame(Some(("123", Symbology::Ean8))), Step::Nothing);
        assert_eq!(rule.reads(), 1);
        assert_eq!(rule.frames(), 4);
        assert!(matches!(rule.frame(ean(EAN13)), Step::Accepted(_)));
    }

    #[test]
    fn every_retail_format_normalises_to_its_key() {
        for (text, symbology, key) in [
            (EAN13, Symbology::Ean13, "04006381333931"),
            ("96385074", Symbology::Ean8, "00000096385074"),
            (UPCA, Symbology::UpcA, "00036000291452"),
            // A UPC-E as rxing reports it (eight digits) expands to its GTIN-12.
            ("04252614", Symbology::UpcE, "00042100005264"),
        ] {
            let mut rule = TwoReads::new();
            assert_eq!(rule.frame(Some((text, symbology))), Step::Read);
            match rule.frame(Some((text, symbology))) {
                Step::Accepted(scanned) => {
                    assert_eq!(scanned.gtin.as_str(), key, "{text}");
                    assert_eq!(scanned.symbology, symbology);
                    assert_eq!(scanned.text, text);
                }
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn counts() {
        let mut rule = TwoReads::new();
        for read in [None, ean(EAN13), None, ean("4006381333948")] {
            assert!(!matches!(rule.frame(read), Step::Accepted(_)));
        }
        assert_eq!((rule.reads(), rule.frames()), (2, 4));
        let Step::Accepted(scanned) = rule.frame(ean("4006381333948")) else {
            panic!("no accept");
        };
        assert_eq!((scanned.reads, scanned.frames), (3, 5));
    }
}
