//! Single ownership: one producer thread decodes, resamples, stages commands, and
//! opens/closes devices. The device callback exclusively consumes the PCM ring.
use crate::{
    err,
    output::{Route, UsbAttachment},
    ErrCode, E,
};
use decoder::TrackDecoder;
use dsp::Processor;
use engine_api::*;
use resampler::{Quality, Resampler};
use serde::Serialize;
use std::{
    fs::File,
    os::fd::{AsFd, OwnedFd},
    path::PathBuf,
    sync::{
        atomic::Ordering,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError},
        Arc, RwLock,
    },
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(crate) enum Source {
    Path(PathBuf),
    File(Arc<File>, u64, Option<u64>),
}
impl Source {
    fn open(&self) -> Result<TrackDecoder, E> {
        match self {
            Self::Path(path) => TrackDecoder::open_path(path),
            Self::File(file, offset, len) => {
                TrackDecoder::open_fd_range(file.as_fd(), *offset, *len, None)
            }
        }
    }
}
pub(crate) enum Action {
    Load(Source, u64, bool),
    Queue(Source),
    ClearNext,
    ResumeAfterFocus,
    Control(EngineCommand),
    Quality(Quality),
    Attach(OwnedFd, i32),
    Detach(i32, SyncSender<()>),
    Shutdown,
}
#[derive(Clone, Default, Serialize)]
pub(crate) struct View {
    #[serde(flatten)]
    pub snapshot: EngineSnapshot,
    pub load_sequence: u64,
    pub track_sequence: u64,
    pub ended: bool,
    pub warning: Option<String>,
    pub usb_diagnostics: Option<crate::usb_stats::UsbDiagnostics>,
    pub last_usb_fault: Option<String>,
    pub usb_paused: bool,
    pub android_device_id: Option<i32>,
    pub volume_fallback: bool,
    pub applied_volume_linear: Option<f32>,
    pub bit_perfect_requested: bool,
    pub bit_perfect_blocker: Option<BitPerfectReason>,
    pub usb_volume_capability: Option<String>,
    pub usb_hardware_verified: bool,
    pub usb_hardware_note: Option<String>,
}
struct Track {
    source: Source,
    fmt: SourceFormat,
    precision: Precision,
    duration: u64,
    tags: ReplayGainTags,
    dec: TrackDecoder,
}
#[derive(Clone)]
struct Visible {
    source: Source,
    fmt: SourceFormat,
    precision: Precision,
    duration: u64,
}
impl Track {
    fn new(source: Source, start: u64) -> Result<Self, E> {
        let mut dec = source.open()?;
        if start > 0 {
            dec.seek_ms(start)?;
        }
        let info = dec.info();
        let fmt = info.source_format();
        Ok(Self {
            source,
            fmt,
            duration: info.duration_ms.unwrap_or(0),
            precision: info.precision,
            tags: info.replay_gain,
            dec,
        })
    }
    fn visible(&self) -> Visible {
        Visible {
            source: self.source.clone(),
            fmt: self.fmt.clone(),
            duration: self.duration,
            precision: self.precision,
        }
    }
}
struct Pipeline {
    visible: Visible,
    track: Track,
    dsp: Processor,
    resampler: Resampler,
    route: Route,
    scratch: Vec<f32>,
    pending: Vec<f32>,
    at: usize,
    produced: u64,
    before: u64,
    offset: u64,
    epoch: u64,
    refilling: bool,
    eof: bool,
    boundary: Option<(u64, Visible)>,
    clips: u64,
    staged_clips: u64,
    base_xruns: u64,
    base_short: u64,
    started: bool,
    applied_volume: f32,
    hardware_checked: Instant,
}
// Keep this guard on the worker, never the sink callback. With rate conversion
// disabled it is a complete no-op, preserving even the exact f32 bit patterns.
// The limiter's -0.1 dBFS ceiling applies to regenerated PCM as well as input.
fn post_src_guard(samples: &mut [f32], active: bool, limiter: bool) -> u64 {
    if !active {
        return 0;
    }
    const CEILING: f32 = 0.9885531;
    let mut count = 0u64;
    for x in samples {
        if limiter && x.abs() > CEILING {
            *x = x.clamp(-CEILING, CEILING);
            count += 1;
        } else if x.abs() >= 1.0 {
            count += 1;
        }
    }
    count
}
#[cfg(test)]
mod src_guard_tests {
    use super::*;
    #[test]
    fn strict_bypass_is_bit_exact_even_above_ceiling() {
        let mut a = [1.05, -1.05, -0.0, 0.5];
        let before = a.map(f32::to_bits);
        assert_eq!(post_src_guard(&mut a, false, true), 0);
        assert_eq!(a.map(f32::to_bits), before);
    }
    #[test]
    fn regenerated_headroom_is_counted_with_and_without_limiter() {
        let mut a = [1.01, -1.05, 1., 0.999, -0.75];
        assert_eq!(post_src_guard(&mut a, true, false), 3);
        assert_eq!(a, [1.01, -1.05, 1., 0.999, -0.75]);
        assert_eq!(post_src_guard(&mut a, true, true), 4);
        assert_eq!(a, [0.9885531, -0.9885531, 0.9885531, 0.9885531, -0.75]);
    }
}
impl Pipeline {
    fn new(
        track: Track,
        offset: u64,
        mode: OutputMode,
        usb: Option<&UsbAttachment>,
        cfg: &DspConfig,
        quality: Quality,
        vol: VolumeMode,
        gain: f32,
        strict: bool,
    ) -> Result<Self, E> {
        let mut route = Route::open(&track.fmt, mode, usb)?;
        let mut dsp = Processor::new(
            track.fmt.sample_rate,
            track.fmt.channels as usize,
            cfg,
            track.tags,
        )?;
        let eligible = strict_source_reason(&track.visible(), &route, cfg).is_none();
        let applied_volume = apply_volume(&mut route, vol, gain, strict, eligible);
        // A newly opened stream starts at the selected gain (including true mute).
        // The output's attack envelope owns startup, not a simultaneous ramp from unity.
        dsp.reset();
        let resampler = Resampler::new(
            track.fmt.sample_rate,
            route.format.sample_rate,
            track.fmt.channels as usize,
            quality,
        )?;
        Ok(Self {
            visible: track.visible(),
            track,
            dsp,
            resampler,
            route,
            scratch: Vec::new(),
            pending: Vec::new(),
            at: 0,
            produced: 0,
            before: 0,
            offset,
            epoch: 0,
            refilling: true,
            eof: false,
            boundary: None,
            clips: 0,
            staged_clips: 0,
            base_xruns: 0,
            base_short: 0,
            started: false,
            applied_volume,
            hardware_checked: Instant::now(),
        })
    }
    fn written(&self) -> u64 {
        self.route.completed_media_frames()
    }
    fn position(&self) -> u64 {
        let ms = self.offset.saturating_add(
            self.written().saturating_sub(self.before) * 1000
                / u64::from(self.route.format.sample_rate.max(1)),
        );
        if self.visible.duration > 0 {
            ms.min(self.visible.duration)
        } else {
            ms
        }
    }
    fn transition(&mut self, sequence: &mut u64) {
        if self
            .boundary
            .as_ref()
            .is_some_and(|(at, _)| self.written() >= *at)
        {
            if let Some((at, next)) = self.boundary.take() {
                self.visible = next;
                self.before = at;
                self.offset = 0;
                *sequence = sequence.saturating_add(1);
                self.base_short = self.route.clock.shortages.load(Ordering::Relaxed);
                self.base_xruns = self.route.xruns();
                self.clips = std::mem::take(&mut self.staged_clips);
            }
        }
    }
    fn pump(
        &mut self,
        next: &mut Option<Track>,
        cfg: &DspConfig,
        quality: Quality,
        strict: bool,
    ) -> Result<bool, E> {
        // Decode in bursts. A large ring tolerates scheduling stalls without spinning
        // the worker for every frame; commands are still handled immediately.
        if self.route.writer.free_samples() == 0 {
            self.refilling = false;
        }
        if !self.refilling
            && !self
                .route
                .writer
                .needs_refill(self.route.writer.capacity() * 3 / 4)
        {
            return Ok(false);
        }
        self.refilling = true;
        if self.at < self.pending.len() {
            let n = self.route.writer.write(&self.pending[self.at..]);
            self.at += n;
            self.produced += (n / self.route.format.channels as usize) as u64;
            return Ok(n != 0);
        }
        // Decode at most one packet per pump so incoming controls are always serviced.
        self.pending.clear();
        self.at = 0;
        let matched = self.boundary.is_none()
            && next.as_ref().is_some_and(|n| {
                n.fmt.sample_rate == self.track.fmt.sample_rate
                    && n.fmt.channels == self.track.fmt.channels
                    && n.fmt.bit_depth == self.track.fmt.bit_depth
                    && (!strict || n.precision == self.track.precision)
            });
        if self.eof {
            // A late queue request arrived after the previous resampler had been drained.
            if let Some(n) = next.take_if(|_| matched) {
                self.boundary = Some((self.produced, n.visible()));
                if cfg.replay_gain != ReplayGainMode::Off && self.track.tags != n.tags {
                    self.dsp.set_config(cfg, n.tags)?;
                }
                self.resampler = Resampler::new(
                    n.fmt.sample_rate,
                    self.route.format.sample_rate,
                    n.fmt.channels as usize,
                    quality,
                )?;
                self.epoch = self.produced;
                self.track = n;
                self.eof = false;
                self.route.clock.eof.store(false, Ordering::Release);
                return Ok(true);
            }
            return Ok(false);
        }
        match self.track.dec.next_block()? {
            Some(block) => {
                // Decode data is owned by Symphonia and valid only until next call.
                self.scratch.clear();
                self.scratch.extend_from_slice(block);
                let stats = self.dsp.process(&mut self.scratch);
                let count = if self.boundary.is_some() {
                    &mut self.staged_clips
                } else {
                    &mut self.clips
                };
                *count = count.saturating_add(stats.clipped_samples);
                self.resampler
                    .push_interleaved(&self.scratch, &mut self.pending)?;
            }
            None if matched => {
                if let Some(n) = next.take() {
                    // A queued, compatible track is a continuation of one PCM
                    // timeline: never pad the filter, reset EQ tails or reopen output.
                    let at = self.epoch + self.resampler.expected_output_frames();
                    self.boundary = Some((at, n.visible()));
                    if cfg.replay_gain != ReplayGainMode::Off && self.track.tags != n.tags {
                        self.dsp.set_config(cfg, n.tags)?;
                    }
                    self.track = n;
                }
            }
            None => {
                self.resampler.finish(&mut self.pending)?;
                self.eof = true;
                self.route.clock.eof.store(true, Ordering::Release);
            }
        }
        if self.resampler.active() {
            // Rubato lookahead can emit the end of one track and the beginning
            // of another in a single packet. Attribute post-SRC peaks to the
            // corresponding media frame timeline.
            let split = self
                .boundary
                .as_ref()
                .map(|(at, _)| {
                    at.saturating_sub(self.produced)
                        .saturating_mul(u64::from(self.route.format.channels))
                        .min(self.pending.len() as u64) as usize
                })
                .unwrap_or(self.pending.len());
            let (current, staged) = self.pending.split_at_mut(split);
            self.clips =
                self.clips
                    .saturating_add(post_src_guard(current, true, cfg.limiter_enabled));
            self.staged_clips =
                self.staged_clips
                    .saturating_add(post_src_guard(staged, true, cfg.limiter_enabled));
        }
        Ok(true)
    }
}
// Same quiet ceiling as Android's reconnect profile. This is a relative
// digital gain safety bound, not a claim about the headphone's acoustic SPL.
const SAFE_USB_GAIN: f32 = 0.016;
fn strict_format_reason(
    precision: Precision,
    source: &SourceFormat,
    sink: ActiveSink,
    output: OutputFormat,
    valid_bits: Option<u16>,
    cfg: &DspConfig,
) -> Option<BitPerfectReason> {
    use BitPerfectReason::*;
    if sink != ActiveSink::UsbUac {
        return Some(UnverifiedRoute);
    }
    if source.sample_rate != output.sample_rate {
        return Some(ResamplerActive);
    }
    let Precision::LosslessInteger(bits @ (16 | 24)) = precision else {
        return Some(FormatConverted);
    };
    if source.channels != output.channels
        || source.bit_depth != Some(bits)
        || valid_bits != Some(bits)
    {
        return Some(FormatConverted);
    }
    if cfg.peq_enabled
        || cfg.replay_gain != ReplayGainMode::Off
        || cfg.preamp_db != 0.
        || cfg.limiter_enabled
    {
        return Some(DspEnabled);
    }
    None
}
fn strict_source_reason(
    visible: &Visible,
    route: &Route,
    cfg: &DspConfig,
) -> Option<BitPerfectReason> {
    strict_format_reason(
        visible.precision,
        &visible.fmt,
        route.kind,
        route.format,
        route.usb_valid_bits(),
        cfg,
    )
}
fn strict_gain_ok(gain: f32) -> bool {
    gain > 0. && gain <= SAFE_USB_GAIN
}
fn fallback_gain(route: &Route, gain: f32) -> f32 {
    route.safe_software_gain(gain.min(SAFE_USB_GAIN))
}
fn apply_volume(
    route: &mut Route,
    mode: VolumeMode,
    gain: f32,
    strict: bool,
    eligible: bool,
) -> f32 {
    route.volume_warning = None;
    let usb = route.kind == ActiveSink::UsbUac;
    // Strict request authorizes DAC gain control, but only on the exact PCM
    // path at a quiet nonzero setting; in every other case remain digital.
    let hardware = usb
        && if strict {
            eligible && strict_gain_ok(gain)
        } else {
            mode == VolumeMode::UsbHardware && gain > 0.
        };
    let mut emergency = false;
    let applied = if hardware {
        let result = if route.usb_volume_capability() != Some("Unavailable")
            && !route.can_write_hardware_gain()
        {
            route.invalidate_hardware_verification();
            Err(err(
                ErrCode::SinkUnavailable,
                "USB audio did not drain before hardware gain change",
            ))
        } else {
            route.hardware_volume(gain)
        };
        if let Err(e) = result {
            route.volume_warning = Some(format!("{e}; using software gain"));
            emergency = true;
            fallback_gain(route, gain)
        } else {
            1.
        }
    } else {
        route.invalidate_hardware_verification();
        if strict {
            fallback_gain(route, gain)
        } else if usb && mode == VolumeMode::SystemPassthrough {
            route.volume_warning =
                Some("USB system passthrough not available; using software gain".into());
            fallback_gain(route, gain)
        } else if mode == VolumeMode::UsbHardware {
            // True mute needs no DAC write; unsupported route stays below unity.
            if gain > 0. {
                route.volume_warning =
                    Some("Hardware volume not available; using software gain".into());
            }
            fallback_gain(route, gain)
        } else if mode == VolumeMode::SystemPassthrough {
            1.
        } else {
            route.safe_software_gain(gain)
        }
    };
    route.set_software_gain(applied, emergency);
    applied
}
impl Pipeline {
    fn set_volume(&mut self, mode: VolumeMode, gain: f32, strict: bool, cfg: &DspConfig) {
        let eligible = strict_source_reason(&self.visible, &self.route, cfg).is_none();
        self.applied_volume = apply_volume(&mut self.route, mode, gain, strict, eligible);
        self.hardware_checked = Instant::now();
    }
    fn strict_status(
        &self,
        requested: bool,
        gain: f32,
        cfg: &DspConfig,
        wanted: bool,
        ended: bool,
    ) -> BitPerfectStatus {
        let steady = !self.route.clock.fading.load(Ordering::Acquire)
            && self.dsp.is_bypass()
            && self.started
            && self.boundary.is_none()
            && wanted
            && !ended
            && !self.route.faulted()
            && self.written() > self.route.clock.modified_until.load(Ordering::Acquire);
        strict_evidence_status(
            requested,
            strict_source_reason(&self.visible, &self.route, cfg),
            gain,
            self.route.hardware_verified(),
            self.applied_volume,
            steady,
        )
    }
}

