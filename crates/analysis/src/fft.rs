//! Pure-Rust radix-2 Cooley-Tukey FFT/IFFT and Hann window helpers for offline
//! beat detection (`media_analyzer`) and spectral Voice Isolation (`audio_enhancer`).

use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, Default)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

impl Complex {
    #[inline]
    pub fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    #[inline]
    pub fn mag(self) -> f64 {
        (self.re * self.re + self.im * self.im).sqrt()
    }
}

/// In-place iterative radix-2 FFT (`inverse = false`) or IFFT (`inverse = true`).
/// `buf.len()` MUST be a power of two.
pub fn fft_in_place(buf: &mut [Complex], inverse: bool) {
    let n = buf.len();
    debug_assert!(n.is_power_of_two());
    if n <= 1 {
        return;
    }

    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            buf.swap(i, j);
        }
    }

    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let ang = sign * 2.0 * PI / (len as f64);
        let wlen = Complex::new(ang.cos(), ang.sin());
        let mut i = 0;
        while i < n {
            let mut w = Complex::new(1.0, 0.0);
            for k in 0..half {
                let u = buf[i + k];
                let v_raw = buf[i + k + half];
                let v = Complex::new(
                    v_raw.re * w.re - v_raw.im * w.im,
                    v_raw.re * w.im + v_raw.im * w.re,
                );
                buf[i + k] = Complex::new(u.re + v.re, u.im + v.im);
                buf[i + k + half] = Complex::new(u.re - v.re, u.im - v.im);
                w = Complex::new(
                    w.re * wlen.re - w.im * wlen.im,
                    w.re * wlen.im + w.im * wlen.re,
                );
            }
            i += len;
        }
        len <<= 1;
    }

    if inverse {
        let inv_n = 1.0 / (n as f64);
        for c in buf.iter_mut() {
            c.re *= inv_n;
            c.im *= inv_n;
        }
    }
}

pub fn hann_window(n: usize) -> Vec<f32> {
    let denom = n.max(1) as f64;
    (0..n)
        .map(|i| (0.5 * (1.0 - (2.0 * PI * i as f64 / denom).cos())) as f32)
        .collect()
}
