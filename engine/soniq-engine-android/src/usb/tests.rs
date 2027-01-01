use super::{
    descriptor::{self, Range},
    pcm::{pack, PacketClock},
    UsbError,
};
fn config(parts: &[&[u8]]) -> Vec<u8> {
    let mut v = vec![9, 2, 0, 0, 2, 1, 0, 0x80, 50];
    for p in parts {
        assert_eq!(p[0] as usize, p.len());
        v.extend_from_slice(p);
    }
    let n = (v.len() as u16).to_le_bytes();
    v[2..4].copy_from_slice(&n);
    v
}
// Minimal class-compliant OUT-only fixtures, not a purported device capture.
fn basic(feature: bool) -> Vec<u8> {
    let mut list: Vec<&[u8]> = vec![
        &[9, 4, 0, 0, 0, 1, 1, 0, 0],
        &[9, 36, 1, 0, 1, 40, 0, 1, 1],
        &[12, 36, 2, 1, 1, 1, 0, 2, 3, 0, 0, 0],
    ];
    if feature {
        list.extend([
            &[10, 36, 6, 2, 1, 1, 3, 0, 0, 0][..],
            &[9, 36, 3, 3, 1, 3, 0, 2, 0],
        ]);
    } else {
        list.push(&[9, 36, 3, 3, 1, 3, 0, 1, 0]);
    }
    list.extend([
        &[9, 4, 1, 0, 0, 1, 2, 0, 0][..],
        &[9, 4, 1, 1, 1, 1, 2, 0, 0],
        &[7, 36, 1, 1, 1, 1, 0],
        &[11, 36, 2, 1, 2, 2, 16, 1, 0x80, 0xbb, 0],
        &[9, 5, 1, 9, 192, 0, 1, 0, 0],
        &[7, 37, 1, 1, 0, 0, 0],
    ]);
    config(&list)
}
fn uac2() -> Vec<u8> {
    config(&[
        &[8, 11, 0, 2, 1, 0, 32, 0],
        &[9, 4, 0, 0, 0, 1, 1, 32, 0],
        &[9, 36, 1, 0, 2, 1, 64, 0, 0],
        &[8, 36, 10, 5, 3, 7, 0, 0],
        &[17, 36, 2, 1, 1, 1, 0, 5, 2, 3, 0, 0, 0, 0, 0, 0, 0],
        &[18, 36, 6, 2, 1, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        &[12, 36, 3, 3, 1, 3, 0, 2, 5, 0, 0, 0],
        &[9, 4, 1, 0, 0, 1, 2, 32, 0],
        &[9, 4, 1, 1, 2, 1, 2, 32, 0],
        &[16, 36, 1, 1, 0, 1, 1, 0, 0, 0, 2, 3, 0, 0, 0, 0],
        &[6, 36, 2, 1, 3, 24],
        &[7, 5, 1, 5, 0x28, 1, 1],
        &[8, 37, 1, 0, 0, 0, 0, 0],
        &[7, 5, 0x81, 17, 4, 0, 4],
    ])
}
#[test]
fn uac1_single_rate_and_optional_volume() {
    for feature in [true, false] {
        let a = descriptor::parse(&basic(feature)).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].feature, feature.then_some(2));
        let f = descriptor::choose(&a, 44100, 2, 16, false).unwrap();
        assert_eq!(
            (f.rate, f.channels, f.bits, f.slot_bytes),
            (48000, 2, 16, 2)
        );
        assert!(a[0].rate_control);
    }
}
#[test]
fn uac2_high_speed_clock_and_feedback() {
    let mut a = descriptor::parse(&uac2()).unwrap();
    assert_eq!(a[0].clock, Some(5));
    assert!(a[0].clock_writable);
    assert_eq!(a[0].feedback.unwrap().address, 0x81);
    assert_eq!(a[0].feature, Some(2));
    let rates = [
        44100u32, 48000, 88200, 96000, 176400, 192000, 352800, 384000,
    ];
    let mut reply = vec![8, 0];
    for r in rates {
        reply.extend(r.to_le_bytes());
        reply.extend(r.to_le_bytes());
        reply.extend([0; 4]);
    }
    a[0].rates = descriptor::clock_ranges(&reply).unwrap();
    for r in rates {
        assert_eq!(descriptor::choose(&a, r, 2, 24, true).unwrap().rate, r);
    }
    assert_eq!(
        descriptor::choose(&a, 32000, 2, 24, true).unwrap().rate,
        96000
    );
    a[0].data.max_packet = 32;
    assert!(descriptor::choose(&a, 384000, 2, 24, true).is_err());
    assert!(descriptor::clock_ranges(&reply[..8]).is_err());
}
#[test]
fn ambiguous_usb_audio_never_fabricates_pcm_support() {
    let mut bytes = uac2();
    let idx = bytes
        .windows(7)
        .position(|w| w == [7, 5, 0x81, 17, 4, 0, 4])
        .unwrap();
    bytes[idx + 3] = 0x21;
    assert_eq!(
        descriptor::parse(&bytes).unwrap_err(),
        UsbError::Unsupported
    );
    let mut bytes = basic(true);
    let n = bytes.windows(4).position(|w| w == [9, 5, 1, 9]).unwrap();
    bytes[n + 2] = 0x81;
    assert_eq!(
        descriptor::parse(&bytes).unwrap_err(),
        UsbError::Unsupported
    );
    let mut bytes = basic(true);
    bytes[9] = 0;
    assert_eq!(
        descriptor::parse(&bytes).unwrap_err(),
        UsbError::MalformedDescriptor
    );
}
#[test]
fn truncated_descriptors_do_not_panic() {
    let source = uac2();
    for n in 9..source.len() {
        let mut d = source[..n].to_vec();
        d[2..4].copy_from_slice(&(n as u16).to_le_bytes());
        let _ = descriptor::parse(&d);
    }
    for n in 9..source.len() {
        let mut d = source.clone();
        d[n] = 255;
        let _ = descriptor::parse(&d);
    }
}
#[test]
fn pcm_little_endian_and_clipping() {
    for bits in [16, 24, 32] {
        let n = bits as usize / 8;
        let mut out = vec![99; 5 * n];
        assert!(pack(&[-2., 0., 1., 0.5, f32::NAN], &mut out, bits, n as u8));
        let mut neg = vec![0; n];
        neg[n - 1] = 0x80;
        let mut pos = vec![255; n];
        pos[n - 1] = 0x7f;
        let mut half = vec![0; n];
        half[n - 1] = 0x40;
        assert_eq!(&out[..n], neg);
        assert_eq!(&out[n..2 * n], vec![0; n]);
        assert_eq!(&out[2 * n..3 * n], pos);
        assert_eq!(&out[3 * n..4 * n], half);
        assert_eq!(&out[4 * n..], vec![0; n]);
    }
    assert!(!pack(&[0.], &mut [0; 2], 24, 3));
    let mut pad = [0; 4];
    assert!(pack(&[1.], &mut pad, 24, 4));
    assert_eq!(pad, [0, 255, 255, 127]);
}
#[test]
fn packet_clock_no_drift_and_feedback_units() {
    let mut f = PacketClock::new(44100, 1000, false);
    assert_eq!((0..10000).map(|_| f.frames()).sum::<usize>(), 441000);
    let mut f = PacketClock::new(48000, 1000, false);
    assert!(f.feedback(&[0, 0, 12]));
    assert_eq!(f.frames(), 48);
    assert!(!f.feedback(&[0, 0, 0]));
    let mut h = PacketClock::new(48000, 500, true);
    assert!(!h.feedback(&[0, 0, 12]));
    assert!(h.feedback(&[0, 0, 6, 0]));
    assert_eq!(h.frames(), 24);
    let r = Range {
        lo: 8000,
        hi: 192000,
        step: 8000,
    };
    assert!(r.candidates(32000).contains(&32000));
    assert!(!r.candidates(44100).contains(&44100));
}
#[test]
fn hardware_descriptor_snapshots() {
    let yuki = include_bytes!("fixtures/yuki-uac2.bin");
    let mut alts = descriptor::parse(yuki).unwrap();
    // Raw DSD alt 4 must never be treated as PCM.
    assert_eq!(
        alts.iter()
            .map(|a| (a.alt, a.slot, a.bits))
            .collect::<Vec<_>>(),
        vec![(1, 2, 16), (2, 3, 24), (3, 4, 32)]
    );
    assert!(alts.iter().all(|a| a.feature == Some(3)
        && a.clock == Some(5)
        && a.feedback.unwrap().address == 0x81));
    let advertised = [
        44100, 48000, 64000, 88200, 96000, 128000, 176400, 192000, 256000, 352800, 384000, 512000,
        705600, 768000,
    ];
    for a in &mut alts {
        a.rates = advertised
            .iter()
            .map(|&r| Range {
                lo: r,
                hi: r,
                step: 0,
            })
            .collect();
    }
    for hz in advertised {
        let f = descriptor::choose(&alts, hz, 2, 24, true).unwrap();
        assert_eq!((f.rate, f.bits), (hz, 24));
    }
    let dock = descriptor::parse(include_bytes!("fixtures/thinkpad-uac1.bin")).unwrap();
    assert_eq!(dock.len(), 1);
    let a = &dock[0];
    assert_eq!(
        (a.as_iface, a.data.address, a.bits, a.channels),
        (2, 1, 16, 2)
    );
    assert!(a.feature.is_none());
    assert_eq!(a.rates.len(), 5);
    assert_eq!(
        descriptor::parse(include_bytes!("fixtures/cm108-capture.bin")).unwrap_err(),
        UsbError::Unsupported
    );
}
#[test]
fn actual_48_only_headset() {
    // Two AC functions reuse terminal IDs; association must follow the UAC1 header's
    // listed streaming interfaces rather than the first terminal in the configuration.
    let a = descriptor::parse(include_bytes!("fixtures/jbl-48-only.bin")).unwrap();
    assert_eq!(a.len(), 2);
    assert!(a.iter().all(|s| s.bits == 16
        && s.rates
            == [Range {
                lo: 48000,
                hi: 48000,
                step: 0
            }]));
    assert_eq!(
        descriptor::choose(&a, 44100, 2, 16, false).unwrap().rate,
        48000
    );
}