fn strict_evidence_status(
    requested: bool,
    source_reason: Option<BitPerfectReason>,
    gain: f32,
    hardware_verified: bool,
    applied: f32,
    steady: bool,
) -> BitPerfectStatus {
    use BitPerfectReason::*;
    use BitPerfectStatus::{Active, Inactive};
    if !requested {
        return Inactive(NotRequested);
    }
    if let Some(reason) = source_reason {
        return Inactive(reason);
    }
    if !strict_gain_ok(gain) {
        return Inactive(SafetyGainRequired);
    }
    if !hardware_verified {
        return Inactive(HardwareVolumeUnverified);
    }
    if applied != 1. {
        return Inactive(SoftwareVolume);
    }
    if !steady {
        return Inactive(StreamTransition);
    }
    Active
}

struct Player {
    view: View,
    mode: OutputMode,
    cfg: DspConfig,
    quality: Quality,
    volume_mode: VolumeMode,
    gain: f32,
    bit_perfect_requested: bool,
    usb: Option<UsbAttachment>,
    pipe: Option<Pipeline>,
    next: Option<Track>,
    wanted: bool,
    usb_paused: bool,
    loads: u64,
    parked: Option<(Visible, u64)>,
    last_reopen: Option<Instant>,
}
impl Default for Player {
    fn default() -> Self {
        Self {
            view: View::default(),
            mode: OutputMode::LegacyMedia3,
            cfg: DspConfig::default(),
            quality: Quality::Balanced,
            volume_mode: VolumeMode::SystemPassthrough,
            gain: 1.,
            bit_perfect_requested: false,
            usb: None,
            pipe: None,
            next: None,
            wanted: false,
            usb_paused: false,
            loads: 0,
            parked: None,
            last_reopen: None,
        }
    }
}
impl Player {
    fn rebuild(&mut self, track: Track, pos: u64, autoplay: bool) -> Result<(), E> {
        if let Some(p) = self.pipe.take() {
            p.route.fade_down();
            drop(p);
        }
        self.parked = None;
        self.wanted = autoplay;
        self.view.ended = false;
        self.view.snapshot.last_error = None;
        self.view.snapshot.state = EngineState::Loading;
        if !autoplay {
            self.parked = Some((track.visible(), pos));
            return Ok(());
        }
        let visible = track.visible();
        match Pipeline::new(
            track,
            pos,
            self.mode,
            self.usb.as_ref(),
            &self.cfg,
            self.quality,
            self.volume_mode,
            self.gain,
            self.bit_perfect_requested,
        ) {
            Ok(p) => {
                self.pipe = Some(p);
                Ok(())
            }
            Err(e)
                if self.usb.is_some()
                    && matches!(self.mode, OutputMode::UsbDirect | OutputMode::Auto) =>
            {
                // Attach/open failure is also a safety hold, not a reason to
                // discard the source or let a stale request reach the speaker.
                self.wanted = false;
                self.usb_paused = true;
                self.parked = Some((visible, pos));
                self.view.last_usb_fault = Some(e.to_string());
                self.view.snapshot.last_error = Some(e);
                self.view.snapshot.state = EngineState::Error;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
    fn reopen(&mut self, pos: Option<u64>) -> Result<(), E> {
        if let Some((v, old_pos)) = &self.parked {
            let at = pos.unwrap_or(*old_pos);
            let at = if v.duration > 0 {
                at.min(v.duration)
            } else {
                at
            };
            if self.wanted {
                let t = Track::new(v.source.clone(), at)?;
                return self.rebuild(t, at, true);
            }
            self.parked = Some((v.clone(), at));
            self.view.ended = false;
            return Ok(());
        }
        let Some(p) = self.pipe.as_mut() else {
            return Ok(());
        };
        p.transition(&mut self.view.track_sequence);
        p.route.fade_down();
        let pos = pos.unwrap_or_else(|| p.position());
        if self.next.is_none() && p.boundary.is_some() {
            self.next = Some(Track::new(p.track.source.clone(), 0)?);
        }
        let t = Track::new(p.visible.source.clone(), pos)?;
        self.rebuild(t, pos, self.wanted)
    }
    // A timeline change does not require reclaiming the DAC or reopening Oboe.
    // Fade down, keep the same hardware stream alive, discard queued PCM by
    // generation and restart the clock relative to the already rendered frames.
    fn reposition(&mut self, pos: Option<u64>) -> Result<(), E> {
        let Some(p) = self.pipe.as_mut() else {
            return self.reopen(pos);
        };
        let quiescent = p.route.fade_down();
        if !quiescent || p.route.faulted() {
            // Do not change the generation while an old callback may still
            // consume media. On USB, never turn a failed seek into speaker playback.
            if p.route.kind == ActiveSink::UsbUac {
                self.park_usb_fault("USB output did not quiesce".into())?;
                return self.reopen(pos);
            }
            return self.reopen(pos);
        }
        p.transition(&mut self.view.track_sequence);
        let mut at = pos.unwrap_or_else(|| p.position());
        if p.visible.duration > 0 {
            at = at.min(p.visible.duration);
        }
        if p.boundary.is_some() {
            if self.next.is_none() {
                self.next = Some(Track::new(p.track.source.clone(), 0)?);
            }
            p.track = Track::new(p.visible.source.clone(), at)?;
            p.dsp.set_config(&self.cfg, p.track.tags)?;
        } else {
            p.track.dec.seek_ms(at)?;
        }
        // Old queued USB packets may still be in flight after the bounded
        // drain. The render counter is submitted/consumed *media* frames;
        // written() is the completed counter. Anchor after all old media so
        // those completions cannot advance the newly positioned track.
        let scheduled_media = p.route.clock.rendered.load(Ordering::Acquire);
        p.route.writer.clear();
        p.route.clock.eof.store(false, Ordering::Release);
        p.scratch.clear();
        p.pending.clear();
        p.at = 0;
        p.produced = scheduled_media;
        p.before = scheduled_media;
        p.offset = at;
        p.epoch = scheduled_media;
        p.eof = false;
        p.started = false;
        p.refilling = true;
        p.boundary = None;
        p.staged_clips = 0;
        p.dsp.reset();
        p.resampler.reset();
        self.view.ended = false;
        Ok(())
    }
    fn park(&mut self, ended: bool) -> Result<(), E> {
        if let Some(mut p) = self.pipe.take() {
            p.route.fade_down();
            p.transition(&mut self.view.track_sequence);
            if self.next.is_none() && p.boundary.is_some() {
                self.next = Some(Track::new(p.track.source.clone(), 0)?);
            }
            self.parked = Some((p.visible.clone(), p.position()));
            p.route.writer.clear();
        }
        self.wanted = false;
        self.view.ended = ended;
        Ok(())
    }
    fn queue(&mut self, source: Option<Source>) -> Result<(), E> {
        if self.pipe.is_none() && self.parked.is_none() {
            // Android can already have an in-flight prefetch when a Load fails.
            // Do not replace the real load/open error with "No active track".
            if self.view.snapshot.last_error.is_some() || self.usb_paused {
                return Ok(());
            }
            return Err(err(ErrCode::InvalidState, "No active track"));
        }
        if let Some(p) = &mut self.pipe {
            p.transition(&mut self.view.track_sequence);
        }
        // If next PCM is already staged but not heard, discard it before accepting
        // a replacement. No ghost transition after removing a queued item.
        if self.pipe.as_ref().is_some_and(|p| p.boundary.is_some()) {
            self.reposition(None)?;
        }
        self.next = match source.map(|s| Track::new(s, 0)).transpose() {
            Ok(track) => track,
            Err(e) => {
                let warning = Some(format!("Next track could not be opened: {e}"));
                if let Some(p) = &mut self.pipe {
                    p.route.warning = warning
                } else {
                    self.view.warning = warning
                }
                None
            }
        };
        Ok(())
    }
    fn clear_track_view(&mut self) {
        let mut next = View::default();
        if self.usb_paused {
            next.last_usb_fault = self.view.last_usb_fault.take();
            next.usb_diagnostics = self.view.usb_diagnostics.take();
        }
        self.view = next;
    }
    fn action(&mut self, cmd: Action) -> Result<(), E> {
        if self
            .pipe
            .as_ref()
            .is_some_and(|p| p.route.kind == ActiveSink::UsbUac && p.route.faulted())
        {
            self.park_usb_fault("USB transport stopped".into())?;
        }
        match cmd {
            Action::Load(src, ms, go) => {
                self.loads = self.loads.saturating_add(1);
                self.next = None;
                self.view.track_sequence = 0;
                self.last_reopen = None;
                let t = Track::new(src, ms)?;
                self.clear_track_view();
                self.rebuild(t, ms, go && !self.usb_paused)
            }
            Action::ResumeAfterFocus => {
                if self.usb_paused {
                    Ok(())
                } else {
                    self.action(Action::Control(EngineCommand::Play))
                }
            }
            Action::Queue(src) => self.queue(Some(src)),
            Action::ClearNext => {
                if self.pipe.is_some() || self.parked.is_some() {
                    self.queue(None)?
                }
                Ok(())
            }
            Action::Attach(fd, id) => {
                if self.usb.as_ref().is_none_or(|u| u.id != id) {
                    self.bit_perfect_requested = false;
                }
                self.usb = Some(UsbAttachment { fd, id });
                if matches!(self.mode, OutputMode::UsbDirect | OutputMode::Auto) {
                    self.reopen(None)?
                }
                Ok(())
            }
            Action::Detach(id, ack) => {
                let mut r = Ok(());
                if self.usb.as_ref().is_some_and(|u| u.id == id) {
                    self.usb = None;
                    self.bit_perfect_requested = false;
                    if self
                        .pipe
                        .as_ref()
                        .is_some_and(|p| p.route.kind == ActiveSink::UsbUac)
                    {
                        r = self.park_usb_fault("USB device detached".into());
                    }
                }
                let _ = ack.send(());
                r
            }
            Action::Quality(q) => {
                if self.quality != q {
                    self.quality = q;
                    self.reopen(None)?
                }
                Ok(())
            }
            Action::Control(c) => match c {
                EngineCommand::Play => {
                    self.usb_paused = false;
                    self.wanted = true;
                    if self.parked.is_some() {
                        self.reopen(self.view.ended.then_some(0))?;
                    }
                    Ok(())
                }
                EngineCommand::Pause => self.park(self.view.ended),
                EngineCommand::Stop => {
                    if let Some(p) = self.pipe.take() {
                        p.route.fade_down();
                    }
                    self.next = None;
                    self.parked = None;
                    self.wanted = false;
                    // Stop is also the Android bridge's internal pre-load command.
                    // It is not consent to clear a USB disconnect hold.
                    self.clear_track_view();
                    Ok(())
                }
                EngineCommand::Seek { position_ms } => self.reposition(Some(position_ms)),
                EngineCommand::SetOutputMode { mode } => {
                    if mode != self.mode {
                        // A route change alone is not consent to resume sound.
                        self.mode = mode;
                        self.bit_perfect_requested = false;
                        if mode == OutputMode::LegacyMedia3 {
                            return self.action(Action::Control(EngineCommand::Stop));
                        }
                        self.reopen(None)?;
                    }
                    Ok(())
                }
                EngineCommand::SetBitPerfect { enabled } => {
                    if enabled == self.bit_perfect_requested {
                        return Ok(());
                    }
                    self.bit_perfect_requested = enabled;
                    // On entry, eliminate decode-ahead PCM from the prior DSP
                    // bank. Route fade and generation fence protect queued USB.
                    if enabled && self.pipe.is_some() {
                        self.reposition(None)?;
                    }
                    if let Some(p) = &mut self.pipe {
                        p.set_volume(self.volume_mode, self.gain, enabled, &self.cfg);
                    }
                    Ok(())
                }
                EngineCommand::SetDspConfig { config } => {
                    config.validate()?;
                    if self.cfg == config {
                        return Ok(());
                    }
                    if self.pipe.is_some() {
                        self.reposition(None)?;
                    }
                    if let Some(p) = &mut self.pipe {
                        p.dsp.set_config(&config, p.track.tags)?;
                        if self.bit_perfect_requested {
                            // Ring was discarded above; no DSP crossfade may
                            // live in newly generated exact PCM.
                            p.dsp.reset();
                            p.set_volume(self.volume_mode, self.gain, true, &config);
                        }
                    }
                    self.cfg = config;
                    Ok(())
                }
                EngineCommand::SetVolume { mode, value_linear } => {
                    if !(0.0..=1.0).contains(&value_linear) {
                        return Err(err(ErrCode::InvalidArgument, "Volume must be 0…1"));
                    }
                    if self.gain == value_linear && self.volume_mode == mode {
                        return Ok(());
                    }
                    if let Some(p) = &mut self.pipe {
                        p.set_volume(mode, value_linear, self.bit_perfect_requested, &self.cfg);
                    }
                    self.volume_mode = mode;
                    self.gain = value_linear;
                    Ok(())
                }
                _ => Err(err(
                    ErrCode::InvalidArgument,
                    "File/device commands must carry an owned descriptor",
                )),
            },
            Action::Shutdown => Ok(()),
        }
    }
    fn park_usb_fault(&mut self, reason: String) -> Result<(), E> {
        self.view.usb_diagnostics = self.pipe.as_ref().and_then(|p| p.route.usb_diagnostics());
        self.view.last_usb_fault = Some(
            self.pipe
                .as_ref()
                .and_then(|p| p.route.usb_fault())
                .unwrap_or(reason),
        );
        self.usb_paused = true;
        self.park(false)
    }
    fn tick(&mut self) -> Result<bool, E> {
        let Some(p) = &mut self.pipe else {
            return Ok(false);
        };
        p.transition(&mut self.view.track_sequence);
        if p.route.faulted() {
            if p.route.kind == ActiveSink::UsbUac {
                self.park_usb_fault("USB transport stopped".into())?;
                return Ok(true);
            }
            if self
                .last_reopen
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
            {
                return Err(err(
                    ErrCode::DeviceDisconnected,
                    "Audio route disconnected repeatedly",
                ));
            }
            self.last_reopen = Some(Instant::now());
            self.reopen(None)?;
            return Ok(true);
        }
        if self.view.ended {
            return Ok(false);
        }
        if p.route.hardware_verified()
            && p.applied_volume == 1.
            && p.hardware_checked.elapsed() >= Duration::from_secs(2)
        {
            p.hardware_checked = Instant::now();
            if let Err(e) = p.route.verify_hardware_volume() {
                p.applied_volume = fallback_gain(&p.route, self.gain);
                p.route.volume_warning = Some(format!("{e}; using software gain"));
                p.route.set_software_gain(p.applied_volume, true);
            }
        }
        if p.route.unsafe_hardware_gain() {
            let reason = p
                .route
                .hardware_note()
                .unwrap_or_else(|| "DAC gain unknown; reconnect or retry".into());
            self.park_usb_fault(reason)?;
            return Ok(true);
        }
        let work = p.pump(
            &mut self.next,
            &self.cfg,
            self.quality,
            self.bit_perfect_requested,
        )?;
        let played = p.written();
        let enough = p.produced.saturating_sub(played)
            >= u64::from(p.route.format.sample_rate) / 25
            || (p.eof && p.produced > 0);
        if self.wanted && (p.started || enough) {
            p.started = true;
            p.route.clock.wanted.store(true, Ordering::Release);
        }
        if p.eof
            && self.wanted
            && played >= p.produced
            && p.at == p.pending.len()
            && p.boundary.is_none()
        {
            if let Some(t) = self.next.take() {
                self.rebuild(t, 0, true)?;
                self.view.track_sequence += 1;
                return Ok(true);
            }
            self.park(true)?;
            return Ok(true);
        }
        Ok(work)
    }
    fn current(&mut self) -> View {
        let v = &mut self.view;
        v.load_sequence = self.loads;
        v.usb_paused = self.usb_paused;
        v.bit_perfect_requested = self.bit_perfect_requested;
        v.usb_volume_capability = self
            .pipe
            .as_ref()
            .and_then(|p| p.route.usb_volume_capability().map(str::to_owned));
        v.usb_hardware_verified = self
            .pipe
            .as_ref()
            .is_some_and(|p| p.route.hardware_verified());
        v.usb_hardware_note = self.pipe.as_ref().and_then(|p| {
            p.route
                .hardware_note()
                .or_else(|| p.route.volume_warning.clone())
        });
        v.android_device_id = self.pipe.as_ref().and_then(|p| p.route.android_device_id());
        v.applied_volume_linear = self.pipe.as_ref().map(|p| p.applied_volume);
        v.volume_fallback = self
            .pipe
            .as_ref()
            .is_some_and(|p| p.route.volume_warning.is_some());
        if !self.usb_paused {
            v.usb_diagnostics = self.pipe.as_ref().and_then(|p| p.route.usb_diagnostics());
        }
        let s = &mut v.snapshot;
        if let Some(p) = &self.pipe {
            s.last_error = None;
            s.position_ms = p.position();
            s.duration_ms = p.visible.duration;
            let mut stages = p.dsp.stages();
            stages.resampler = p.visible.fmt.sample_rate != p.route.format.sample_rate;
            stages.software_volume |= p.applied_volume != 1.;
            s.dsp_active_stages = stages;
            s.applied_preamp_db = p.dsp.applied_preamp_db();
            s.active_sink = Some(p.route.kind);
            s.device_supported_rates.clone_from(&p.route.rates);
            s.output_format = Some(p.route.format);
            s.source_format = Some(p.visible.fmt.clone());
            s.clipped_samples_count = p.clips;
            s.underrun_count = p
                .route
                .clock
                .shortages
                .load(Ordering::Relaxed)
                .saturating_sub(p.base_short)
                + p.route.xruns().saturating_sub(p.base_xruns);
            s.usb_hw_volume_db = p.route.volume_db();
            v.warning = p
                .route
                .warning
                .clone()
                .or_else(|| p.route.volume_warning.clone());
            s.bit_perfect_status = p.strict_status(
                self.bit_perfect_requested,
                self.gain,
                &self.cfg,
                self.wanted,
                v.ended,
            );
            if !v.ended {
                s.state = if !self.wanted {
                    EngineState::Paused
                } else if !p.started {
                    EngineState::Buffering
                } else {
                    EngineState::Playing
                };
            }
        }
        if let Some((visible, pos)) = &self.parked {
            s.position_ms = *pos;
            s.duration_ms = visible.duration;
            s.source_format = Some(visible.fmt.clone());
            s.output_format = None;
            s.active_sink = None;
            s.usb_hw_volume_db = None;
            s.device_supported_rates.clear();
            s.bit_perfect_status = BitPerfectStatus::Inactive(BitPerfectReason::UnverifiedRoute);
            s.state = if s.last_error.is_some() {
                EngineState::Error
            } else if v.ended {
                EngineState::Idle
            } else {
                EngineState::Paused
            };
        }
        v.bit_perfect_blocker = if self.bit_perfect_requested {
            match s.bit_perfect_status {
                BitPerfectStatus::Inactive(reason) => Some(reason),
                _ => None,
            }
        } else {
            None
        };
        v.clone()
    }
    fn fail(&mut self, e: E) {
        if let Some(p) = self.pipe.take() {
            p.route.fade_down();
        }
        self.wanted = false;
        self.next = None;
        self.parked = None;
        self.view.ended = false;
        self.view.snapshot = EngineSnapshot {
            state: EngineState::Error,
            last_error: Some(e),
            ..EngineSnapshot::default()
        };
    }
}
pub(crate) fn worker(rx: Receiver<Action>, shared: Arc<RwLock<View>>) {
    let mut p = Player::default();
    let mut publish = Instant::now();
    loop {
        let cmd = match rx.try_recv() {
            Ok(c) => Some(c),
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => None,
        };
        let mut dirty = cmd.is_some();
        if let Some(c) = cmd {
            if matches!(c, Action::Shutdown) {
                break;
            }
            if let Err(e) = p.action(c) {
                p.fail(e)
            }
        }
        let work = match p.tick() {
            Ok(w) => w,
            Err(e) => {
                p.fail(e);
                dirty = true;
                false
            }
        };
        if dirty || (work && p.pipe.is_none()) || publish.elapsed() >= Duration::from_millis(25) {
            *shared.write().unwrap_or_else(|e| e.into_inner()) = p.current();
            publish = Instant::now();
        }
        if !dirty && !work {
            match rx.recv_timeout(if p.pipe.is_none() {
                Duration::from_secs(60)
            } else {
                Duration::from_millis(8)
            }) {
                Ok(Action::Shutdown) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(c) => {
                    if let Err(e) = p.action(c) {
                        p.fail(e)
                    }
                    *shared.write().unwrap_or_else(|e| e.into_inner()) = p.current();
                }
                Err(RecvTimeoutError::Timeout) => (),
            }
        }
    }
    if let Some(p) = p.pipe.take() {
        p.route.fade_down();
    }
}

#[cfg(test)]
mod usb_safety_tests {
    use super::*;
    use crate::runtime_tests::Wav;
    #[test]
    fn detach_holds_track_and_never_plays_on_a_fallback_route_by_itself() {
        let wav = Wav::new(24000);
        for mode in [OutputMode::UsbDirect, OutputMode::Auto] {
            let mut p = Player {
                mode: OutputMode::Oboe,
                ..Player::default()
            };
            p.action(Action::Load(Source::Path(wav.0.clone()), 80, true))
                .unwrap();
            // The host sink is silent. Give its route the identity that Android
            // supplied for our active DAC, then use the real detach command.
            p.mode = mode;
            p.pipe.as_mut().unwrap().route.kind = ActiveSink::UsbUac;
            p.usb = Some(UsbAttachment {
                id: 8,
                fd: File::open("/dev/null").unwrap().into(),
            });
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            p.action(Action::Detach(8, tx)).unwrap();
            rx.try_recv().unwrap();
            let v = p.current();
            assert!(v.usb_paused);
            assert_eq!(v.snapshot.state, EngineState::Paused);
            assert!(v.snapshot.active_sink.is_none());
            assert!(v.last_usb_fault.unwrap().contains("detached"));
            assert!(p.parked.is_some() && !p.wanted);
            p.action(Action::Control(EngineCommand::Stop)).unwrap();
            p.action(Action::Load(Source::Path(wav.0.clone()), 80, true))
                .unwrap();
            let v = p.current();
            assert_eq!(v.snapshot.state, EngineState::Paused);
            assert!(v.last_usb_fault.unwrap().contains("detached"));
            // An explicit switch still needs explicit Play.
            p.action(Action::Control(EngineCommand::SetOutputMode {
                mode: OutputMode::Oboe,
            }))
            .unwrap();
            assert!(!p.wanted);
            p.action(Action::ResumeAfterFocus).unwrap();
            assert!(p.current().usb_paused);
            assert!(p.pipe.is_none() && !p.wanted);
            // Explicit Play can arrive before Android resolves a new track fd.
            p.action(Action::Control(EngineCommand::Stop)).unwrap();
            p.action(Action::Control(EngineCommand::Play)).unwrap();
            assert!(!p.current().usb_paused);
            p.action(Action::Load(Source::Path(wav.0.clone()), 80, true))
                .unwrap();
            assert!(p.pipe.is_some() && p.wanted);
        }
    }
}

#[cfg(test)]
mod strict_tests {
    use super::*;
    use BitPerfectReason::*;
    use BitPerfectStatus::{Active, Inactive};
    #[test]
    fn strict_requires_exact_lossless_valid_bits_and_no_dsp() {
        let mut f = SourceFormat {
            codec: "FLAC".into(),
            sample_rate: 44100,
            bit_depth: Some(24),
            channels: 2,
            bitrate_kbps: None,
        };
        let mut out = OutputFormat {
            sample_rate: 44100,
            channels: 2,
            sample_format: SampleFormat::I32,
        };
        let mut cfg = DspConfig::default();
        // 24 valid bits in a zero-padded 32-bit slot, never general PCM32.
        assert_eq!(
            strict_format_reason(
                Precision::LosslessInteger(24),
                &f,
                ActiveSink::UsbUac,
                out,
                Some(24),
                &cfg
            ),
            None
        );
        assert_eq!(
            strict_format_reason(
                Precision::LosslessInteger(24),
                &f,
                ActiveSink::UsbUac,
                out,
                Some(32),
                &cfg
            ),
            Some(FormatConverted)
        );
        f.bit_depth = Some(32);
        assert_eq!(
            strict_format_reason(
                Precision::LosslessInteger(32),
                &f,
                ActiveSink::UsbUac,
                out,
                Some(32),
                &cfg
            ),
            Some(FormatConverted)
        );
        f.bit_depth = Some(16);
        out.sample_format = SampleFormat::I16;
        assert_eq!(
            strict_format_reason(
                Precision::LosslessInteger(16),
                &f,
                ActiveSink::UsbUac,
                out,
                Some(16),
                &cfg
            ),
            None
        );
        assert_eq!(
            strict_format_reason(
                Precision::LossyOrUnknown,
                &f,
                ActiveSink::UsbUac,
                out,
                Some(16),
                &cfg
            ),
            Some(FormatConverted)
        );
        cfg.peq_enabled = true;
        assert_eq!(
            strict_format_reason(
                Precision::LosslessInteger(16),
                &f,
                ActiveSink::UsbUac,
                out,
                Some(16),
                &cfg
            ),
            Some(DspEnabled)
        );
        cfg.peq_enabled = false;
        out.sample_rate = 48000;
        assert_eq!(
            strict_format_reason(
                Precision::LosslessInteger(16),
                &f,
                ActiveSink::UsbUac,
                out,
                Some(16),
                &cfg
            ),
            Some(ResamplerActive)
        );
    }
    #[test]
    fn strict_unity_requires_explicit_request_low_verified_gain_and_completed_steady_frames() {
        let s = |requested, gain, verified, applied, steady| {
            strict_evidence_status(requested, None, gain, verified, applied, steady)
        };
        assert_eq!(s(false, 0.016, true, 1., true), Inactive(NotRequested));
        assert_eq!(
            s(true, 0.016, false, 0.016, true),
            Inactive(HardwareVolumeUnverified)
        );
        assert_eq!(s(true, 1., true, 1., true), Inactive(SafetyGainRequired));
        assert_eq!(s(true, 0., true, 0., true), Inactive(SafetyGainRequired));
        assert_eq!(s(true, 0.016, true, 1., false), Inactive(StreamTransition));
        assert_eq!(s(true, 0.016, true, 0.01, true), Inactive(SoftwareVolume));
        assert_eq!(s(true, 0.016, true, 1., true), Active);
    }
}
