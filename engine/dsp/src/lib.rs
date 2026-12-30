//! SONIQ's non-interrupt playback worker DSP. Output callbacks only drain the ring.
//! Configure on the producer thread / control-message boundary. process() is
//! allocation-free and lock-free; a fixed-capacity pair of filter banks crossfades.
mod biquad;
pub mod preset;
use biquad::{max_eq_db, Coeff, Stage};
use engine_api::{DspActiveStages, EngineError, ErrorCode};
pub use engine_api::{DspConfig, FilterKind, PeqBand, ReplayGainMode, ReplayGainTags};
pub type DspError = EngineError;
pub const MAX_CHANNELS: usize = 32;
pub const MAX_BANDS: usize = 10;
const KNEE: f64 = 0.9440608762859234; // -0.5 dBFS
const CEILING: f64 = 0.9885530946569389; // -0.1 dBFS
const CROSSFADE_MS: u32 = 10;

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessStats {
    /// Per call, per scalar sample; count a limited/clipped sample only once.
    pub clipped_samples: u64,
    pub applied_preamp_db: f32,
}
fn invalid(s: &str) -> DspError {
    EngineError::new(ErrorCode::InvalidArgument, s)
}
fn valid_db(x: f32) -> bool {
    x.is_finite() && (-120. ..=120.).contains(&x)
}

#[derive(Clone)]
struct Bank {
    filters: [Stage; MAX_BANDS],
    len: usize,
    gain: f64,
    gain_db: f32,
    replay_gain: bool,
    peq: bool,
    limiter: bool,
}
impl Bank {
    fn build(rate: u32, cfg: &DspConfig, tags: ReplayGainTags) -> Result<Self, DspError> {
        cfg.validate()?;
        let (tag, peak) = match cfg.replay_gain {
            ReplayGainMode::Off => (Some(0.), None),
            ReplayGainMode::Track => (tags.track_gain_db, tags.track_peak),
            ReplayGainMode::Album => (tags.album_gain_db, tags.album_peak),
        };
        let mut gain_db = f64::from(cfg.preamp_db)
            + f64::from(
                tag.filter(|&x| valid_db(x))
                    .unwrap_or(cfg.fallback_preamp_db),
            );
        let mut filters = std::array::from_fn(|_| Stage::new(Coeff::default()));
        let mut len = 0;
        if cfg.peq_enabled {
            for b in cfg.bands.iter().filter(|b| b.enabled) {
                if b.gain_db == 0.
                    && matches!(
                        b.kind,
                        FilterKind::Peak | FilterKind::LowShelf | FilterKind::HighShelf
                    )
                {
                    continue;
                }
                filters[len] = Stage::new(Coeff::from_band(*b, rate));
                len += 1;
            }
        }
        // The metadata peak describes the *source*. Apply its cap before
        // compensating for the EQ cascade, or EQ boost can defeat the guard.
        if cfg.prevent_clipping {
            if let Some(p) = peak.filter(|v| v.is_finite() && *v > 0.) {
                gain_db = gain_db.min(-20. * f64::from(p).log10());
            }
        }
        if cfg.auto_preamp && len > 0 {
            gain_db -= max_eq_db(&filters[..len], &cfg.bands, rate);
        }
        let gain = 10f64.powf(gain_db / 20.);
        Ok(Self {
            filters,
            len,
            gain,
            gain_db: gain_db as f32,
            replay_gain: cfg.replay_gain != ReplayGainMode::Off,
            peq: cfg.peq_enabled,
            limiter: cfg.limiter_enabled,
        })
    }
    fn bypass(&self) -> bool {
        self.gain == 1. && self.len == 0 && !self.limiter && !self.replay_gain && !self.peq
    }
    fn reset(&mut self) {
        for x in &mut self.filters[..self.len] {
            x.reset()
        }
    }
    #[inline]
    fn sample(&mut self, x: f64, ch: usize, vol: f64) -> (f64, bool) {
        let mut y = if x.is_finite() { x * self.gain } else { 0. };
        for stage in &mut self.filters[..self.len] {
            y = stage.sample(y, ch);
        }
        y *= vol;
        if !y.is_finite() {
            return (0., true);
        }
        let a = y.abs();
        if self.limiter && a > KNEE {
            let span = CEILING - KNEE;
            // Continuous first derivative at the knee, transparent below it.
            let limited = KNEE + span * ((a - KNEE) / span).tanh();
            (limited.copysign(y), true)
        } else {
            (y, a >= 1.)
        }
    }
}

