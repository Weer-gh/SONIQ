use engine_api::*;
use serde_json::{json, Value};

#[test]
fn legacy_is_the_default_and_idle_does_not_claim_hardware() {
    assert_eq!(OutputMode::default(), OutputMode::LegacyMedia3);
    let s = EngineSnapshot::default();
    assert_eq!(s.contract_version, 1);
    assert_eq!(s.state, EngineState::Idle);
    assert_eq!(s.active_sink, None);
    assert_eq!(s.source_format, None);
    assert_eq!(s.output_format, None);
    assert!(matches!(
        s.bit_perfect_status,
        BitPerfectStatus::Inactive(_)
    ));
    assert_eq!(s.usb_hw_volume_db, None);
}
#[test]
fn deserialize_every_command_and_round_trip_json() {
    let source = json!({"type":"Path","path":"/tmp/test.wav"});
    for v in [
        json!({"type":"LoadTrack","source":{"type":"Fd","fd":13},"start_position_ms":99,"autoplay":false}),
        json!({"type":"QueueNext","source":source}),
        json!({"type":"Play"}),
        json!({"type":"Pause"}),
        json!({"type":"Stop"}),
        json!({"type":"Seek","position_ms":12345}),
        json!({"type":"SetOutputMode","mode":"UsbDirect"}),
        json!({"type":"SetDspConfig","config":serde_json::to_value(DspConfig::default()).unwrap()}),
        json!({"type":"SetVolume","mode":"Software","value_linear":0.5}),
        json!({"type":"AttachUsbDevice","fd":3,"device_id":7,"device_name":"DAC"}),
        json!({"type":"DetachUsbDevice","device_id":7}),
    ] {
        let c = serde_json::from_value::<EngineCommand>(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(c).unwrap(), v);
    }
    assert!(serde_json::from_value::<EngineCommand>(json!({"type":"PretendUsbDirect"})).is_err());
}
#[test]
fn snapshot_has_an_explicit_failure_reason() {
    let mut s = EngineSnapshot::default();
    s.bit_perfect_status = BitPerfectStatus::Inactive(BitPerfectReason::UsbPermissionMissing);
    s.last_error = Some(EngineError::new(
        ErrorCode::UsbPermissionMissing,
        "No user permission",
    ));
    let v = serde_json::to_value(&s).unwrap();
    assert_eq!(
        v["bit_perfect_status"],
        json!({"status":"Inactive","reason":"UsbPermissionMissing"})
    );
    assert_eq!(
        v["last_error"]["code"],
        Value::String("UsbPermissionMissing".into())
    );
    assert_eq!(serde_json::from_value::<EngineSnapshot>(v).unwrap(), s);
}
#[test]
fn bypass_flags_do_not_substitute_for_output_evidence() {
    let mut src = SourceFormat {
        codec: "flac".into(),
        sample_rate: 48000,
        bit_depth: Some(24),
        channels: 2,
        bitrate_kbps: None,
    };
    let mut out = OutputFormat {
        sample_rate: 48000,
        sample_format: SampleFormat::I24Packed,
        channels: 2,
    };
    let zero = DspActiveStages::default();
    let status = |src: &SourceFormat, out: OutputFormat, p, verified, stages, preamp, fade| {
        bit_perfect_status(Some(src), Some(out), p, verified, stages, preamp, fade)
    };
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(24),
            true,
            zero,
            0.,
            false
        ),
        BitPerfectStatus::Active
    );
    use BitPerfectReason as R;
    use BitPerfectStatus::Inactive;
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(24),
            false,
            zero,
            0.,
            false
        ),
        Inactive(R::UnverifiedRoute)
    );
    assert_eq!(
        status(&src, out, Precision::LossyOrUnknown, true, zero, 0., false),
        Inactive(R::FormatConverted)
    );
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(24),
            true,
            zero,
            0.,
            true
        ),
        Inactive(R::StreamTransition)
    );
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(24),
            true,
            DspActiveStages {
                software_volume: true,
                ..zero
            },
            0.,
            false
        ),
        Inactive(R::SoftwareVolume)
    );
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(24),
            true,
            zero,
            -1.,
            false
        ),
        Inactive(R::DspEnabled)
    );
    out.sample_rate = 96000;
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(24),
            true,
            zero,
            0.,
            false
        ),
        Inactive(R::SampleRateMismatch)
    );
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(24),
            true,
            DspActiveStages {
                resampler: true,
                ..zero
            },
            0.,
            false
        ),
        Inactive(R::ResamplerActive)
    );
    out.sample_rate = src.sample_rate;
    out.sample_format = SampleFormat::I32;
    src.bit_depth = Some(32);
    assert_eq!(
        status(
            &src,
            out,
            Precision::LosslessInteger(32),
            true,
            zero,
            0.,
            false
        ),
        Inactive(R::FormatConverted)
    );
}
#[test]
fn invalid_configs_rejected_before_handoff() {
    let ok = DspConfig::default();
    assert_eq!(ok.bands.len(), 5);
    assert!(ok.validate().is_ok());
    let mut c = ok.clone();
    c.bands[0].q = f32::NAN;
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.bands[0].gain_db = 19.;
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.fallback_preamp_db = f32::INFINITY;
    assert!(c.validate().is_err());
    let mut c = ok;
    c.peq_enabled = true;
    c.bands.clear();
    assert!(c.validate().is_err());
}
