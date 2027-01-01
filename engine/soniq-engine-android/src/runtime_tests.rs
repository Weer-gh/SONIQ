use crate::*;
use engine_api::EngineState;
use std::{
    io::Write,
    os::fd::AsRawFd,
    path::PathBuf,
    time::{Duration, Instant},
};
struct Native(u64);
impl Native {
    fn new() -> Self {
        let h = Self(create());
        h.cmd(r#"{"type":"SetOutputMode","mode":"Oboe"}"#);
        h
    }
    fn cmd(&self, s: &str) {
        command(self.0, s).unwrap();
    }
    fn wait(&self, expected: impl Fn(&View) -> bool) -> View {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let s = session(self.0).unwrap();
            let v = s.shared.read().unwrap().clone();
            assert!(
                Instant::now() < end,
                "state: {}",
                serde_json::to_string(&v).unwrap()
            );
            if expected(&v) {
                return v;
            }
            std::thread::sleep(Duration::from_millis(6));
        }
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        destroy(self.0)
    }
}
pub(super) struct Wav(pub(super) PathBuf);
impl Wav {
    // Generated synthetic sawtooth for frame-count/routing checks only.
    pub(super) fn new(n: u32) -> Self {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "soniq-fixture-{}-{}.wav",
            std::process::id(),
            NUMBER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut f = File::create(&path).unwrap();
        let mut bytes = Vec::new();
        bytes.extend(b"RIFF");
        bytes.extend((36 + n * 2).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(16000u32.to_le_bytes());
        bytes.extend(32000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((n * 2).to_le_bytes());
        for i in 0..n {
            bytes.extend((i as i16 % 207).to_le_bytes());
        }
        f.write_all(&bytes).unwrap();
        Self(path)
    }
}
impl Drop for Wav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
#[test]
fn load_fd_survives_caller_close_seek_pause_eof_and_replay() {
    let n = Native::new();
    let wav = Wav::new(16000);
    let fd = File::open(&wav.0).unwrap();
    let raw = fd.as_raw_fd();
    n.cmd(&format!(r#"{{"type":"LoadTrack","source":{{"type":"Fd","fd":{raw}}},"start_position_ms":0,"autoplay":false}}"#));
    drop(fd);
    n.wait(|v| v.snapshot.state == EngineState::Paused && v.load_sequence == 1);
    n.cmd(r#"{"type":"Play"}"#);
    n.wait(|v| v.snapshot.position_ms >= 60);
    n.cmd(r#"{"type":"Pause"}"#);
    let p = n.wait(|v| v.snapshot.state == EngineState::Paused);
    assert!(p.snapshot.active_sink.is_none());
    assert!(p.snapshot.position_ms < 500);
    n.cmd(r#"{"type":"Seek","position_ms":850}"#);
    n.wait(|v| v.snapshot.position_ms == 850);
    n.cmd(r#"{"type":"Play"}"#);
    let end = n.wait(|v| v.ended);
    assert_eq!(end.snapshot.position_ms, 1000);
    assert_eq!(end.load_sequence, 1);
    n.cmd(r#"{"type":"Play"}"#);
    n.wait(|v| {
        !v.ended && v.snapshot.state == EngineState::Playing && v.snapshot.position_ms < 800
    });
    n.cmd(r#"{"type":"Stop"}"#);
    n.wait(|v| {
        v.snapshot.state == EngineState::Idle
            && v.snapshot.source_format.is_none()
            && v.load_sequence == 1
    });
}
#[test]
fn compatible_gapless_transition_increments_sequence_only_on_render() {
    let n = Native::new();
    let a = Wav::new(5600);
    let b = Wav::new(8000);
    submit(n.0, Action::Load(Source::Path(a.0.clone()), 0, false)).unwrap();
    submit(n.0, Action::Queue(Source::Path(b.0.clone()))).unwrap();
    let v = n.wait(|v| v.snapshot.state == EngineState::Paused);
    assert_eq!(v.track_sequence, 0);
    n.cmd(r#"{"type":"Play"}"#);
    let before = n.wait(|v| v.snapshot.position_ms >= 50);
    assert_eq!(before.track_sequence, 0);
    let next = n.wait(|v| v.track_sequence == 1);
    assert!(next.snapshot.position_ms < 300);
    assert_eq!(next.snapshot.duration_ms, 500);
    let end = n.wait(|v| v.ended);
    assert_eq!(end.snapshot.position_ms, 500);
    assert_eq!(end.track_sequence, 1);
}
#[test]
fn reject_invalid_handles_descriptors_config() {
    let s = create();
    assert!(fdsource(-1, 0, None).is_err());
    assert!(command(
        s,
        r#"{"type":"SetVolume","mode":"Software","value_linear":9}"#
    )
    .is_err());
    assert!(command(
        s,
        r#"{"type":"SetDspConfig","config":{"peq_enabled":true,"bands":[]}}"#
    )
    .is_err());
    destroy(s);
    assert!(snapshot(s).is_err());
    destroy(s);
}
#[test]
fn render_fade_bypass_and_silence() {
    let (mut w, r) = ring_buffer::pcm_ring(512).unwrap();
    let clock = Arc::new(render::Clock::default());
    clock.rate.store(8000, Ordering::Relaxed);
    let mut cb = render::Render::new(r, clock.clone(), 1);
    w.write(&[0.5; 320]);
    let mut a = [9.; 128];
    cb.fill(&mut a);
    assert_eq!(a, [0.; 128]);
    assert_eq!(w.available_samples(), 320);
    clock.wanted.store(true, Ordering::Release);
    cb.fill(&mut a);
    assert!(a[0] > 0. && a[0] < 0.1);
    assert_eq!(a[127].to_bits(), 0.5f32.to_bits());
    cb.fill(&mut a);
    assert_eq!(a, [0.5; 128]);
    clock.wanted.store(false, Ordering::Release);
    cb.fill(&mut a);
    assert_eq!(a[127], 0.);
    assert_eq!(clock.rendered.load(Ordering::Acquire), 320);
}

#[test]
fn active_seek_discards_old_queue_and_software_gain_updates_without_losing_position() {
    let n = Native::new();
    let a = Wav::new(48000);
    let b = Wav::new(3200);
    submit(n.0, Action::Load(Source::Path(a.0.clone()), 0, true)).unwrap();
    submit(n.0, Action::Queue(Source::Path(b.0.clone()))).unwrap();
    n.wait(|v| v.snapshot.position_ms >= 50);
    n.cmd(r#"{"type":"Seek","position_ms":2300}"#);
    n.wait(|v| {
        v.snapshot.position_ms >= 2300
            && v.snapshot.position_ms < 2650
            && v.snapshot.state == EngineState::Playing
    });
    n.cmd(r#"{"type":"SetVolume","mode":"Software","value_linear":0.4}"#);
    let muted = n.wait(|v| v.snapshot.dsp_active_stages.software_volume);
    assert!(muted.snapshot.position_ms >= 2300);
    n.cmd(r#"{"type":"ClearNext"}"#);
    let end = n.wait(|v| v.ended);
    assert_eq!(end.track_sequence, 0);
    assert_eq!(end.snapshot.position_ms, 3000);
}

#[test]
fn forced_usb_missing_returns_explicit_error_and_new_load_can_recover() {
    let n = Native::new();
    let a = Wav::new(8000);
    n.cmd(r#"{"type":"SetOutputMode","mode":"UsbDirect"}"#);
    submit(n.0, Action::Load(Source::Path(a.0.clone()), 0, true)).unwrap();
    let failed = n.wait(|v| v.snapshot.state == EngineState::Error);
    assert_eq!(
        failed.snapshot.last_error.unwrap().code,
        ErrCode::UsbPermissionMissing
    );
    assert_eq!(failed.load_sequence, 1);
    assert!(failed.snapshot.active_sink.is_none());
    n.cmd(r#"{"type":"SetOutputMode","mode":"Oboe"}"#);
    submit(n.0, Action::Load(Source::Path(a.0.clone()), 0, true)).unwrap();
    n.wait(|v| {
        v.snapshot.state == EngineState::Playing
            && v.load_sequence == 2
            && v.snapshot.last_error.is_none()
    });
}

#[test]
fn sink_volume_works_on_already_buffered_audio_without_seek_or_spike() {
    let (mut w, r) = ring_buffer::pcm_ring(1024).unwrap();
    let clock = Arc::new(render::Clock::default());
    clock.rate.store(8000, Ordering::Relaxed);
    let mut cb = render::Render::new(r, clock.clone(), 2);
    w.write(&[1.; 1024]);
    clock
        .volume_bits
        .store(0.016f32.to_bits(), Ordering::Release);
    clock.wanted.store(true, Ordering::Release);
    let mut attack = [0.; 256];
    assert_eq!(cb.fill(&mut attack), 128);
    assert!(attack.iter().all(|&x| x >= 0. && x <= 0.016));
    assert_eq!(attack[255], 0.016);
    clock.volume_bits.store(0f32.to_bits(), Ordering::Release);
    let mut down = [1.; 128];
    cb.fill(&mut down);
    assert!(down.windows(2).all(|a| a[1] <= a[0]));
    assert_eq!(&down[80..], &[0.; 48]);
    clock
        .volume_bits
        .store(0.02f32.to_bits(), Ordering::Release);
    cb.fill(&mut down);
    assert!(down.windows(2).all(|a| a[1] >= a[0]));
    assert_eq!(&down[80..], &[0.02; 48]);
    assert_eq!(clock.rendered.load(Ordering::Acquire), 256);
    assert_eq!(w.generation(), 0);
}

#[test]
fn new_timeline_waits_for_current_pause_acknowledgement() {
    let (mut w, r) = ring_buffer::pcm_ring(1024).unwrap();
    let clock = Arc::new(render::Clock::default());
    clock.rate.store(8000, Ordering::Relaxed);
    let mut cb = render::Render::new(r, clock.clone(), 1);
    w.write(&[0.5; 512]);
    clock.wanted.store(true, Ordering::Release);
    cb.fill(&mut [0.; 128]);
    clock.wanted.store(false, Ordering::Release);
    clock.pause_epoch.fetch_add(1, Ordering::AcqRel);
    // The old acknowledgement cannot authorize a seek; nor can a partial fade.
    assert_eq!(clock.paused_epoch.load(Ordering::Acquire), 0);
    cb.fill(&mut [0.; 32]);
    assert_eq!(clock.paused_epoch.load(Ordering::Acquire), 0);
    cb.fill(&mut [0.; 128]);
    assert_eq!(clock.paused_epoch.load(Ordering::Acquire), 1);
    let anchor = clock.rendered.load(Ordering::Acquire);
    w.clear();
    w.write(&[0.25; 256]);
    cb.fill(&mut [0.; 128]);
    assert_eq!(clock.rendered.load(Ordering::Acquire), anchor);
    clock.wanted.store(true, Ordering::Release);
    cb.fill(&mut [0.; 128]);
    assert_eq!(clock.rendered.load(Ordering::Acquire), anchor + 128);
}

#[test]
fn auto_with_failed_attached_dac_does_not_open_local_sink() {
    let n = Native::new();
    let wav = Wav::new(24000);
    n.cmd(r#"{"type":"SetOutputMode","mode":"Auto"}"#);
    // A fake fd stands for a granted descriptor whose USB open fails. The
    // host route deliberately cannot open USB; its policy is shared with Android.
    submit(
        n.0,
        Action::Attach(File::open("/dev/null").unwrap().into(), 9),
    )
    .unwrap();
    submit(n.0, Action::Load(Source::Path(wav.0.clone()), 0, true)).unwrap();
    let failed = n.wait(|v| v.snapshot.state == EngineState::Error);
    assert!(failed.snapshot.active_sink.is_none());
    assert!(failed.snapshot.last_error.is_some());
    assert!(failed.snapshot.source_format.is_some());
    assert!(failed.usb_paused && failed.last_usb_fault.is_some());
    submit(n.0, Action::Queue(Source::Path(wav.0.clone()))).unwrap();
    n.wait(|v| {
        v.snapshot.last_error.as_ref().map(ToString::to_string)
            == failed.snapshot.last_error.as_ref().map(ToString::to_string)
    });
    n.cmd(r#"{"type":"DetachUsbDevice","device_id":9}"#);
    submit(n.0, Action::Load(Source::Path(wav.0.clone()), 0, true)).unwrap();
    n.wait(|v| v.load_sequence == 2 && v.snapshot.state == EngineState::Paused && v.usb_paused);
    n.cmd(r#"{"type":"Play"}"#);
    n.wait(|v| {
        v.load_sequence == 2
            && v.snapshot.state == EngineState::Playing
            && v.snapshot.active_sink == Some(engine_api::ActiveSink::OboeAAudio)
    });
}

#[test]
fn completed_media_boundary_distinguishes_faded_and_exact_pcm_and_emergency_gain() {
    let (mut w, r) = ring_buffer::pcm_ring(1024).unwrap();
    let clock = Arc::new(render::Clock::default());
    clock.rate.store(8000, Ordering::Relaxed);
    let mut cb = render::Render::new(r, clock.clone(), 1);
    w.write(&[0.5; 1024]);
    clock.wanted.store(true, Ordering::Release);
    let mut output = [0.; 128];
    cb.fill(&mut output);
    let fade_end = clock.modified_until.load(Ordering::Acquire);
    assert_eq!(fade_end, 128); // acknowledged fade in this callback is still in flight on USB
    cb.fill(&mut output);
    assert_eq!(output, [0.5; 128]);
    assert_eq!(clock.modified_until.load(Ordering::Acquire), fade_end);
    assert_eq!(clock.rendered.load(Ordering::Acquire), 256);
    clock
        .volume_bits
        .store(0.005f32.to_bits(), Ordering::Release);
    clock.force_attenuate.store(true, Ordering::Release);
    cb.fill(&mut output);
    assert!(output.iter().all(|&x| x <= 0.0025));
}
#[test]
fn explicit_strict_request_on_system_route_never_releases_unity() {
    let n = Native::new();
    let wav = Wav::new(24000);
    submit(n.0, Action::Load(Source::Path(wav.0.clone()), 0, true)).unwrap();
    n.wait(|v| v.snapshot.state == EngineState::Playing);
    n.cmd(r#"{"type":"SetBitPerfect","enabled":true}"#);
    let blocked = n.wait(|v| v.bit_perfect_requested && v.applied_volume_linear.is_some());
    assert_eq!(
        blocked.bit_perfect_blocker,
        Some(engine_api::BitPerfectReason::UnverifiedRoute)
    );
    assert!(!blocked.usb_hardware_verified);
    assert!(blocked.applied_volume_linear.unwrap() <= 0.016);
    n.cmd(r#"{"type":"SetBitPerfect","enabled":false}"#);
    n.wait(|v| {
        !v.bit_perfect_requested
            && v.bit_perfect_blocker.is_none()
            && v.applied_volume_linear == Some(1.)
    });
}
