//! The only code shared with the real-time sink callbacks. No decoder, JVM,
//! OS calls, allocation, mutex, device management or destruction on this path.
use ring_buffer::Consumer;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::*},
    Arc,
};

#[derive(Default)]
pub(crate) struct Clock {
    pub wanted: AtomicBool,
    pub pause_epoch: AtomicU64,
    pub paused_epoch: AtomicU64,
    pub fading: AtomicBool,
    pub eof: AtomicBool,
    pub disconnected: AtomicBool,
    pub rendered: AtomicU64,
    pub modified_until: AtomicU64,
    pub force_attenuate: AtomicBool,
    pub shortages: AtomicU64,
    pub rate: AtomicU32,
    pub volume_bits: AtomicU32,
}
pub(crate) struct Render {
    reader: Consumer,
    pub shared: Arc<Clock>,
    channels: usize,
    gain: f32,
    level: f32,
    target_level: f32,
    ramp_left: u32,
}
impl Render {
    pub fn new(reader: Consumer, shared: Arc<Clock>, channels: usize) -> Self {
        shared.volume_bits.store(1f32.to_bits(), Release);
        Self {
            reader,
            shared,
            channels,
            gain: 0.,
            level: 1.,
            target_level: 1.,
            ramp_left: 0,
        }
    }
    pub fn fill(&mut self, out: &mut [f32]) -> usize {
        // Read the pause epoch before wanted. Seeing a new epoch guarantees
        // the worker's store of wanted=false is visible to this callback.
        let pause_epoch = self.shared.pause_epoch.load(Acquire);
        let want = self.shared.wanted.load(Acquire);
        let channels = self.channels;
        let rate = self.shared.rate.load(Relaxed).max(1000);
        let step = 100.0 / rate as f32; // 10 ms linear envelope
        let n = if want {
            out.len()
        } else {
            out.len().min((self.gain / step).ceil() as usize * channels)
        };
        let got = if n == 0 {
            0
        } else {
            self.reader.read(&mut out[..n])
        };
        out[got..].fill(0.);
        let shortage = want && got < n && !self.shared.eof.load(Acquire);
        if shortage {
            self.shared.shortages.fetch_add(1, Relaxed);
        }
        // Apply the control at the sink, after the decode-ahead ring. Adjusting
        // volume must not seek, discard audio or wait for seconds of queued PCM.
        let force_attenuate = self.shared.force_attenuate.swap(false, AcqRel);
        let target = f32::from_bits(self.shared.volume_bits.load(Acquire));
        if force_attenuate && target < self.level {
            // A hardware readback failed while playing. Do not retain unity
            // for a normal ramp when we need fail-safe digital attenuation.
            self.level = target;
            self.ramp_left = 0;
        } else if self.gain == 0. {
            // First audible sample starts at the selected gain, never ramps from unity.
            self.level = target;
            self.ramp_left = 0;
        } else if self.target_level != target {
            self.ramp_left = (rate / 200).max(1); // 5ms, independent of packet size
        }
        self.target_level = target;
        let adjusted = (want && self.gain < 1.)
            || (!want && self.gain > 0.)
            || self.level != 1.
            || self.ramp_left != 0;
        if adjusted {
            for frame in out[..n].chunks_mut(channels) {
                self.gain = if want {
                    (self.gain + step).min(1.)
                } else {
                    (self.gain - step).max(0.)
                };
                if self.ramp_left > 0 {
                    self.level += (target - self.level) / self.ramp_left as f32;
                    self.ramp_left -= 1;
                    if self.ramp_left == 0 {
                        self.level = target;
                    }
                }
                let gain = self.gain * self.level;
                for s in frame {
                    *s *= gain;
                }
            }
        }
        // Mark the last potentially modified media frame before publishing
        // rendered progress. USB may still have the altered callback in flight
        // even after an attack/ramp completed in the producer callback itself.
        let frames = (got / channels) as u64;
        if (adjusted && frames != 0) || shortage {
            self.shared
                .modified_until
                .store(self.shared.rendered.load(Relaxed) + frames, Release);
        }
        // Never advance media time for inserted silence, whether paused or starved.
        self.shared.rendered.fetch_add(frames, Release);
        self.shared.fading.store(
            (self.gain > 0. && self.gain < 1.) || self.ramp_left != 0,
            Release,
        );
        if !want && self.gain <= 0. {
            self.shared.paused_epoch.store(pause_epoch, Release);
        }
        got / channels
    }
}