#[test]
fn fractional_44100_usb_clock_preserves_pcm_sequence_across_urb_boundaries() {
    // Known generated integers, exactly representable in both f32 and signed PCM16.
    let mut clock = PacketClock::new(44_100, 125, true);
    let mut at = 0usize;
    let mut decoded = Vec::new();
    for _ in 0..250 {
        let mut urb = Vec::new();
        for _ in 0..crate::usb_stats::packets_per_urb(125) {
            let n = clock.frames();
            assert!((5..=6).contains(&n));
            let x: Vec<_> = (at..at + n)
                .flat_map(|i| {
                    let v = ((i % 1024) as f32) / 32768.;
                    [v, -v]
                })
                .collect();
            let mut bytes = vec![0; 4 * n];
            assert!(pack(&x, &mut bytes, 16, 2));
            urb.extend(bytes);
            at += n;
        }
        decoded.extend(urb.chunks_exact(4).map(|p| {
            let l = i16::from_le_bytes([p[0], p[1]]);
            assert_eq!(-l, i16::from_le_bytes([p[2], p[3]]));
            l
        }));
    }
    assert_eq!(at, 44_100);
    assert!(decoded
        .iter()
        .enumerate()
        .all(|(i, &s)| s == (i % 1024) as i16));
    let feedback = ((44_110f64 / 8000.) * 65536.).round() as u32;
    assert!(clock.feedback(&feedback.to_le_bytes()));
    assert_eq!(clock.feedback_hz(), 44_110);
    assert!(!clock.feedback(&0u32.to_le_bytes()));
    assert_eq!(clock.feedback_hz(), 44_110);
    assert!((44_109..=44_111).contains(&(0..8000).map(|_| clock.frames()).sum::<usize>()));
}

