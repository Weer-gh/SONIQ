use dsp::{preset, DspConfig, FilterKind, PeqBand, Processor, ReplayGainMode, ReplayGainTags};
fn processor(c: &DspConfig, t: ReplayGainTags) -> Processor {
    Processor::new(48000, 2, c, t).unwrap()
}
fn band(kind: FilterKind, freq_hz: f32, gain_db: f32, q: f32) -> PeqBand {
    PeqBand {
        enabled: true,
        kind,
        freq_hz,
        gain_db,
        q,
    }
}
fn single(b: PeqBand, auto: bool) -> DspConfig {
    let mut c = DspConfig {
        peq_enabled: true,
        auto_preamp: auto,
        ..DspConfig::default()
    };
    c.bands[0] = b;
    c
}
#[test]
fn bypass_preserves_all_sample_bits() {
    let mut p = processor(&DspConfig::default(), Default::default());
    let values = [0., -0., f32::from_bits(1), -1., 1., 0.707_123_5, -0.23];
    let mut x = values;
    let s = p.process(&mut x);
    assert!(p.is_bypass());
    assert_eq!(s.clipped_samples, 2);
    assert_eq!(values.map(f32::to_bits), x.map(f32::to_bits));
}
fn measure(c: DspConfig, hz: f64) -> f64 {
    let mut x = Vec::new();
    let mut input_power = 0.;
    let frames = 32000;
    for i in 0..frames {
        let v = (2. * std::f64::consts::PI * hz * i as f64 / 48000.).sin() * 0.02;
        x.extend([v as f32, 0.]);
        if i >= 8000 {
            input_power += v * v;
        }
    }
    let mut p = processor(&c, Default::default());
    p.process(&mut x);
    assert!(
        x.iter().skip(1).step_by(2).all(|x| *x == 0.),
        "IIR channel bleed"
    );
    let output_power = x[16000..]
        .iter()
        .step_by(2)
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>();
    10. * (output_power / input_power).log10()
}
#[test]
fn measured_biquad_frequency_response_within_point_one_db() {
    for (kind, expected) in [
        (FilterKind::Peak, 6.),
        (FilterKind::LowShelf, 3.),
        (FilterKind::HighShelf, 3.),
        (FilterKind::LowPass, -3.0103),
        (FilterKind::HighPass, -3.0103),
    ] {
        let v = measure(
            single(
                band(kind, 1000., 6., std::f32::consts::FRAC_1_SQRT_2),
                false,
            ),
            1000.,
        );
        assert!(
            (v - expected).abs() < 0.1,
            "{kind:?}: {v}, expected {expected}"
        );
    }
}
#[test]
fn auto_preamp_uses_combined_response() {
    let mut c = single(band(FilterKind::Peak, 630., 6., 3.), true);
    let p = processor(&c, Default::default());
    assert!((p.applied_preamp_db() + 6.).abs() < 0.01);
    c.bands[1] = band(FilterKind::Peak, 630., 4., 3.);
    let p = processor(&c, Default::default());
    assert!((p.applied_preamp_db() + 10.).abs() < 0.01);
    c.bands[1].freq_hz = 6300.;
    let p = processor(&c, Default::default());
    assert!((-6.15..=-6.).contains(&p.applied_preamp_db()));
    assert!(measure(c, 630.).abs() < 0.1);
}
#[test]
fn replaygain_peak_guard_and_missing_album_fallback() {
    let mut c = DspConfig {
        replay_gain: ReplayGainMode::Track,
        preamp_db: 1.,
        fallback_preamp_db: -5.,
        ..DspConfig::default()
    };
    let tags = ReplayGainTags {
        track_gain_db: Some(6.),
        track_peak: Some(0.8),
        ..Default::default()
    };
    let mut p = processor(&c, tags);
    let mut a = [0.8, 0.8];
    let st = p.process(&mut a);
    assert!((st.applied_preamp_db - 1.9382).abs() < 0.001);
    assert!((a[0] - 1.).abs() < 1e-6);
    c.replay_gain = ReplayGainMode::Album;
    let p = processor(&c, tags);
    assert_eq!(p.applied_preamp_db(), -4.);
    c.replay_gain = ReplayGainMode::Off;
    assert_eq!(processor(&c, tags).applied_preamp_db(), 1.);
}
#[test]
fn limiter_handles_hot_inputs_and_is_transparent_below_knee() {
    let c = DspConfig {
        limiter_enabled: true,
        ..DspConfig::default()
    };
    let mut x = [
        0.1,
        -0.9,
        1.4125376,
        -1.4125376,
        f32::NAN,
        f32::INFINITY,
        0.95,
        -0.95,
    ];
    let s = processor(&c, Default::default()).process(&mut x);
    assert_eq!(s.clipped_samples, 4);
    assert!(x.iter().all(|v| v.is_finite() && v.abs() <= 0.988554));
    assert_eq!(&x[..2], &[0.1, -0.9]);
    assert_eq!(x[4], 0.);
    assert_eq!(x[2], -x[3]);
}
#[test]
fn seek_resets_histories_and_rapid_changes_are_smoothed() {
    let mut p = processor(&DspConfig::default(), Default::default());
    let boost = DspConfig {
        preamp_db: 6.,
        ..Default::default()
    };
    p.set_config(&boost, Default::default()).unwrap();
    let mut x = [0.25; 120];
    p.process(&mut x);
    p.set_config(&DspConfig::default(), Default::default())
        .unwrap();
    let mut y = [0.25; 1920];
    p.process(&mut y);
    let mut both = x.to_vec();
    both.extend(y);
    assert!(both.windows(2).all(|a| (a[0] - a[1]).abs() < 0.001));
    assert!(p.is_bypass());
    let mut p = processor(
        &single(band(FilterKind::LowPass, 200., 0., 1.5), false),
        Default::default(),
    );
    p.process(&mut [0.8; 200]);
    p.reset();
    let mut silence = [0.; 2048];
    p.process(&mut silence);
    assert!(silence.iter().all(|&x| x == 0.));
}
#[test]
fn volume_ramp_is_one_gain_per_frame_and_returns_to_bypass() {
    let mut p = processor(&DspConfig::default(), Default::default());
    p.set_volume(0.5).unwrap();
    let mut x = vec![0.4; 2441];
    for chunk in x.chunks_mut(17) {
        p.process(chunk);
    }
    assert!(x
        .iter()
        .step_by(2)
        .zip(x.iter().skip(1).step_by(2))
        .all(|(left, right)| left == right));
    assert_eq!(x[2440], 0.2);
    assert!(p.stages().software_volume);
    assert!(p.set_volume(f32::NAN).is_err());
    p.set_volume(1.).unwrap();
    p.reset();
    assert!(p.is_bypass());
}
#[test]
fn rate_limited_extremes_remain_finite() {
    let mut c = single(band(FilterKind::HighShelf, 20000., 18., 18.), true);
    c.bands[1] = band(FilterKind::LowPass, 20., 0., 18.);
    c.limiter_enabled = true;
    for rate in [8000, 44100, 768000] {
        let mut p = Processor::new(rate, 1, &c, Default::default()).unwrap();
        let mut x = vec![f32::MAX; 4096];
        p.process(&mut x);
        assert!(x.iter().all(|s| s.is_finite() && s.abs() <= 1.));
    }
}
#[test]
fn preset_import_export_checked_and_round_trips() {
    let s="\u{FEFF}Preamp: -5.2 dB\r\nFilter 1: ON PK Fc 250 Hz Gain 5.2 dB Q 1.4 # bass\r\nFilter 2: OFF HSC Fc 8000 Hz Gain -2 dB Q 0.7\nFilter 3: ON LPQ Fc 19000 Hz Q 0.8";
    let c = preset::parse(s).unwrap();
    assert_eq!(c.bands.len(), 5);
    assert!(c.peq_enabled);
    assert!(!c.auto_preamp);
    assert_eq!(preset::parse(&preset::export(&c).unwrap()).unwrap(), c);
    for s in [
        "",
        "Filter 11: ON PK Fc 100 Hz Gain 5 dB Q 1",
        "Filter 0: ON PK Fc 100 Hz Gain 1 dB Q 1",
        "Preamp: NaN dB",
        "Preamp: 1 dB\nPreamp: 2 dB",
        "Filter 1: ON PK Fc 100 Hz Gain 19 dB Q 1",
        "Filter 1: ON LPQ Fc 20 Hz Q 0",
        "Filter 1: ON XYZ Fc 100 Hz Q 1",
        "Preamp: 4 Hz",
    ] {
        assert!(preset::parse(s).is_err(), "accepted {s}");
    }
}
#[test]
fn replaygain_peak_and_eq_headroom_compose_in_signal_order() {
    let mut cfg = single(band(FilterKind::Peak, 1000., 6., 1.), true);
    cfg.replay_gain = ReplayGainMode::Track;
    let tags = ReplayGainTags {
        track_gain_db: Some(12.),
        track_peak: Some(0.8),
        ..Default::default()
    };
    let p = processor(&cfg, tags);
    assert!((p.applied_preamp_db() - (-4.0618)).abs() < 0.001);
}
#[test]
fn apo_auto_headroom_is_safe_for_external_players_and_round_trips() {
    let c = single(band(FilterKind::Peak, 1000., 8., 1.), true);
    let s = preset::export(&c).unwrap();
    let preamp = s.lines().next().unwrap();
    assert_eq!(preamp, "Preamp: -8 dB");
    let restored = preset::parse(&s).unwrap();
    assert_eq!(restored, c);
    // Honor values edited by another APO-compatible editor.
    let changed = preset::parse(&s.replacen(preamp, "Preamp: -3 dB", 1)).unwrap();
    assert!(!changed.auto_preamp);
    assert_eq!(changed.preamp_db, -3.);
    let external = preset::parse(&format!(
        "{}\nFilter 10: OFF None",
        s.lines()
            .filter(|l| !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
    ))
    .unwrap();
    assert_eq!(external.preamp_db, -8.);
    assert!(!external.auto_preamp);
    assert!(!external.bands[9].enabled);
}