/// Not shared between threads. The playback worker owns this instance and feeds
/// the lock-free sink ring. Source format changes construct a new processor.
pub struct Processor {
    rate: u32,
    channels: usize,
    channel: usize,
    current: Bank,
    previous: Option<Bank>,
    queued: Option<Bank>,
    cross_remaining: u32,
    fade_len: u32,
    volume: f64,
    target_volume: f64,
    volume_remaining: u32,
}
impl Processor {
    pub fn new(
        rate: u32,
        channels: usize,
        cfg: &DspConfig,
        tags: ReplayGainTags,
    ) -> Result<Self, DspError> {
        if !(8000..=768000).contains(&rate) || !(1..=MAX_CHANNELS).contains(&channels) {
            return Err(invalid("Unsupported sample rate / channel count"));
        }
        Ok(Self {
            rate,
            channels,
            channel: 0,
            current: Bank::build(rate, cfg, tags)?,
            previous: None,
            queued: None,
            cross_remaining: 0,
            fade_len: (rate * CROSSFADE_MS / 1000).max(1),
            volume: 1.,
            target_volume: 1.,
            volume_remaining: 0,
        })
    }
    /// Build new coefficients and auto-preamp outside output callbacks. Replace an
    /// already queued transition rather than abruptly cutting an in-progress fade.
    pub fn set_config(&mut self, cfg: &DspConfig, tags: ReplayGainTags) -> Result<(), DspError> {
        let bank = Bank::build(self.rate, cfg, tags)?;
        if self.cross_remaining > 0 {
            self.queued = Some(bank);
        } else {
            self.start_transition(bank);
        }
        Ok(())
    }
    fn start_transition(&mut self, bank: Bank) {
        self.previous = Some(std::mem::replace(&mut self.current, bank));
        self.cross_remaining = self.fade_len;
    }
    /// The caller sets unity for hardware volume or system passthrough.
    pub fn set_volume(&mut self, linear: f32) -> Result<(), DspError> {
        if !(0.0..=1.0).contains(&linear) {
            return Err(invalid("Software volume must be in [0,1]"));
        }
        let v = f64::from(linear);
        if v != self.target_volume {
            self.target_volume = v;
            self.volume_remaining = self.fade_len;
        }
        Ok(())
    }
    /// Reset IIR history and discard superseded transitions after seeking. Does
    /// not clear the selected preset or volume.
    pub fn reset(&mut self) {
        if let Some(last) = self.queued.take() {
            self.current = last;
        }
        self.previous = None;
        self.cross_remaining = 0;
        self.channel = 0;
        self.current.reset();
        self.volume = self.target_volume;
        self.volume_remaining = 0;
    }
    pub fn is_transitioning(&self) -> bool {
        self.cross_remaining != 0 || self.volume_remaining != 0
    }
    pub fn is_bypass(&self) -> bool {
        self.current.bypass() && !self.is_transitioning() && self.volume == 1.
    }
    pub fn applied_preamp_db(&self) -> f32 {
        self.current.gain_db
    }
    pub fn stages(&self) -> DspActiveStages {
        let old = self.previous.as_ref();
        DspActiveStages {
            replay_gain: self.current.replay_gain || old.is_some_and(|b| b.replay_gain),
            peq: self.current.peq || old.is_some_and(|b| b.peq),
            limiter: self.current.limiter || old.is_some_and(|b| b.limiter),
            software_volume: self.target_volume != 1. || self.volume_remaining != 0,
            resampler: false,
        }
    }
    pub fn process(&mut self, data: &mut [f32]) -> ProcessStats {
        let mut stats = ProcessStats {
            applied_preamp_db: self.current.gain_db,
            ..ProcessStats::default()
        };
        if self.is_bypass() {
            // No writes: preserves all original f32 bits, including signed zero.
            stats.clipped_samples = data.iter().filter(|x| x.abs() >= 1.).count() as u64;
            self.channel = (self.channel + data.len() % self.channels) % self.channels;
            return stats;
        }
        for x in data {
            if self.channel == 0 && self.volume_remaining > 0 {
                self.volume +=
                    (self.target_volume - self.volume) / f64::from(self.volume_remaining);
                self.volume_remaining -= 1;
                if self.volume_remaining == 0 {
                    self.volume = self.target_volume;
                }
            }
            let input = f64::from(*x);
            let (mut y, mut clipped) = self.current.sample(input, self.channel, self.volume);
            if let Some(old) = &mut self.previous {
                let (prior, was_clipped) = old.sample(input, self.channel, self.volume);
                let t =
                    f64::from(self.fade_len + 1 - self.cross_remaining) / f64::from(self.fade_len);
                y = prior + (y - prior) * t;
                clipped |= was_clipped;
            }
            stats.clipped_samples += u64::from(clipped);
            *x = y.clamp(-f64::from(f32::MAX), f64::from(f32::MAX)) as f32;
            self.channel += 1;
            if self.channel == self.channels {
                self.channel = 0;
                if self.cross_remaining > 0 {
                    self.cross_remaining -= 1;
                    if self.cross_remaining == 0 {
                        self.previous = None;
                        if let Some(next) = self.queued.take() {
                            self.start_transition(next);
                        }
                    }
                }
            }
        }
        stats.applied_preamp_db = self.current.gain_db;
        stats
    }
}
