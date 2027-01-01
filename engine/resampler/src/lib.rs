//! Streaming, interleaved rate conversion on SONIQ's decoder worker. The sink
//! callback must never call this module. Keep one stream across same-format
//! gapless boundaries, finish only at EOF/format boundaries, reset on seek.
pub use engine_api::ResamplerQuality as Quality;
use engine_api::{EngineError, ErrorCode};
use rubato::{
    Resampler as Rubato, SincFixedIn, SincInterpolationParameters, SincInterpolationType,
    WindowFunction,
};

pub type ResampleError = EngineError;
/// -1 dBFS guard before conversion, never applied on equal-rate bypass.
pub const HEADROOM_LINEAR: f32 = 0.89125094;
struct Converter {
    inner: SincFixedIn<f32>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    pending: usize,
    block: usize,
}
pub struct Resampler {
    src: u32,
    dst: u32,
    channels: usize,
    converter: Option<Converter>,
    input_frames: u64,
    expected_frames: u64,
    output_frames: u64,
    finished: bool,
}
fn error(s: impl Into<String>) -> EngineError {
    EngineError::new(ErrorCode::Resample, s)
}
impl Resampler {
    pub fn new(
        src: u32,
        dst: u32,
        channels: usize,
        quality: Quality,
    ) -> Result<Self, ResampleError> {
        if !(8000..=768000).contains(&src)
            || !(8000..=768000).contains(&dst)
            || !(1..=32).contains(&channels)
        {
            return Err(error("Unsupported rate / channel count"));
        }
        let converter = if src == dst {
            None
        } else {
            let (base, oversampling_factor, interpolation, window, f_cutoff) = match quality {
                Quality::Balanced => (
                    96_usize,
                    96,
                    SincInterpolationType::Linear,
                    WindowFunction::BlackmanHarris,
                    0.93,
                ),
                Quality::High => (
                    256_usize,
                    256,
                    SincInterpolationType::Cubic,
                    WindowFunction::BlackmanHarris2,
                    0.95,
                ),
            };
            // More taps for steep decimation so the transition width relative
            // to the *lower* Nyquist remains useful for high-rate source files.
            let decimation = (src as usize).div_ceil(dst as usize);
            let sinc_len = (base * decimation.max(1)).min(4096);
            let block = 512.max((sinc_len + decimation + 8).next_power_of_two());
            let params = SincInterpolationParameters {
                sinc_len,
                f_cutoff,
                oversampling_factor,
                interpolation,
                window,
            };
            let inner = SincFixedIn::<f32>::new(
                f64::from(dst) / f64::from(src),
                1.,
                params,
                block,
                channels,
            )
            .map_err(|e| error(e.to_string()))?;
            let input = inner.input_buffer_allocate(true);
            let output = inner.output_buffer_allocate(true);
            Some(Converter {
                inner,
                input,
                output,
                pending: 0,
                block,
            })
        };
        Ok(Self {
            src,
            dst,
            channels,
            converter,
            input_frames: 0,
            expected_frames: 0,
            output_frames: 0,
            finished: false,
        })
    }
    pub fn active(&self) -> bool {
        self.converter.is_some()
    }
    /// Cumulative position in output frames for *all accepted* source audio,
    /// including the converter's pending lookahead. Use this at a same-format
    /// queue boundary without draining/resetting the filter.
    pub fn expected_output_frames(&self) -> u64 {
        self.expected_frames
    }
    pub fn headroom_db(&self) -> f32 {
        if self.active() {
            -1.
        } else {
            0.
        }
    }
    /// Add to `out` (it is not cleared); input blocks can have arbitrary frame counts.
    pub fn push_interleaved(
        &mut self,
        src: &[f32],
        out: &mut Vec<f32>,
    ) -> Result<(), ResampleError> {
        if self.finished {
            return Err(error("Stream finished; reset before adding samples"));
        }
        if !src.chunks_exact(self.channels).remainder().is_empty() {
            return Err(error("Incomplete interleaved frame"));
        }
        let accepted = self
            .input_frames
            .checked_add((src.len() / self.channels) as u64)
            .ok_or_else(|| error("Input frame counter overflow"))?;
        let target = (u128::from(accepted) * u128::from(self.dst) + u128::from(self.src / 2))
            / u128::from(self.src);
        self.expected_frames =
            u64::try_from(target).map_err(|_| error("Output frame count overflow"))?;
        self.input_frames = accepted;
        let Some(c) = &mut self.converter else {
            out.extend_from_slice(src);
            self.output_frames = self.input_frames;
            return Ok(());
        };
        for frame in src.chunks_exact(self.channels) {
            for (dst, sample) in c.input.iter_mut().zip(frame) {
                dst[c.pending] = if sample.is_finite() {
                    *sample * HEADROOM_LINEAR
                } else {
                    0.
                };
            }
            c.pending += 1;
            if c.pending == c.block {
                self.output_frames = self
                    .output_frames
                    .checked_add(c.block_into(out, u64::MAX)?)
                    .ok_or_else(|| error("Output counter overflow"))?;
            }
        }
        Ok(())
    }
    /// Flush filter lookahead by zero-padding; trim only after the actual last
    /// output frame. SincFixedIn withholds lookahead on its *first* block; it
    /// does not prepend output_delay() zero samples. Validate with impulse tests.
    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), ResampleError> {
        if self.finished {
            return Ok(());
        }
        if let Some(c) = &mut self.converter {
            let target = self.expected_frames;
            while self.output_frames < target {
                for channel in &mut c.input {
                    channel[c.pending..].fill(0.);
                }
                let n = c.block_into(out, target - self.output_frames)?;
                if n == 0 {
                    return Err(error("Rubato did not make progress during drain"));
                }
                self.output_frames += n;
            }
        }
        self.finished = true;
        Ok(())
    }
    /// Discard pre-seek history, lookahead and counters. No audio from the old
    /// timeline can appear in the new output.
    pub fn reset(&mut self) {
        self.input_frames = 0;
        self.expected_frames = 0;
        self.output_frames = 0;
        self.finished = false;
        if let Some(c) = &mut self.converter {
            c.pending = 0;
            c.inner.reset();
        }
    }
}
impl Converter {
    fn block_into(&mut self, out: &mut Vec<f32>, limit: u64) -> Result<u64, ResampleError> {
        let (_, n) = self
            .inner
            .process_into_buffer(&self.input, &mut self.output, None)
            .map_err(|e| error(e.to_string()))?;
        let n = n.min(usize::try_from(limit).unwrap_or(usize::MAX));
        self.pending = 0;
        out.reserve(n * self.output.len());
        for i in 0..n {
            for ch in &self.output {
                out.push(if ch[i].is_finite() { ch[i] } else { 0. });
            }
        }
        Ok(n as u64)
    }
}
