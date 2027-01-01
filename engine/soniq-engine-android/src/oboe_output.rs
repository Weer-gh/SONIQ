//! Genuine Google Oboe stream (crate builds oboe-sys / Oboe for Android).
use crate::{err, render::Render, ErrCode, E};
use engine_api::ActiveSink;
use oboe::*;
use std::sync::atomic::Ordering;

struct MonoCb(Render);
struct StereoCb(Render);
macro_rules! callbacks {
    () => {
        fn on_error_before_close(&mut self, _: &mut dyn AudioOutputStreamSafe, _: Error) {
            self.0.shared.wanted.store(false, Ordering::Release);
        }
        fn on_error_after_close(&mut self, _: &mut dyn AudioOutputStreamSafe, _: Error) {
            self.0.shared.disconnected.store(true, Ordering::Release);
        }
    };
}
impl AudioOutputCallback for MonoCb {
    type FrameType = (f32, Mono);
    fn on_audio_ready(
        &mut self,
        _: &mut dyn AudioOutputStreamSafe,
        data: &mut [f32],
    ) -> DataCallbackResult {
        self.0.fill(data);
        DataCallbackResult::Continue
    }
    callbacks!();
}
impl AudioOutputCallback for StereoCb {
    type FrameType = (f32, Stereo);
    fn on_audio_ready(
        &mut self,
        _: &mut dyn AudioOutputStreamSafe,
        data: &mut [(f32, f32)],
    ) -> DataCallbackResult {
        // Avoid relying on Rust tuple layout. Stack scratch has a fixed upper bound.
        let mut scratch = [0f32; 512];
        for chunk in data.chunks_mut(256) {
            let samples = &mut scratch[..chunk.len() * 2];
            self.0.fill(samples);
            for (dst, src) in chunk.iter_mut().zip(samples.chunks_exact(2)) {
                *dst = (src[0], src[1]);
            }
        }
        DataCallbackResult::Continue
    }
    callbacks!();
}
pub(crate) struct OboeOut {
    raw: Raw,
    pub rate: u32,
    pub kind: ActiveSink,
}
enum Raw {
    Mono(AudioStreamAsync<OboeDirection, MonoCb>),
    Stereo(AudioStreamAsync<OboeDirection, StereoCb>),
}
type OboeDirection = oboe::Output;
impl OboeOut {
    pub fn open(render: Render, channels: usize, api: AudioApi) -> std::result::Result<Self, E> {
        let shared = render.shared.clone();
        let builder = AudioStreamBuilder::default()
            .set_output()
            .set_f32()
            .set_audio_api(api)
            .set_usage(Usage::Media)
            .set_content_type(ContentType::Music)
            .set_performance_mode(PerformanceMode::PowerSaving)
            .set_shared()
            .set_format_conversion_allowed(true);
        // Do not request the source rate. Open at the route's nominal rate and
        // use Rubato explicitly if it differs; never invent device capabilities.
        macro_rules! build {
            ($s:expr,$v:ident) => {{
                let mut s = $s
                    .open_stream()
                    .map_err(|e| err(ErrCode::SinkUnavailable, format!("Oboe open: {e:?}")))?;
                let rate = s.get_sample_rate();
                if rate <= 0 {
                    return Err(err(
                        ErrCode::SinkUnavailable,
                        "Invalid negotiated sample rate",
                    ));
                }
                let kind = match s.get_audio_api() {
                    AudioApi::AAudio => ActiveSink::OboeAAudio,
                    AudioApi::OpenSLES => ActiveSink::OboeOpenSLES,
                    _ => return Err(err(ErrCode::SinkUnavailable, "Unknown Oboe backend")),
                };
                shared.rate.store(rate as u32, Ordering::Release);
                s.request_start()
                    .map_err(|e| err(ErrCode::SinkUnavailable, format!("Oboe start: {e:?}")))?;
                Ok(Self {
                    raw: Raw::$v(s),
                    rate: rate as u32,
                    kind,
                })
            }};
        }
        match channels {
            1 => build!(builder.set_mono().set_callback(MonoCb(render)), Mono),
            2 => build!(builder.set_stereo().set_callback(StereoCb(render)), Stereo),
            _ => Err(err(
                ErrCode::UnsupportedFormat,
                "Oboe backend accepts mono or stereo",
            )),
        }
    }
    pub fn device_id(&self) -> Option<i32> {
        let id = match &self.raw {
            Raw::Mono(s) => s.get_device_id(),
            Raw::Stereo(s) => s.get_device_id(),
        };
        (id > 0).then_some(id)
    }
    pub fn xruns(&self) -> u64 {
        match &self.raw {
            Raw::Mono(s) => s.get_xrun_count(),
            Raw::Stereo(s) => s.get_xrun_count(),
        }
        .unwrap_or(0)
        .max(0) as u64
    }
}
