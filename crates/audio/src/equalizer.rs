//! Exact Rust port of `Engine/EqualizerFilter.swift` and `Model/Equalizer.swift` span processing:
//! 4 cascaded RBJ Audio EQ Cookbook biquad sections (80 Hz Low-Cut HighPass + 150 Hz Low Shelf
//! + 1 kHz Peaking Bell + 5 kHz High Shelf) with per-sample exponential coefficient smoothing
//! (~3 ms time constant) so clip transitions and live slider drags never click.

use std::f64::consts::PI;

use editroom_core::{Equalizer, EqualizerSpan};

const NUM_SECTIONS: usize = 1 + Equalizer::BAND_COUNT;

/// Normalized biquad coefficients `[b0, b1, b2, a1, a2]` (divided by `a0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiquadCoeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl BiquadCoeffs {
    pub const FLAT: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    #[inline]
    fn angle(hz: f64, rate: f64) -> f64 {
        2.0 * PI * hz.min(0.45 * rate) / rate.max(1.0)
    }

    pub fn bell(hz: f64, db: f64, q: f64, rate: f64) -> Self {
        let a = 10.0_f64.powf(db / 40.0);
        let w = Self::angle(hz, rate);
        let al = w.sin() / (2.0 * q);
        let c = w.cos();
        let a0 = 1.0 + al / a;
        Self {
            b0: (1.0 + al * a) / a0,
            b1: (-2.0 * c) / a0,
            b2: (1.0 - al * a) / a0,
            a1: (-2.0 * c) / a0,
            a2: (1.0 - al / a) / a0,
        }
    }

    pub fn shelf(high: bool, hz: f64, db: f64, q: f64, rate: f64) -> Self {
        let a = 10.0_f64.powf(db / 40.0);
        let w = Self::angle(hz, rate);
        let c = (if high { -1.0 } else { 1.0 }) * w.cos();
        let s = 2.0 * a.sqrt() * w.sin() / (2.0 * q);
        let a0 = (a + 1.0) + (a - 1.0) * c + s;
        let k = if high { -1.0 } else { 1.0 };
        Self {
            b0: a * ((a + 1.0) - (a - 1.0) * c + s) / a0,
            b1: k * 2.0 * a * ((a - 1.0) - (a + 1.0) * c) / a0,
            b2: a * ((a + 1.0) - (a - 1.0) * c - s) / a0,
            a1: k * -2.0 * ((a - 1.0) + (a + 1.0) * c) / a0,
            a2: ((a + 1.0) + (a - 1.0) * c - s) / a0,
        }
    }

    pub fn high_pass(hz: f64, q: f64, rate: f64) -> Self {
        let w = Self::angle(hz, rate);
        let c = w.cos();
        let al = w.sin() / (2.0 * q);
        let a0 = 1.0 + al;
        Self {
            b0: (1.0 + c) * 0.5 / a0,
            b1: -(1.0 + c) / a0,
            b2: (1.0 + c) * 0.5 / a0,
            a1: (-2.0 * c) / a0,
            a2: (1.0 - al) / a0,
        }
    }

    #[inline]
    fn lerp_toward(&mut self, target: &Self, alpha: f64) {
        self.b0 += (target.b0 - self.b0) * alpha;
        self.b1 += (target.b1 - self.b1) * alpha;
        self.b2 += (target.b2 - self.b2) * alpha;
        self.a1 += (target.a1 - self.a1) * alpha;
        self.a2 += (target.a2 - self.a2) * alpha;
    }
}

#[derive(Clone, Copy, Default)]
struct BiquadState {
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
}

impl BiquadState {
    #[inline]
    fn process_stereo(&mut self, l: f64, r: f64, c: &BiquadCoeffs) -> (f64, f64) {
        let yl = c.b0 * l + self.z1_l;
        self.z1_l = c.b1 * l - c.a1 * yl + self.z2_l;
        self.z2_l = c.b2 * l - c.a2 * yl;

        let yr = c.b0 * r + self.z1_r;
        self.z1_r = c.b1 * r - c.a1 * yr + self.z2_r;
        self.z2_r = c.b2 * r - c.a2 * yr;
        (yl, yr)
    }
}

#[derive(Clone)]
pub struct EqualizerFilter {
    rate: f64,
    target: Option<Equalizer>,
    current_coeffs: [BiquadCoeffs; NUM_SECTIONS],
    target_coeffs: [BiquadCoeffs; NUM_SECTIONS],
    states: [BiquadState; NUM_SECTIONS],
    jump: bool,
    fading_frames: usize,
    passes: bool,
}

impl Default for EqualizerFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl EqualizerFilter {
    pub fn new() -> Self {
        Self {
            rate: 0.0,
            target: None,
            current_coeffs: [BiquadCoeffs::FLAT; NUM_SECTIONS],
            target_coeffs: [BiquadCoeffs::FLAT; NUM_SECTIONS],
            states: [BiquadState::default(); NUM_SECTIONS],
            jump: true,
            fading_frames: 0,
            passes: true,
        }
    }

