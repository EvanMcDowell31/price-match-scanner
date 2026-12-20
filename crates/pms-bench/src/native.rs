//! Decodes every Corpus S frame natively, both with and without TryHarder,
//! and times each decode.

use std::time::Instant;

use pms_core::gtin::{Gtin14, Symbology, normalize};
use pms_decoder::{DecodeOptions, Decoded, decode_luma};
use pms_testkit::{CorpusS, Expected, Frame, FrameKind};

/// What the app would accept from a read: the GTIN-14 and the format.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub gtin: Gtin14,
    pub symbology: Symbology,
}

/// One decode, after normalising.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No code read.
    Nothing,
    /// A GTIN the app would accept.
    Read(Key),
    /// The decoder gave digits that `normalize` refuses, so the app can't
    /// accept them either.
    Refused { text: String, why: String },
}

impl Outcome {
    /// Turns a decoder result into what the app would see.
    pub fn of(decoded: Option<Decoded>) -> Self {
        let Some(d) = decoded else {
            return Self::Nothing;
        };
        let symbology = match d.symbology.as_str().parse::<Symbology>() {
            Ok(s) => s,
            Err(e) => {
                return Self::Refused {
                    text: d.text,
                    why: e.to_string(),
                };
            }
        };
        match normalize(&d.text, Some(symbology)) {
            Ok(gtin) => Self::Read(Key { gtin, symbology }),
            Err(e) => Self::Refused {
                text: d.text,
                why: e.to_string(),
            },
        }
    }

    pub fn key(&self) -> Option<&Key> {
        match self {
            Self::Read(k) => Some(k),
            _ => None,
        }
    }
}

/// One decode and its time.
#[derive(Clone, Debug)]
pub struct Attempt {
    pub outcome: Outcome,
    pub ms: f64,
}

/// One frame, decoded both ways.
#[derive(Clone, Debug)]
pub struct FrameResult {
    pub index: usize,
    pub id: String,
    pub kind: FrameKind,
    pub symbology: Option<pms_testkit::Symbology>,
    /// The GTIN-14 to read; `None` for the negative set (accept nothing).
    pub expected: Option<Gtin14>,
    pub fast: Attempt,
    pub hard: Attempt,
}

impl FrameResult {
    pub fn attempt(&self, try_harder: bool) -> &Attempt {
        if try_harder { &self.hard } else { &self.fast }
    }
}

/// The GTIN-14 a frame should read, from the testkit's digits (never from a
/// decoder): `None` for frames that must not be accepted.
pub fn expected_gtin(frame: &Frame) -> Result<Option<Gtin14>, String> {
    let Expected::Digits(digits) = &frame.expected else {
        return Ok(None);
    };
    let sym = frame
        .symbology
        .ok_or_else(|| format!("{} has digits but no symbology", frame.id))?;
    normalize(digits, Some(testkit_symbology(sym)))
        .map(Some)
        .map_err(|e| format!("{}: {e}", frame.id))
}

/// pms-core's name for a testkit symbology.
pub fn testkit_symbology(s: pms_testkit::Symbology) -> Symbology {
    match s {
        pms_testkit::Symbology::Ean13 => Symbology::Ean13,
        pms_testkit::Symbology::Ean8 => Symbology::Ean8,
        pms_testkit::Symbology::UpcA => Symbology::UpcA,
        pms_testkit::Symbology::UpcE => Symbology::UpcE,
    }
}

/// Decodes `luma` and times it.
pub fn timed_decode(w: u32, h: u32, luma: &[u8], try_harder: bool) -> Attempt {
    let t0 = Instant::now();
    let decoded = decode_luma(w, h, luma, DecodeOptions { try_harder });
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    Attempt {
        outcome: Outcome::of(decoded),
        ms,
    }
}

/// Renders and decodes frame `index` both ways, timing each decode.
pub fn run_frame(corpus: &CorpusS, index: usize) -> Result<FrameResult, String> {
    let frame = corpus.frame(index).map_err(|e| e.to_string())?;
    let expected = expected_gtin(&frame)?;
    let (w, h) = frame.image.dimensions();
    let luma = frame.image.as_raw();
    // The second decode of a frame finds it warm in the caches, so the order
    // alternates to keep that out of the comparison between the modes.
    let (fast, hard) = if index.is_multiple_of(2) {
        let fast = timed_decode(w, h, luma, false);
        (fast, timed_decode(w, h, luma, true))
    } else {
        let hard = timed_decode(w, h, luma, true);
        (timed_decode(w, h, luma, false), hard)
    };
    Ok(FrameResult {
        index,
        id: frame.id,
        kind: frame.kind,
        symbology: frame.symbology,
        expected,
        fast,
        hard,
    })
}

/// Every frame of the corpus, in order. `progress` gets the count done.
pub fn run_corpus(
    corpus: &CorpusS,
    mut progress: impl FnMut(usize),
) -> Result<Vec<FrameResult>, String> {
    let mut out = Vec::with_capacity(corpus.len());
    for i in 0..corpus.len() {
        out.push(run_frame(corpus, i)?);
        progress(i + 1);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pms_decoder::Symbology as DecSym;

    #[test]
    fn outcomes_normalise_like_the_app() {
        assert_eq!(Outcome::of(None), Outcome::Nothing);
        let upce = Outcome::of(Some(Decoded {
            text: "04252614".into(),
            symbology: DecSym::UpcE,
        }));
        let Outcome::Read(k) = upce else {
            panic!("UPC-E should normalise");
        };
        assert_eq!(k.gtin.as_str(), "00042100005264");
        assert_eq!(k.symbology, Symbology::UpcE);
        // Number system 1 decodes but GS1 says UPC-E carries 0 only.
        let ns1 = Outcome::of(Some(Decoded {
            text: "14252611".into(),
            symbology: DecSym::UpcE,
        }));
        assert!(matches!(ns1, Outcome::Refused { .. }), "{ns1:?}");
    }
}
