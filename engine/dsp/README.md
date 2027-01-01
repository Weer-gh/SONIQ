# Worker-side DSP

The decoder worker owns a `Processor`. Feed interleaved floats at the **source** rate and channel count before sample-rate conversion. `process` updates filter history and returns a per-block count of scalar samples that reached the limiter knee or digital full scale. It allocates nothing and takes no locks. Never construct filters or parse presets in a device callback.

1. Add the configured track/album gain (or fallback gain when that tag is missing) and user preamp. With peak protection on, cap that sum using the corresponding metadata peak.
2. Auto-preamp subtracts the highest positive response of the **combined** enabled filters. The search covers DC through Nyquist, includes the filter centres, and refines local peaks. The five RBJ filter types use double-precision coefficients and per-channel state. Out-of-band frequencies in a preset are designed just below Nyquist for low-rate sources.
3. Apply software gain (unity for system/hardware volume), then the optional soft limiter. Below −0.5 dBFS the limiter does not alter samples; above it the smooth curve approaches −0.1 dBFS.
4. With all stages off, zero total preamp and unity gain, no sample is written: signed zeros and the other original float bits survive. This is a property of the DSP path, **not** a bit-perfect claim about a device or system mixer.

`set_config` validates and prepares a replacement filter bank on the worker, then crossfades over 10 ms without resetting software volume. Rapid successive edits retain the latest queued transition. `reset` clears signal histories for seek. `applied_preamp_db` includes ReplayGain, user preamp and filter compensation; it does not include software volume or the resampler guard.

`preset::parse` / `export` exchange indexed EQ filters and the effective preamp as Equalizer APO text. Export materializes auto-headroom for the reference sample rate (48 kHz by default, configurable via `export_at_rate`). External players use the standard Preamp line; unmodified SONIQ exports can also restore the original automatic mode from an optional comment. Third-party presets and edited preamp values use explicit gain without a second automatic deduction. The text format is for EQ settings, not ReplayGain tags, the limiter or volume. Unsupported filters and invalid data produce a line-numbered error without changing the last good configuration.

Run from `engine`: `cargo test --locked -p dsp`.
