# Native source decoding

The decoder runs on the producer thread, not in the audio callback. `open_fd_range`
immediately duplicates the descriptor, bounds all reads to the provider subsection
and uses independent positional reads on regular Unix files. Sequential providers
(pipes) are supported when the format can be streamed; seeking is not guaranteed.

Symphonia 0.6 provides FLAC, MP3, RIFF/WAV PCM and Ogg/Vorbis. WavPack is
registered as the separate pure-Rust `symphonia-codec-wavpack` reader+decoder.
Native lossless WavPack PCM is tested. Hybrid files **do not** automatically
load a separate correction (`.wvc`) file. Do not claim bit-perfect playback
from a WavPack extension, lossy source or unknown precision.

Gapless decoding respects the codec's trim metadata when present. Encoders
without gapless metadata do not tell us how much leading/trailing audio is
padding; we do not guess. Detection of a mid-track format change returns a typed
error rather than reinterpreting a previously negotiated buffer layout.
Container-average bitrate (kbps) is estimated only with known length and duration.

`cargo test --locked -p decoder -p ring-buffer` needs no FFmpeg, network
media or audio device once dependencies are available. All tiny recordings in
`tests/fixtures` are synthetic calibration signals, reproducible by running
`python3 tests/fixtures/generate.py` with FFmpeg (libmp3lame/libvorbis).
The test suite checks every decoded lossless PCM sample, exact adjacent-file
joins, encoder delay and padding with CBR/VBR MP3, representative Vorbis, APEv2/
ID3/VorbisComment gain/peak tags, seeking, damaged MP3 recovery and provider
ownership. Device routing and audible output need separate on-device tests.