#[test]
fn cached_configuration_must_match_active_value_and_be_complete() {
    let one = basic(true);
    let mut two = uac2();
    two[5] = 2;
    let mut raw = vec![0_u8; 18];
    raw[0] = 18;
    raw[1] = 1;
    raw[17] = 2;
    raw.extend(&one);
    raw.extend(&two);
    assert_eq!(descriptor::cached_configuration(&raw, 1), Some(one));
    assert_eq!(descriptor::cached_configuration(&raw, 2), Some(two.clone()));
    assert!(descriptor::cached_configuration(&raw, 0).is_none());
    raw.pop();
    assert!(descriptor::cached_configuration(&raw, 2).is_none());
    assert!(descriptor::interface_inventory(&two).contains("class=01/02/20"));
}

#[test]
fn feature_unit_supports_full_per_channel_and_rejects_reserved_access() {
    use super::volume::{capability, Capability::*};
    let mut u1 = basic(true);
    let i = u1.windows(3).position(|w| w == [10, 36, 6]).unwrap();
    u1[i + 6] = 0;
    u1[i + 7] = 3;
    u1[i + 8] = 3;
    let alts = descriptor::parse(&u1).unwrap();
    assert_eq!(capability(&alts[0].volume_controls, 2), Some(Channels));
    let mut u2 = uac2();
    let i = u2.windows(3).position(|w| w == [18, 36, 6]).unwrap();
    u2[i + 5] = 0;
    u2[i + 9] = 12;
    u2[i + 13] = 12;
    let alts = descriptor::parse(&u2).unwrap();
    assert_eq!(capability(&alts[0].volume_controls, 2), Some(Channels));
    u2[i + 5] = 12;
    u2[i + 9] = 4;
    let alts = descriptor::parse(&u2).unwrap();
    assert_eq!(capability(&alts[0].volume_controls, 2), Some(Master));
    u2[i + 9] = 8; // reserved UAC2 volume access is not treated as writable/absent
    let alts = descriptor::parse(&u2).unwrap();
    assert_eq!(capability(&alts[0].volume_controls, 2), None);
}
#[test]
fn signed_integer_pcm16_and_pcm24_roundtrip_exactly_including_extrema() {
    let source: Vec<_> = (-32768_i32..=32767).collect();
    let samples: Vec<_> = source.iter().map(|x| *x as f32 / 32768.).collect();
    let mut out = vec![0; samples.len() * 2];
    assert!(pack(&samples, &mut out, 16, 2));
    for (x, bytes) in source.iter().zip(out.chunks_exact(2)) {
        assert_eq!(i16::from_le_bytes(bytes.try_into().unwrap()) as i32, *x);
    }
    let mut source = vec![-8388608_i32, -8388607, -1, 0, 1, 8388606, 8388607];
    let mut entropy = 123_u32;
    for _ in 0..4096 {
        entropy = entropy.wrapping_mul(1664525).wrapping_add(1013904223);
        source.push((entropy as i32) >> 8);
    }
    let samples: Vec<_> = source.iter().map(|x| *x as f32 / 8388608.).collect();
    for slot in [3, 4] {
        let mut out = vec![0; samples.len() * slot];
        assert!(pack(&samples, &mut out, 24, slot as u8));
        for (x, bytes) in source.iter().zip(out.chunks_exact(slot)) {
            if slot == 3 {
                assert_eq!(bytes, &x.to_le_bytes()[..3]);
            } else {
                assert_eq!(bytes, &(x << 8).to_le_bytes());
            }
        }
    }
}
