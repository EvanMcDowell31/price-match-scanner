//! Order statistics for timings and frame counts.

/// The nearest-rank percentile `p` (0 to 100) of `values`: the smallest value
/// with at least `p`% of the values at or below it. `None` when empty. The
/// median of an even count is the lower of the two middle values.
pub fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let rank = ((p / 100.0) * n as f64).ceil() as usize;
    Some(sorted[rank.clamp(1, n) - 1])
}

/// [`percentile`] 50.
pub fn median(values: &[f64]) -> Option<f64> {
    percentile(values, 50.0)
}

/// Median, p95, mean and max of a set of timings in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Timing {
    pub n: usize,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub mean_ms: f64,
    pub max_ms: f64,
}

impl Timing {
    pub fn of(ms: &[f64]) -> Self {
        let n = ms.len();
        if n == 0 {
            return Self::default();
        }
        Self {
            n,
            median_ms: round3(median(ms).unwrap_or(0.0)),
            p95_ms: round3(percentile(ms, 95.0).unwrap_or(0.0)),
            mean_ms: round3(ms.iter().sum::<f64>() / n as f64),
            max_ms: round3(ms.iter().copied().fold(0.0, f64::max)),
        }
    }
}

/// Rounds to 3 decimals (microseconds, for timings in ms), for the report.
pub fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_rank() {
        let v: Vec<f64> = (1..=20).map(f64::from).collect();
        assert_eq!(percentile(&v, 50.0), Some(10.0));
        assert_eq!(percentile(&v, 95.0), Some(19.0));
        assert_eq!(percentile(&v, 100.0), Some(20.0));
        assert_eq!(percentile(&v, 0.0), Some(1.0));
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.0));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn timing_summary() {
        let t = Timing::of(&[1.0, 2.0, 3.0, 4.0, 100.0]);
        assert_eq!(
            (t.n, t.median_ms, t.p95_ms, t.max_ms),
            (5, 3.0, 100.0, 100.0)
        );
        assert_eq!(t.mean_ms, 22.0);
        assert_eq!(Timing::of(&[]), Timing::default());
    }
}
