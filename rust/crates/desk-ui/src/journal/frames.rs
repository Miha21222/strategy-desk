//! The once-a-minute frame summary. The per-frame half is one store into a
//! preallocated ring and three comparisons; sorting and the one string happen
//! in [`FrameSummary::take`], once per summary.

use super::Screen;
use crate::perf::percentiles;

/// A frame slower than this counts as slow (two vsyncs at 60 Hz).
pub const SLOW_MS: f32 = 33.0;
/// A frame slower than this is also journaled on its own, with its screen.
pub const VERY_SLOW_MS: f32 = 100.0;
/// Samples kept for the percentiles: a minute at 60 fps fits. Past it the
/// ring keeps the newest; counts and the maximum stay exact.
pub const RING: usize = 4096;

/// What one summary says (a journal event's fields).
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub frames: u64,
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
    pub max_ms: f32,
    /// Frames over [`SLOW_MS`].
    pub slow: u32,
    /// Frames over [`VERY_SLOW_MS`].
    pub very_slow: u32,
    /// Where the very slow frames were: `day:2 chat:1`, empty for none.
    pub very_slow_on: String,
}

/// Frame times since the last summary.
pub struct FrameSummary {
    ring: Vec<f32>,
    next: usize,
    frames: u64,
    max: f32,
    slow: u32,
    very_slow: u32,
    very_slow_on: [u32; Screen::ALL.len()],
}

impl Default for FrameSummary {
    fn default() -> Self {
        Self {
            ring: Vec::with_capacity(RING),
            next: 0,
            frames: 0,
            max: 0.0,
            slow: 0,
            very_slow: 0,
            very_slow_on: [0; Screen::ALL.len()],
        }
    }
}

impl FrameSummary {
    /// One frame of `ms` on `screen`; `true` when it was very slow.
    pub fn push(&mut self, ms: f32, screen: Screen) -> bool {
        if !ms.is_finite() || ms < 0.0 {
            return false;
        }
        if self.ring.len() < RING {
            self.ring.push(ms);
        } else {
            self.ring[self.next] = ms;
            self.next = (self.next + 1) % RING;
        }
        self.frames += 1;
        self.max = self.max.max(ms);
        if ms > SLOW_MS {
            self.slow += 1;
        }
        let very = ms > VERY_SLOW_MS;
        if very {
            self.very_slow += 1;
            self.very_slow_on[screen as usize] += 1;
        }
        very
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The summary so far, and a fresh start (the ring's memory is kept).
    pub fn take(&mut self) -> Summary {
        let p = percentiles(&mut self.ring);
        let mut on = String::new();
        for (s, n) in Screen::ALL.iter().zip(self.very_slow_on) {
            if n > 0 {
                if !on.is_empty() {
                    on.push(' ');
                }
                on.push_str(s.as_str());
                on.push(':');
                on.push_str(&n.to_string());
            }
        }
        let out = Summary {
            frames: self.frames,
            p50: p.map_or(0.0, |p| p.p50),
            p95: p.map_or(0.0, |p| p.p95),
            p99: p.map_or(0.0, |p| p.p99),
            max_ms: self.max,
            slow: self.slow,
            very_slow: self.very_slow,
            very_slow_on: on,
        };
        self.ring.clear();
        self.next = 0;
        self.frames = 0;
        self.max = 0.0;
        self.slow = 0;
        self.very_slow = 0;
        self.very_slow_on = [0; Screen::ALL.len()];
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_is_summarised_and_starts_over() {
        let mut f = FrameSummary::default();
        for i in 1..=100 {
            assert!(!f.push(i as f32 * 0.2, Screen::Day));
        }
        assert!(!f.push(40.0, Screen::Chat));
        assert!(f.push(150.0, Screen::Chat));
        assert!(f.push(120.0, Screen::Day));
        assert!(
            !f.push(f32::NAN, Screen::Day),
            "a bad sample is not a frame"
        );
        let s = f.take();
        assert_eq!(s.frames, 103);
        assert_eq!((s.slow, s.very_slow), (3, 2));
        assert_eq!(s.max_ms, 150.0);
        assert_eq!(s.very_slow_on, "day:1 chat:1");
        assert!((s.p50 - 10.4).abs() < 1e-3, "{}", s.p50);
        assert_eq!(s.p99, 120.0);
        let empty = f.take();
        assert_eq!(
            (
                empty.frames,
                empty.p50,
                empty.max_ms,
                empty.very_slow_on.as_str()
            ),
            (0, 0.0, 0.0, "")
        );
    }

    #[test]
    fn the_ring_keeps_the_newest_and_never_grows() {
        let mut f = FrameSummary::default();
        let cap = f.ring.capacity();
        for _ in 0..RING {
            f.push(50.0, Screen::Settings);
        }
        for _ in 0..RING {
            f.push(1.0, Screen::Settings);
        }
        assert_eq!(f.ring.capacity(), cap);
        let s = f.take();
        assert_eq!(s.frames, 2 * RING as u64);
        assert_eq!((s.p99, s.max_ms, s.slow), (1.0, 50.0, RING as u32));
        assert_eq!(
            f.ring.capacity(),
            cap,
            "the memory is kept for the next minute"
        );
    }
}
