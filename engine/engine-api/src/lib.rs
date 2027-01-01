//! SONIQ's platform-independent control plane. Never allocate/serialize these types in a render callback.
use serde::{Deserialize, Serialize};
use std::fmt;
pub const CONTRACT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OutputMode {
    Auto,
    UsbDirect,
    Oboe,
    #[default]
    LegacyMedia3,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActiveSink {
    UsbUac,
    OboeAAudio,
    OboeOpenSLES,
    LegacyMedia3,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EngineState {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Buffering,
    Error,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleFormat {
    I16,
    I24Packed,
    I32,
    F32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VolumeMode {
    Software,
    UsbHardware,
    #[default]
    SystemPassthrough,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ResamplerQuality {
    #[default]
    Balanced,
    High,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterKind {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum AudioSource {
    Path {
        path: String,
    },
    /// Borrowed for the duration of synchronous command submission only. Receiver must duplicate
    /// before returning to the owner, and close its own duplicate on all success/error paths.
    Fd {
        fd: i32,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFormat {
    pub codec: String,
    pub sample_rate: u32,
    pub bit_depth: Option<u16>,
    pub channels: u16,
    pub bitrate_kbps: Option<u32>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputFormat {
    pub sample_rate: u32,
    pub sample_format: SampleFormat,
    pub channels: u16,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplayGainTags {
    pub track_gain_db: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_gain_db: Option<f32>,
    pub album_peak: Option<f32>,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PeqBand {
    pub enabled: bool,
    pub kind: FilterKind,
    pub freq_hz: f32,
    pub gain_db: f32,
    pub q: f32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DspConfig {
    pub replay_gain: ReplayGainMode,
    pub preamp_db: f32,
    pub fallback_preamp_db: f32,
    pub prevent_clipping: bool,
    pub peq_enabled: bool,
    pub bands: Vec<PeqBand>,
    pub auto_preamp: bool,
    pub limiter_enabled: bool,
}
impl Default for DspConfig {
    fn default() -> Self {
        Self {
            replay_gain: ReplayGainMode::Off,
            preamp_db: 0.0,
            fallback_preamp_db: 0.0,
            prevent_clipping: true,
            peq_enabled: false,
            bands: [60., 250., 1000., 4000., 12000.]
                .into_iter()
                .map(|freq_hz| PeqBand {
                    enabled: false,
                    kind: FilterKind::Peak,
                    freq_hz,
                    gain_db: 0.,
                    q: 0.707,
                })
                .collect(),
            auto_preamp: true,
            limiter_enabled: false,
        }
    }
}
impl DspConfig {
    pub fn validate(&self) -> Result<(), EngineError> {
        if !(-60.0..=60.0).contains(&self.preamp_db)
            || !(-60.0..=60.0).contains(&self.fallback_preamp_db)
        {
            return Err(EngineError::new(
                ErrorCode::InvalidArgument,
                "Preamp must be finite and in -60..=60 dB",
            ));
        }
        if self.bands.len() > 10 || (self.peq_enabled && self.bands.len() < 5) {
            return Err(EngineError::new(
                ErrorCode::InvalidArgument,
                "Enabled EQ needs 5–10 bands; maximum is 10",
            ));
        }
        if self.bands.iter().any(|b| {
            !(20.0..=20000.).contains(&b.freq_hz)
                || !(-18.0..=18.).contains(&b.gain_db)
                || !(0.1..=18.0).contains(&b.q)
        }) {
            return Err(EngineError::new(
                ErrorCode::InvalidArgument,
                "Invalid PEQ frequency, gain, or Q",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum EngineCommand {
    LoadTrack {
        source: AudioSource,
        start_position_ms: u64,
        autoplay: bool,
    },
    QueueNext {
        source: AudioSource,
    },
    Play,
    Pause,
    Stop,
    Seek {
        position_ms: u64,
    },
    SetOutputMode {
        mode: OutputMode,
    },
    SetDspConfig {
        config: DspConfig,
    },
    SetBitPerfect {
        enabled: bool,
    },
    SetVolume {
        mode: VolumeMode,
        value_linear: f32,
    },
    AttachUsbDevice {
        fd: i32,
        device_id: i32,
        device_name: String,
    },
    DetachUsbDevice {
        device_id: i32,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    InvalidArgument,
    InvalidState,
    Io,
    UnsupportedFormat,
    Decode,
    UsbPermissionMissing,
    UsbDescriptorUnsupported,
    DeviceDisconnected,
    SinkUnavailable,
    Resample,
    Dsp,
    Internal,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineError {
    pub code: ErrorCode,
    pub message: String,
}
impl EngineError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}
impl std::error::Error for EngineError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BitPerfectReason {
    SampleRateMismatch,
    FormatConverted,
    DspEnabled,
    ResamplerActive,
    UsbPermissionMissing,
    UsbDescriptorUnsupported,
    FirmwareFallback,
    UnverifiedRoute,
    NoSource,
    StreamTransition,
    SoftwareVolume,
    NotRequested,
    HardwareVolumeUnverified,
    SafetyGainRequired,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", content = "reason")]
pub enum BitPerfectStatus {
    Active,
    Inactive(BitPerfectReason),
}
impl Default for BitPerfectStatus {
    fn default() -> Self {
        Self::Inactive(BitPerfectReason::NoSource)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DspActiveStages {
    pub replay_gain: bool,
    pub peq: bool,
    pub resampler: bool,
    pub limiter: bool,
    pub software_volume: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngineSnapshot {
    pub contract_version: u32,
    pub state: EngineState,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub source_format: Option<SourceFormat>,
    pub output_format: Option<OutputFormat>,
    pub active_sink: Option<ActiveSink>,
    pub bit_perfect_status: BitPerfectStatus,
    pub device_supported_rates: Vec<u32>,
    pub dsp_active_stages: DspActiveStages,
    pub applied_preamp_db: f32,
    pub underrun_count: u64,
    pub clipped_samples_count: u64,
    pub usb_hw_volume_db: Option<f32>,
    pub last_error: Option<EngineError>,
}
impl Default for EngineSnapshot {
    fn default() -> Self {
        Self {
            contract_version: CONTRACT_VERSION,
            state: EngineState::Idle,
            position_ms: 0,
            duration_ms: 0,
            source_format: None,
            output_format: None,
            active_sink: None,
            bit_perfect_status: BitPerfectStatus::default(),
            device_supported_rates: Vec::new(),
            dsp_active_stages: DspActiveStages::default(),
            applied_preamp_db: 0.,
            underrun_count: 0,
            clipped_samples_count: 0,
            usb_hw_volume_db: None,
            last_error: None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value")]
pub enum EngineEvent {
    StateChanged(EngineState),
    RouteChanged(ActiveSink),
    TrackEnded,
    GaplessTransition,
    Error(EngineError),
}

/// Evidence about the *decoded* source (lossy decoding cannot prove an unchanged source stream).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precision {
    LosslessInteger(u16),
    LosslessF32,
    LossyOrUnknown,
}
/// Evaluate digital PCM identity, not analogue reproduction. Caller passes verified=true only for
/// a confirmed direct device transfer with verified format, packing, rate and channel layout.
/// Float32 can exactly represent the full signed PCM16/24 range, not all PCM32 integer values.
pub fn bit_perfect_status(
    source: Option<&SourceFormat>,
    output: Option<OutputFormat>,
    precision: Precision,
    verified_direct_route: bool,
    stages: DspActiveStages,
    applied_preamp_db: f32,
    transition_fade: bool,
) -> BitPerfectStatus {
    use BitPerfectReason::*;
    use BitPerfectStatus::{Active, Inactive};
    let Some(src) = source else {
        return Inactive(NoSource);
    };
    let Some(out) = output else {
        return Inactive(UnverifiedRoute);
    };
    if src.sample_rate == 0 || src.channels == 0 || out.sample_rate == 0 || out.channels == 0 {
        return Inactive(UnverifiedRoute);
    }
    if stages.resampler {
        return Inactive(ResamplerActive);
    }
    if src.sample_rate != out.sample_rate {
        return Inactive(SampleRateMismatch);
    }
    if transition_fade {
        return Inactive(StreamTransition);
    }
    if stages.software_volume {
        return Inactive(SoftwareVolume);
    }
    if stages.replay_gain || stages.peq || stages.limiter || applied_preamp_db != 0.0 {
        return Inactive(DspEnabled);
    }
    if !verified_direct_route {
        return Inactive(UnverifiedRoute);
    }
    if src.channels != out.channels {
        return Inactive(FormatConverted);
    }
    match (precision, out.sample_format) {
        (Precision::LosslessInteger(n), SampleFormat::I16)
            if n == 16 && src.bit_depth == Some(16) =>
        {
            Active
        }
        (Precision::LosslessInteger(n), SampleFormat::I24Packed)
            if n == 24 && src.bit_depth == Some(24) =>
        {
            Active
        }
        (Precision::LosslessF32, SampleFormat::F32) if src.bit_depth == Some(32) => Active,
        _ => Inactive(FormatConverted),
    }
}
