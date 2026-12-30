# Worker-side sample-rate conversion

`Resampler::new(source_rate, device_rate, channels, quality)` allocates its conversion buffers once. `push_interleaved` accepts arbitrary whole-frame chunks and appends to the caller's output vector; a short chunk may not immediately produce audio. Only call it from the producer, never an output callback.

* Equal rates: sample-for-sample copy, **no** filter, multiplication or guard gain.
* Different rates: apply a −1 dB headroom guard, then bandlimited conversion with Rubato. Balanced uses a shorter sinc and linear interpolation; High uses a longer sinc and cubic interpolation. Both adapt filter length for decimation. A 1 dB guard reduces intersample-overshoot risk; it is not a mathematical guarantee for arbitrary waveforms.
* For contiguous, matching-format queued tracks, reuse one converter. `expected_output_frames()` returns the cumulative nearest-frame output position including lookahead; mark the song boundary there without flushing. On final EOF or a format change call `finish` (idempotent), append its final samples, and drain the output. On seek call `reset` instead to discard the old tail.

Run from `engine`: `cargo test --locked -p resampler`. The impulse check verifies alignment after Rubato's initial lookahead; the spectrum checks use synthesized test tones, not music recordings. Real DAC rate negotiation, battery usage and audible behavior require device tests.
