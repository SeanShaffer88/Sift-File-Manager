//! Frame-time bookkeeping, with a rule about what may be claimed from it.
//!
//! A percentile over a handful of samples is not a percentile: at thirty samples
//! a "p99" is simply the slowest frame with a grander name. So the tail is only
//! reported once there are [`MIN_SAMPLES`] samples; below that the summary says how
//! many it has and how many it wants, and the median and maximum stand on their own.

/// Samples required before a tail percentile is reported.
pub const MIN_SAMPLES: usize = 200;

/// The most recent frame times, in milliseconds.
#[derive(Debug, Clone)]
pub struct Ring {
    buf: Vec<f32>,
    next: usize,
    capacity: usize,
    total: u64,
}

/// What a set of frame times supports saying.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    /// Samples the figures below are computed from.
    pub n: usize,
    pub median_ms: f32,
    pub max_ms: f32,
    /// The 99th percentile, or `None` when `n < MIN_SAMPLES`.
    pub p99_ms: Option<f32>,
}

impl Ring {
    pub fn new(capacity: usize) -> Ring {
        let capacity = capacity.max(1);
        Ring { buf: Vec::with_capacity(capacity), next: 0, capacity, total: 0 }
    }

    /// Record one frame. Values that are not finite are ignored rather than
    /// allowed to poison every later statistic.
    pub fn record(&mut self, ms: f32) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        if self.buf.len() < self.capacity {
            self.buf.push(ms);
        } else {
            self.buf[self.next] = ms;
        }
        self.next = (self.next + 1) % self.capacity;
        self.total += 1;
    }

    /// Samples currently held (at most the capacity).
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Frames recorded since the start, including those since overwritten.
    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn summary(&self) -> Option<Summary> {
        if self.buf.is_empty() {
            return None;
        }
        let mut v = self.buf.clone();
        v.sort_by(f32::total_cmp);
        let n = v.len();
        // Nearest-rank: the smallest value with at least p percent at or below it.
        let rank = |p: usize| -> f32 {
            let k = (n * p).div_ceil(100).clamp(1, n);
            v[k - 1]
        };
        Some(Summary {
            n,
            median_ms: rank(50),
            max_ms: v[n - 1],
            p99_ms: if n >= MIN_SAMPLES { Some(rank(99)) } else { None },
        })
    }
}

impl Summary {
    /// One line for a log or the status bar. States the sample count, and says
    /// plainly when there are too few samples for a tail figure.
    pub fn line(&self) -> String {
        match self.p99_ms {
            Some(p99) => format!(
                "frame work median {:.2} ms, p99 {:.2} ms, max {:.2} ms (n={})",
                self.median_ms, p99, self.max_ms, self.n
            ),
            None => format!(
                "frame work median {:.2} ms, max {:.2} ms (n={}; p99 needs {})",
                self.median_ms, self.max_ms, self.n, MIN_SAMPLES
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_recorded_means_nothing_to_report() {
        assert_eq!(Ring::new(8).summary(), None);
    }

    #[test]
    fn a_tail_percentile_is_withheld_until_there_are_enough_samples() {
        let mut r = Ring::new(512);
        for i in 0..(MIN_SAMPLES - 1) {
            r.record(i as f32);
        }
        let s = r.summary().expect("has samples");
        assert_eq!(s.n, MIN_SAMPLES - 1);
        assert_eq!(s.p99_ms, None, "199 samples cannot support a p99");
        assert!(s.line().contains("p99 needs 200"));
        r.record(1000.0);
        let s = r.summary().expect("has samples");
        assert_eq!(s.n, MIN_SAMPLES);
        assert!(s.p99_ms.is_some());
    }

    #[test]
    fn median_and_percentiles_use_nearest_rank() {
        let mut r = Ring::new(512);
        // 1..=200: the median is the 100th value, the p99 the 198th.
        for i in 1..=200 {
            r.record(i as f32);
        }
        let s = r.summary().expect("has samples");
        assert_eq!(s.median_ms, 100.0);
        assert_eq!(s.p99_ms, Some(198.0));
        assert_eq!(s.max_ms, 200.0);
    }

    #[test]
    fn the_ring_keeps_only_the_most_recent_samples() {
        let mut r = Ring::new(4);
        for v in [100.0, 1.0, 2.0, 3.0, 4.0] {
            r.record(v);
        }
        let s = r.summary().expect("has samples");
        assert_eq!((s.n, s.max_ms), (4, 4.0), "the 100 ms frame has aged out");
        assert_eq!(r.total(), 5);
        assert_eq!(r.len(), 4);
    }

    #[test]
    fn values_that_are_not_measurements_are_ignored() {
        let mut r = Ring::new(4);
        r.record(f32::NAN);
        r.record(f32::INFINITY);
        r.record(-1.0);
        assert!(r.is_empty());
        r.record(2.5);
        assert_eq!(r.summary().map(|s| s.median_ms), Some(2.5));
    }
}