    pub fn passes(&self) -> bool {
        self.passes
    }

    fn compute_coeffs(eq: Option<Equalizer>, rate: f64) -> [BiquadCoeffs; NUM_SECTIONS] {
        let mut out = [BiquadCoeffs::FLAT; NUM_SECTIONS];
        if rate <= 0.0 {
            return out;
        }
        if let Some(eq) = eq {
            if eq.cut_rumble {
                out[0] = BiquadCoeffs::high_pass(Equalizer::RUMBLE_HZ, Equalizer::RUMBLE_Q, rate);
            }
            for (i, b) in eq.bands().iter().enumerate() {
                if b.db.abs() > 0.001 {
                    out[i + 1] = if i == 1 {
                        BiquadCoeffs::bell(b.hz, b.db, b.q, rate)
                    } else {
                        BiquadCoeffs::shelf(i == 2, b.hz, b.db, b.q, rate)
                    };
                }
            }
        }
        out
    }

    fn apply_target(&mut self) {
        if self.rate <= 0.0 {
            return;
        }
        self.target_coeffs = Self::compute_coeffs(self.target, self.rate);
        if self.jump {
            self.current_coeffs = self.target_coeffs;
        }
    }

    /// Updates active equalizer target (`None` or inactive glides smoothly back to flat).
    pub fn set(&mut self, eq: Option<Equalizer>) {
        let live = eq.filter(|e| e.is_active());
        if live == self.target {
            return;
        }
        if live.is_none() && !self.jump {
            self.fading_frames = (0.05 * self.rate.max(48_000.0)) as usize;
        }
        self.target = live;
        self.apply_target();
        self.passes = self.target.is_none() && self.fading_frames == 0;
    }

    /// Clears filter history after a seek/jump so new settings land immediately without ring-out.
    pub fn reset(&mut self) {
        self.states = [BiquadState::default(); NUM_SECTIONS];
        self.jump = true;
        self.fading_frames = 0;
        self.apply_target();
        self.passes = self.target.is_none();
    }

    /// Filters interleaved stereo `samples` (`frames * 2` floats) in place at sample rate `rate`.
    pub fn process_stereo(&mut self, samples: &mut [f32], rate: f64) {
        let frames = samples.len() / 2;
        if frames == 0 || rate <= 0.0 {
            return;
        }
        if (self.rate - rate).abs() > 1e-3 {
            self.rate = rate;
            self.jump = true;
            self.states = [BiquadState::default(); NUM_SECTIONS];
            self.apply_target();
        }
        let step_alpha = (1.0 / (0.003 * rate)).clamp(1e-5, 1.0);
        let jumping = self.jump;
        self.jump = false;
        if jumping {
            self.current_coeffs = self.target_coeffs;
        }

        for f in 0..frames {
            if !jumping {
                for s in 0..NUM_SECTIONS {
                    self.current_coeffs[s].lerp_toward(&self.target_coeffs[s], step_alpha);
                }
            }
            let mut l = samples[f * 2] as f64;
            let mut r = samples[f * 2 + 1] as f64;
            for s in 0..NUM_SECTIONS {
                let (nl, nr) = self.states[s].process_stereo(l, r, &self.current_coeffs[s]);
                l = nl;
                r = nr;
            }
            samples[f * 2] = l as f32;
            samples[f * 2 + 1] = r as f32;
        }

        if self.target.is_none() {
            self.fading_frames = self.fading_frames.saturating_sub(frames);
        }
        self.passes = self.target.is_none() && self.fading_frames == 0;
    }

    /// Filters interleaved stereo `samples` starting at timeline time `at`, applying each clip's
    /// `EqualizerSpan` across its timeline range and gliding across boundaries (`Equalizer.swift`).
    pub fn process_spans(
        &mut self,
        samples: &mut [f32],
        rate: f64,
        at: f64,
        spans: &[EqualizerSpan],
    ) {
        let frames = samples.len() / 2;
        if frames == 0 || rate <= 0.0 {
            return;
        }
        if spans.is_empty() && self.passes {
            return;
        }
        let mut done = 0usize;
        while done < frames {
            let now = at + (done as f64) / rate;
            let span = spans.iter().find(|s| now >= s.start - 1e-9 && now < s.end);
            let next = spans
                .iter()
                .flat_map(|s| [s.start, s.end])
                .filter(|&edge| edge > now + 1e-9)
                .reduce(f64::min)
                .unwrap_or(f64::INFINITY);
            let n = if next.is_finite() {
                (frames - done).min((((next - now) * rate).ceil() as usize).max(1))
            } else {
                frames - done
            };
            self.set(span.map(|s| s.eq));
            if !self.passes {
                self.process_stereo(&mut samples[done * 2..(done + n) * 2], rate);
            }
            done += n;
        }
    }
}
