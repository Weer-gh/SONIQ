//! File I/O, packet decoding and buffer growth happen exclusively on the decode
//! worker. A block borrows this decoder until the next call; use the SPSC FIFO
//! to deliver it to a sink. No output processing (gain, resampling, clipping).
#![forbid(unsafe_code)]
mod source;
mod tags;
use engine_api::{EngineError, ErrorCode, Precision, ReplayGainTags, SourceFormat};
#[cfg(unix)]
use std::os::fd::BorrowedFd;
use std::{fs::File, path::Path, sync::OnceLock};
use symphonia::core::{
    codecs::{
        audio::{AudioDecoder, AudioDecoderOptions},
        registry::CodecRegistry,
    },
    errors::Error,
    formats::{
        probe::{Hint, Probe},
        FormatOptions, FormatReader, SeekMode, SeekTo, TrackType,
    },
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    units::{Time, TimeBase},
};
use symphonia_codec_wavpack::{WavPackDecoder, WavPackReader};
#[derive(Clone, Debug)]
pub struct TrackInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: usize,
    pub bit_depth: Option<u32>,
    pub precision: Precision,
    pub duration_ms: Option<u64>,
    pub bitrate_kbps: Option<u32>,
    pub replay_gain: ReplayGainTags,
}
impl TrackInfo {
    pub fn source_format(&self) -> SourceFormat {
        SourceFormat {
            codec: self.codec.clone(),
            sample_rate: self.sample_rate,
            channels: self.channels as u16,
            bit_depth: self.bit_depth.and_then(|b| u16::try_from(b).ok()),
            bitrate_kbps: self.bitrate_kbps,
        }
    }
}
pub struct TrackDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    id: u32,
    time_base: Option<TimeBase>,
    info: TrackInfo,
    samples: Vec<f32>,
    skip: usize,
    primed: bool,
    ended: bool,
    target: Option<i64>,
    pub damaged_packets: u64,
}
const MAX_PACKET_SAMPLES: usize = 16 * 1024 * 1024;
fn precision(id: symphonia::core::codecs::audio::AudioCodecId, bits: Option<u32>) -> Precision {
    use symphonia::core::codecs::audio::well_known::*;
    match id {
        CODEC_ID_PCM_F32LE | CODEC_ID_PCM_F32BE => Precision::LosslessF32,
        CODEC_ID_FLAC | CODEC_ID_PCM_S24LE | CODEC_ID_PCM_S24BE | CODEC_ID_PCM_S16LE
        | CODEC_ID_PCM_S16BE | CODEC_ID_PCM_S32LE | CODEC_ID_PCM_S32BE | CODEC_ID_PCM_U8 => bits
            .and_then(|v| u16::try_from(v).ok())
            .map(Precision::LosslessInteger)
            .unwrap_or(Precision::LossyOrUnknown),
        // A WavPack .wv can be hybrid/lossy without its .wvc sidecar. Do not infer identity.
        _ => Precision::LossyOrUnknown,
    }
}
fn error(e: Error) -> EngineError {
    let code = match &e {
        Error::IoError(_) => ErrorCode::Io,
        Error::Unsupported(_) => ErrorCode::UnsupportedFormat,
        Error::SeekError(_) => ErrorCode::InvalidArgument,
        _ => ErrorCode::Decode,
    };
    EngineError::new(code, e.to_string())
}
fn io_error(e: std::io::Error) -> EngineError {
    EngineError::new(ErrorCode::Io, e.to_string())
}
fn registries() -> &'static (Probe, CodecRegistry) {
    static REG: OnceLock<(Probe, CodecRegistry)> = OnceLock::new();
    REG.get_or_init(|| {
        let mut p = Probe::default();
        symphonia::default::register_enabled_formats(&mut p);
        p.register_format::<WavPackReader<'_>>();
        let mut c = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut c);
        c.register_audio_decoder::<WavPackDecoder>();
        (p, c)
    })
}
impl TrackDecoder {
    pub fn open_path(path: &Path) -> Result<Self, EngineError> {
        Self::from_file(
            File::open(path).map_err(io_error)?,
            0,
            None,
            path.extension().and_then(|v| v.to_str()),
        )
    }
    #[cfg(unix)]
    pub fn open_fd(fd: BorrowedFd<'_>, extension: Option<&str>) -> Result<Self, EngineError> {
        Self::open_fd_range(fd, 0, None, extension)
    }
    #[cfg(unix)]
    pub fn open_fd_range(
        fd: BorrowedFd<'_>,
        offset: u64,
        length: Option<u64>,
        extension: Option<&str>,
    ) -> Result<Self, EngineError> {
        Self::from_file(
            File::from(fd.try_clone_to_owned().map_err(io_error)?),
            offset,
            length,
            extension,
        )
    }
    fn from_file(
        file: File,
        offset: u64,
        length: Option<u64>,
        extension: Option<&str>,
    ) -> Result<Self, EngineError> {
        let source = source::Window::new(file, offset, length).map_err(io_error)?;
        let len = source.byte_len();
        let mss = MediaSourceStream::new(Box::new(source), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = extension {
            hint.with_extension(ext);
        }
        let (probe, codecs) = registries();
        let format = probe
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default()
                    .limit_tag_bytes(symphonia::core::common::Limit::Maximum(256 * 1024))
                    .limit_visual_bytes(symphonia::core::common::Limit::Maximum(0)),
            )
            .map_err(error)?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| EngineError::new(ErrorCode::UnsupportedFormat, "no audio track"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| EngineError::new(ErrorCode::UnsupportedFormat, "missing audio codec"))?;
        let declared_channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(1);
        if declared_channels == 0
            || declared_channels > 64
            || params
                .max_frames_per_packet
                .is_some_and(|n| n > (MAX_PACKET_SAMPLES / declared_channels) as u64)
        {
            return Err(EngineError::new(
                ErrorCode::Decode,
                "oversized declared audio packet",
            ));
        }
        let decoder = codecs
            .make_audio_decoder(params, &AudioDecoderOptions::default().gapless(true))
            .map_err(error)?;
        let id = track.id;
        let time_base = track.time_base;
        let nframes = track.num_frames;
        let duration_ms = track
            .duration
            .and_then(|d| time_base?.calc_duration(d))
            .and_then(|t| u64::try_from(t.as_millis()).ok());
        let mut me = Self {
            info: TrackInfo {
                codec: decoder.codec_info().short_name.to_owned(),
                sample_rate: params.sample_rate.unwrap_or(0),
                channels: params.channels.as_ref().map(|c| c.count()).unwrap_or(0),
                bit_depth: params.bits_per_sample,
                precision: precision(params.codec, params.bits_per_sample),
                duration_ms,
                bitrate_kbps: None,
                replay_gain: Default::default(),
            },
            format,
            decoder,
            id,
            time_base,
            samples: Vec::new(),
            skip: 0,
            primed: false,
            ended: false,
            target: None,
            damaged_packets: 0,
        };
        me.update_metadata(true);
        // Learn the actual decoded rate/layout even for streams with sparse headers.
        me.primed = me.decode_one()?;
        if !me.primed && (me.info.sample_rate == 0 || me.info.channels == 0) {
            return Err(EngineError::new(
                ErrorCode::Decode,
                "empty stream without format",
            ));
        }
        if me.info.duration_ms.is_none() {
            me.info.duration_ms =
                nframes.and_then(|n| n.checked_mul(1000)?.checked_div(me.info.sample_rate as u64))
        }
        // Container-average bitrate; omit when a live source has no length/duration.
        me.info.bitrate_kbps = len
            .and_then(|n| n.checked_mul(8)?.checked_div(me.info.duration_ms?))
            .and_then(|n| u32::try_from(n).ok());
        Ok(me)
    }
    pub fn info(&self) -> &TrackInfo {
        &self.info
    }
    fn update_metadata(&mut self, force: bool) {
        let mut m = self.format.metadata();
        if !force && m.is_latest() {
            return;
        }
        loop {
            if let Some(rev) = m.current() {
                tags::collect(&mut self.info.replay_gain, &rev.media.tags);
                for part in &rev.per_track {
                    if part.track_id == self.id as u64 {
                        tags::collect(&mut self.info.replay_gain, &part.metadata.tags)
                    }
                }
            }
            if m.pop().is_none() {
                break;
            }
        }
    }
    fn decode_one(&mut self) -> Result<bool, EngineError> {
        if self.ended {
            return Ok(false);
        }
        let mut errors = 0;
        loop {
            let result = self.format.next_packet();
            let packet = match result {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.ended = true;
                    return Ok(false);
                }
                Err(Error::DecodeError(_)) if errors < 32 => {
                    errors += 1;
                    self.damaged_packets = self.damaged_packets.saturating_add(1);
                    continue;
                }
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.damaged_packets = self.damaged_packets.saturating_add(1);
                    self.ended = true;
                    return Ok(false);
                }
                Err(e) => return Err(error(e)),
            };
            if packet.track_id != self.id {
                continue;
            }
            self.update_metadata(false);
            if packet.data.len() > 32 * 1024 * 1024 {
                return Err(EngineError::new(
                    ErrorCode::Decode,
                    "oversized encoded packet",
                ));
            }
            let buf = match self.decoder.decode(&packet) {
                Ok(b) => b,
                Err(Error::DecodeError(_)) if errors < 32 => {
                    errors += 1;
                    self.damaged_packets = self.damaged_packets.saturating_add(1);
                    continue;
                }
                Err(Error::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof && errors < 32 =>
                {
                    errors += 1;
                    self.damaged_packets = self.damaged_packets.saturating_add(1);
                    continue;
                }
                Err(e) => return Err(error(e)),
            };
            let rate = buf.spec().rate();
            let channels = buf.spec().channels().count();
            let n = buf.samples_interleaved();
            if rate == 0 || channels == 0 || channels > 64 || n > MAX_PACKET_SAMPLES {
                return Err(EngineError::new(
                    ErrorCode::Decode,
                    "invalid packet format or size",
                ));
            }
            if n == 0 {
                continue;
            }
            if self.info.sample_rate != 0 && self.info.sample_rate != rate
                || self.info.channels != 0 && self.info.channels != channels
            {
                return Err(EngineError::new(
                    ErrorCode::UnsupportedFormat,
                    "format changed inside the track",
                ));
            }
            self.info.sample_rate = rate;
            self.info.channels = channels;
            let skip = if let Some(target) = self.target {
                let tb = self
                    .time_base
                    .ok_or_else(|| EngineError::new(ErrorCode::Decode, "missing seek time base"))?;
                let ticks = (target as i128 - packet.pts.get().max(0) as i128).max(0);
                let frames =
                    ticks * (tb.numer.get() as i128) * (rate as i128) / (tb.denom.get() as i128);
                if frames >= (n / channels) as i128 {
                    continue;
                }
                self.target = None;
                frames as usize * channels
            } else {
                0
            };
            self.samples
                .try_reserve(n.saturating_sub(self.samples.len()))
                .map_err(|_| EngineError::new(ErrorCode::Decode, "insufficient PCM memory"))?;
            self.samples.resize(n, 0.0);
            buf.copy_to_slice_interleaved(&mut self.samples);
            self.skip = skip;
            return Ok(true);
        }
    }
    pub fn next_block(&mut self) -> Result<Option<&[f32]>, EngineError> {
        if self.primed {
            self.primed = false
        } else if !self.decode_one()? {
            return Ok(None);
        }
        Ok(Some(&self.samples[self.skip..]))
    }
    pub fn seek_ms(&mut self, position_ms: u64) -> Result<(), EngineError> {
        let limit = self.info.duration_ms;
        if let Some(duration) = limit {
            if position_ms > duration || position_ms == duration && duration > 0 {
                self.primed = false;
                self.ended = true;
                self.target = None;
                return Ok(());
            }
        }
        let seek = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: Time::from_millis_u64(position_ms),
                    track_id: Some(self.id),
                },
            )
            .map_err(error)?;
        self.decoder.reset();
        self.primed = false;
        self.ended = false;
        self.target = Some(seek.required_ts.get());
        Ok(())
    }
}
