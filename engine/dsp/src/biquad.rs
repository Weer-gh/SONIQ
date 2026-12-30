//! RBJ Audio EQ Cookbook filters (transposed direct form II).
//! Coefficients and delay states use f64 even when the audio interchange is f32.
use super::{FilterKind, PeqBand, MAX_CHANNELS};
use std::f64::consts::PI;

#[derive(Clone, Copy, Default)]
pub(super) struct Coeff {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coeff {
    pub fn from_band(band: PeqBand, rate: u32) -> Self {
        let w = 2.0 * PI * effective_frequency(band.freq_hz, rate) / f64::from(rate);
        let (s, c) = w.sin_cos();
        let a = 10_f64.powf(f64::from(band.gain_db) / 40.0);
        let alpha = s / (2.0 * f64::from(band.q));
        let shelf = 2.0 * a.sqrt() * alpha;
        let (b0, b1, b2, a0, a1, a2) = match band.kind {
            FilterKind::Peak => (
                1. + alpha * a,
                -2. * c,
                1. - alpha * a,
                1. + alpha / a,
                -2. * c,
                1. - alpha / a,
            ),
            FilterKind::LowPass => (
                (1. - c) / 2.,
                1. - c,
                (1. - c) / 2.,
                1. + alpha,
                -2. * c,
                1. - alpha,
            ),
            FilterKind::HighPass => (
                (1. + c) / 2.,
                -(1. + c),
                (1. + c) / 2.,
                1. + alpha,
                -2. * c,
                1. - alpha,
            ),
            FilterKind::LowShelf => (
                a * ((a + 1.) - (a - 1.) * c + shelf),
                2. * a * ((a - 1.) - (a + 1.) * c),
                a * ((a + 1.) - (a - 1.) * c - shelf),
                (a + 1.) + (a - 1.) * c + shelf,
                -2. * ((a - 1.) + (a + 1.) * c),
                (a + 1.) + (a - 1.) * c - shelf,
            ),
            FilterKind::HighShelf => (
                a * ((a + 1.) + (a - 1.) * c + shelf),
                -2. * a * ((a - 1.) + (a + 1.) * c),
                a * ((a + 1.) + (a - 1.) * c - shelf),
                (a + 1.) - (a - 1.) * c + shelf,
                2. * ((a - 1.) - (a + 1.) * c),
                (a + 1.) - (a - 1.) * c - shelf,
            ),
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
    fn mag_squared(self, w: f64) -> f64 {
        // Evaluate the conjugate-symmetric polynomial after multiplying by e^jw.
        // This form reduces cancellation at frequencies near DC/Nyquist.
        let (s, c) = w.sin_cos();
        let n_re = self.b1 + (self.b0 + self.b2) * c;
        let n_im = (self.b0 - self.b2) * s;
        let d_re = self.a1 + (1.0 + self.a2) * c;
        let d_im = (1.0 - self.a2) * s;
        (n_re * n_re + n_im * n_im) / (d_re * d_re + d_im * d_im).max(1e-300)
    }
}

/// At low source rates (e.g. 22.05 kHz) a preset's original cutoff can lie above
/// Nyquist. Keep the saved preset unchanged and clamp the designed digital filter.
fn effective_frequency(f: f32, rate: u32) -> f64 {
    f64::from(f).min(0.495 * f64::from(rate))
}

#[derive(Clone)]
pub(super) struct Stage {
    pub coeff: Coeff,
    z1: [f64; MAX_CHANNELS],
    z2: [f64; MAX_CHANNELS],
}
impl Stage {
    pub fn new(coeff: Coeff) -> Self {
        Self {
            coeff,
            z1: [0.; MAX_CHANNELS],
            z2: [0.; MAX_CHANNELS],
        }
    }
    pub fn reset(&mut self) {
        self.z1.fill(0.);
        self.z2.fill(0.);
    }
    #[inline]
    pub fn sample(&mut self, x: f64, ch: usize) -> f64 {
        let c = self.coeff;
        let y = c.b0 * x + self.z1[ch];
        let s1 = c.b1 * x - c.a1 * y + self.z2[ch];
        let s2 = c.b2 * x - c.a2 * y;
        if !y.is_finite() || !s1.is_finite() || !s2.is_finite() {
            self.z1[ch] = 0.;
            self.z2[ch] = 0.;
            return 0.;
        }
        // Avoid denormal filter tails (well beyond useful audio precision).
        self.z1[ch] = if s1.abs() < 1e-30 { 0. } else { s1 };
        self.z2[ch] = if s2.abs() < 1e-30 { 0. } else { s2 };
        y
    }
}

/// Search the *cascade* response, not the sum of slider gains. Include DC,
/// Nyquist and all filter centres (for high-Q resonances), plus a log sweep and
/// local refinement around each local maximum. Computed on configuration, not audio.
pub(super) fn max_eq_db(stages: &[Stage], bands: &[PeqBand], rate: u32) -> f64 {
    if stages.is_empty() {
        return 0.;
    }
    let nyquist = f64::from(rate) / 2.;
    let db = |f: f64| {
        let w = PI * f / nyquist;
        stages
            .iter()
            .map(|x| 10. * x.coeff.mag_squared(w).max(1e-30).log10())
            .sum::<f64>()
    };
    let mut best = 0_f64.max(db(0.)).max(db(nyquist));
    let mut freqs = Vec::with_capacity(1500);
    freqs.push(0.);
    for n in 0..=1024 {
        freqs.push((nyquist.ln() * f64::from(n) / 1024.).exp());
    }
    // Log-spacing alone is sparse close to Nyquist. Add a mirrored high-frequency
    // sweep: bilinear warping can produce very narrow resonances there.
    for n in 0..=384 {
        freqs.push(nyquist - (nyquist.ln() * f64::from(n) / 384.).exp());
    }
    for b in bands.iter().filter(|b| b.enabled) {
        freqs.push(effective_frequency(b.freq_hz, rate));
    }
    freqs.push(nyquist);
    freqs.sort_by(f64::total_cmp);
    let mut prevprev = (freqs[0], db(freqs[0]));
    let mut prev = prevprev;
    for &freq in freqs.iter().skip(1) {
        let here = (freq, db(freq));
        best = best.max(here.1);
        if prev.1 > prevprev.1 && prev.1 >= here.1 {
            let (mut lo, mut hi) = (prevprev.0, here.0);
            for _ in 0..20 {
                let x = lo + (hi - lo) / 3.;
                let y = hi - (hi - lo) / 3.;
                if db(x) < db(y) {
                    lo = x
                } else {
                    hi = y
                }
            }
            best = best.max(db((lo + hi) * 0.5));
        }
        prevprev = prev;
        prev = here;
    }
    best.max(0.)
}
