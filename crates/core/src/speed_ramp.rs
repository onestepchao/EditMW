//! Port of `Model/SpeedRamp.swift`: variable-speed ramps over clip source time.

use serde::{Deserialize, Serialize};

/// A clip's speed changing over its footage: from `start_speed`, easing into the clip's own speed
/// between `in_from` and `in_to`, then easing out to `end_speed` between `out_from` and `out_to`.
/// Times are in the clip's source (seconds of footage), so a trim or split just shows a different
/// part of the same curve.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedRamp {
    pub in_from: f64,
    pub in_to: f64,
    pub out_from: f64,
    pub out_to: f64,
    pub start_speed: f64,
    pub end_speed: f64,
}

impl SpeedRamp {
    /// Speed at a point in the footage, with `mid` the clip's own speed. Eased in log speed.
    pub fn speed(&self, s: f64, mid: f64) -> f64 {
        if s < self.in_to {
            if s <= self.in_from {
                return self.start_speed;
            }
            return Self::blend(self.start_speed, mid, (s - self.in_from) / (self.in_to - self.in_from));
        }
        if s > self.out_from {
            if s >= self.out_to {
                return self.end_speed;
            }
            return Self::blend(mid, self.end_speed, (s - self.out_from) / (self.out_to - self.out_from));
        }
        mid
    }

    fn blend(a: f64, b: f64, u: f64) -> f64 {
        let e = u * u * (3.0 - 2.0 * u);
        (a.ln() + (b.ln() - a.ln()) * e).exp()
    }

    /// The slowest and fastest it plays.
    pub fn extremes(&self, mid: f64) -> (f64, f64) {
        let lo = self.start_speed.min(mid).min(self.end_speed);
        let hi = self.start_speed.max(mid).max(self.end_speed);
        (lo, hi)
    }

    fn marks(&self) -> [f64; 4] {
        [self.in_from, self.in_to, self.out_from, self.out_to]
    }

    /// Timeline seconds to play footage from `s0` to `s1` (negative if `s1` is before `s0`).
    pub fn span(&self, s0: f64, s1: f64, mid: f64) -> f64 {
        if s1 < s0 {
            return -self.span(s1, s0, mid);
        }
        let mut total = 0.0;
        let mut a = s0;
        let mut stops = [self.in_from, self.in_to, self.out_from, self.out_to, s1];
        stops.sort_by(|x, y| x.total_cmp(y));
        for m in stops {
            if m <= a {
                continue;
            }
            let b = m.min(s1);
            total += self.piece(a, b, mid);
            a = b;
            if a >= s1 {
                break;
            }
        }
        total
    }

    /// One stretch with no mark inside it: exact if the speed is constant, else Simpson's rule.
    fn piece(&self, a: f64, b: f64, mid: f64) -> f64 {
        if b <= a {
            return 0.0;
        }
        let va = self.speed(a, mid);
        let vb = self.speed(b, mid);
        let vm = self.speed((a + b) * 0.5, mid);
        if (va - vb).abs() < 1e-12 && (va - vm).abs() < 1e-12 {
            return (b - a) / va;
        }
        const N: usize = 24;
        let h = (b - a) / N as f64;
        let mut sum = 1.0 / va + 1.0 / vb;
        for i in 1..N {
            let weight = if i % 2 == 0 { 2.0 } else { 4.0 };
            sum += weight / self.speed(a + i as f64 * h, mid);
        }
        sum * h / 3.0
    }

    /// The footage reached after playing `dt` timeline seconds from `s0` (backwards if `dt < 0`).
    pub fn source(&self, s0: f64, dt: f64, mid: f64) -> f64 {
        if dt.abs() < 1e-12 {
            return s0;
        }
        let forward = dt > 0.0;
        let mut left = dt.abs();
        let mut a = s0;
        let mut stops: Vec<f64> = self
            .marks()
            .into_iter()
            .filter(|&m| if forward { m > s0 } else { m < s0 })
            .collect();
        if forward {
            stops.sort_by(|x, y| x.total_cmp(y));
        } else {
            stops.sort_by(|x, y| y.total_cmp(x));
        }
        for m in stops {
            let t = self.span(a, m, mid).abs();
            if t >= left {
                return self.solve(a, m, left, mid);
            }
            left -= t;
            a = m;
        }
        let v = self.speed(if forward { a + 1e-9 } else { a - 1e-9 }, mid);
        a + (if forward { 1.0 } else { -1.0 }) * left * v
    }

    fn solve(&self, a: f64, b: f64, time: f64, mid: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..40 {
            let m = (lo + hi) * 0.5;
            if self.span(a, a + (b - a) * m, mid).abs() < time {
                lo = m;
            } else {
                hi = m;
            }
        }
        a + (b - a) * (lo + hi) * 0.5
    }

    pub fn shifted(&self, d: f64) -> Self {
        Self {
            in_from: self.in_from + d,
            in_to: self.in_to + d,
            out_from: self.out_from + d,
            out_to: self.out_to + d,
            start_speed: self.start_speed,
            end_speed: self.end_speed,
        }
    }

    pub fn mirrored(&self, length: f64) -> Self {
        Self {
            in_from: length - self.out_to,
            in_to: length - self.out_from,
            out_from: length - self.in_to,
            out_to: length - self.in_from,
            start_speed: self.end_speed,
            end_speed: self.start_speed,
        }
    }

    /// A ramp drawn over a clip's footage `s0...s1`, with `points` as fractions `(p1, p2, p3, p4)`.
    pub fn drawn(
        s0: f64,
        s1: f64,
        points: (f64, f64, f64, f64),
        start: f64,
        end: f64,
        mid: f64,
    ) -> Option<Self> {
        let len = s1 - s0;
        let (p1, p2, p3, p4) = points;
        let has_in = p2 - p1 > 0.001;
        let has_out = p4 - p3 > 0.001;
        if (!has_in && !has_out) || len <= 0.0 {
            return None;
        }
        let at = |f: f64| s0 + len * f.clamp(0.0, 1.0);
        let in_from = if has_in { at(p1) } else { s0 };
        let in_to = if has_in { at(p2) } else { s0 };
        let out_from = if has_out { in_to.max(at(p3)) } else { s1 };
        let out_to = if has_out { in_to.max(at(p4)) } else { s1 };
        Some(Self {
            in_from,
            in_to,
            out_from,
            out_to,
            start_speed: if has_in { start } else { mid },
            end_speed: if has_out { end } else { mid },
        })
    }
}
