//! The scan loop's accept rule (docs/PLAN.md 1.3): a read is accepted when two
//! consecutive reads give the same `(gtin14, format)`.
//!
//! The bench simulates two readings of "consecutive" and gates each metric on
//! the stricter one:
//! - [`Rule::ConsecutiveReads`]: frames with no read are skipped, so `X, -, X`
//!   accepts. More accepts, so wrong accepts are counted under this one.
//! - [`Rule::ConsecutiveFrames`]: a frame with no read breaks the pair. Slower
//!   to accept, so frames-to-accept is gated under this one.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    ConsecutiveReads,
    ConsecutiveFrames,
}

impl Rule {
    pub const BOTH: [Rule; 2] = [Rule::ConsecutiveReads, Rule::ConsecutiveFrames];

    pub fn name(self) -> &'static str {
        match self {
            Self::ConsecutiveReads => "consecutive reads",
            Self::ConsecutiveFrames => "consecutive frames",
        }
    }
}

/// Every accept in a stream of per-frame reads (`None`: nothing read), as
/// `(frame index, key)`. After an accept the scan starts afresh, as when the
/// app scans the next product.
pub fn accepts<K, I>(reads: I, rule: Rule) -> Vec<(usize, K)>
where
    K: PartialEq + Clone,
    I: IntoIterator<Item = Option<K>>,
{
    let mut out = Vec::new();
    let mut last: Option<K> = None;
    for (i, read) in reads.into_iter().enumerate() {
        match read {
            Some(k) if last.as_ref() == Some(&k) => {
                out.push((i, k));
                last = None;
            }
            Some(k) => last = Some(k),
            None => {
                if rule == Rule::ConsecutiveFrames {
                    last = None;
                }
            }
        }
    }
    out
}

/// The first accept: `(frames used, 1-based, key)`.
pub fn first_accept<K, I>(reads: I, rule: Rule) -> Option<(usize, K)>
where
    K: PartialEq + Clone,
    I: IntoIterator<Item = Option<K>>,
{
    accepts(reads, rule)
        .into_iter()
        .next()
        .map(|(i, k)| (i + 1, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_identical_reads_accept() {
        let s = [Some('a'), Some('a')];
        for r in Rule::BOTH {
            assert_eq!(first_accept(s, r), Some((2, 'a')));
        }
    }

    #[test]
    fn a_different_read_restarts_the_pair() {
        let s = [Some('a'), Some('b'), Some('a'), Some('a')];
        for r in Rule::BOTH {
            assert_eq!(first_accept(s, r), Some((4, 'a')));
        }
        let alternating = [Some('a'), Some('b'), Some('a'), Some('b')];
        for r in Rule::BOTH {
            assert_eq!(accepts(alternating, r), vec![]);
        }
    }

    #[test]
    fn a_gap_counts_only_under_consecutive_frames() {
        let s = [Some('a'), None, Some('a'), None, Some('a'), Some('a')];
        assert_eq!(first_accept(s, Rule::ConsecutiveReads), Some((3, 'a')));
        assert_eq!(first_accept(s, Rule::ConsecutiveFrames), Some((6, 'a')));
    }

    #[test]
    fn the_scan_restarts_after_an_accept() {
        let s = [Some('a'), Some('a'), Some('a'), Some('a'), Some('a')];
        for r in Rule::BOTH {
            assert_eq!(accepts(s, r), vec![(1, 'a'), (3, 'a')]);
        }
        assert_eq!(
            first_accept([None::<char>; 4], Rule::ConsecutiveReads),
            None
        );
    }
}
