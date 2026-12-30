use resampler::{Quality, Resampler, HEADROOM_LINEAR};
fn run(
    input: &[f32],
    from: u32,
    to: u32,
    quality: Quality,
    channels: usize,
    chunk: usize,
) -> Vec<f32> {
    let mut r = Resampler::new(from, to, channels, quality).unwrap();
    let mut y = Vec::new();
    for x in input.chunks(chunk * channels) {
        r.push_interleaved(x, &mut y).unwrap();
    }
    r.finish(&mut y).unwrap();
    r.finish(&mut y).unwrap();
    y
}
#[test]
fn equal_rate_is_bitwise_identity_even_in_tiny_blocks() {
    let x = [0., -0., 1., -1., f32::from_bits(1), -0.12345];
    let y = run(&x, 44100, 44100, Quality::High, 2, 1);
    assert!(x.iter().zip(y).all(|(a, b)| a.to_bits() == b.to_bits()));
    let r = Resampler::new(44100, 44100, 2, Quality::High).unwrap();
    assert!(!r.active());
    assert_eq!(r.headroom_db(), 0.);
}
fn energy_at(x: &[f32], hz: f64, fs: u32) -> f64 {
    let mut c = 0.;
    let mut s = 0.;
    for (i, &v) in x.iter().enumerate() {
        let w = 2. * std::f64::consts::PI * hz * i as f64 / f64::from(fs);
        c += f64::from(v) * w.cos();
        s += f64::from(v) * w.sin();
    }
    2. * c.hypot(s) / x.len() as f64
}
#[test]
fn one_khz_preserved_without_added_harmonics_both_directions() {
    for (src, dst) in [(44100, 48000), (48000, 44100)] {
        for q in [Quality::Balanced, Quality::High] {
            let wave = (0..src)
                .map(|i| (2. * std::f32::consts::PI * 1000. * i as f32 / src as f32).sin() * 0.5)
                .collect::<Vec<_>>();
            let y = run(&wave, src, dst, q, 1, 137);
            assert_eq!(y.len(), dst as usize);
            let section = &y[dst as usize / 10..dst as usize * 9 / 10]; // integer 800 cycles
            let a = energy_at(section, 1000., dst);
            assert!(
                (a - 0.5 * f64::from(HEADROOM_LINEAR)).abs() < 0.001,
                "amplitude {a}"
            );
            for f in [990., 1010., 2000., 3000., 4000.] {
                assert!(
                    energy_at(section, f, dst) < a * 0.0002,
                    "{src}->{dst} spur {f}"
                );
            }
        }
    }
}
#[test]
fn gapless_block_boundaries_and_tail_exactly_once() {
    for count in [1, 17, 511, 512, 513, 2161, 20500] {
        let input = (0..count * 2)
            .map(|x| 0.25 * (x as f32 * 0.036).sin())
            .collect::<Vec<_>>();
        let a = run(&input, 48000, 44100, Quality::Balanced, 2, 17);
        let b = run(&input, 48000, 44100, Quality::Balanced, 2, 1139);
        assert_eq!(a, b);
        assert_eq!(a.len(), 2 * ((count * 44100 + 24000) / 48000));
    }
}
#[test]
fn isolated_impulse_preserves_timing_and_channel_separation() {
    let mut x = vec![0.; 4800 * 2];
    x[960 * 2] = 0.7;
    let y = run(&x, 48000, 44100, Quality::High, 2, 61);
    let (frame, _) = (0..y.len() / 2)
        .map(|i| (i, y[i * 2].abs()))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(
        frame.abs_diff(882) <= 1,
        "pulse moved to {frame}, expected 882"
    );
    assert!(y.iter().skip(1).step_by(2).all(|&r| r == 0.));
}
#[test]
fn seek_discards_filter_memory_and_rejects_bad_frames() {
    let mut r = Resampler::new(48000, 44100, 2, Quality::High).unwrap();
    let mut y = Vec::new();
    assert!(r.push_interleaved(&[1.], &mut y).is_err());
    r.push_interleaved(&[1.; 600], &mut y).unwrap();
    r.reset();
    y.clear();
    r.push_interleaved(&[0.; 2304], &mut y).unwrap();
    r.finish(&mut y).unwrap();
    assert!(y.iter().all(|&v| v == 0.));
    assert!(r.push_interleaved(&[], &mut y).is_err());
    assert!(Resampler::new(0, 48000, 2, Quality::High).is_err());
}
#[test]
fn gapless_mark_includes_pending_lookahead_and_is_cumulative() {
    let mut r = Resampler::new(44100, 48000, 1, Quality::High).unwrap();
    let mut y = Vec::new();
    r.push_interleaved(&[0.2; 400], &mut y).unwrap();
    assert!(y.is_empty());
    assert_eq!(r.expected_output_frames(), 435);
    r.push_interleaved(&[0.2; 400], &mut y).unwrap();
    assert_eq!(r.expected_output_frames(), 871); // round once over the whole stream
    r.finish(&mut y).unwrap();
    assert_eq!(y.len() as u64, r.expected_output_frames());
    r.reset();
    assert_eq!(r.expected_output_frames(), 0);
}
