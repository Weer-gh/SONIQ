use decoder::TrackDecoder;
use std::{
    fs::File,
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}
fn pcm(name: &str) -> (TrackDecoder, Vec<f32>) {
    let mut d = TrackDecoder::open_path(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let mut all = vec![];
    while let Some(b) = d.next_block().unwrap_or_else(|e| panic!("{name}: {e:?}")) {
        assert!(!b.is_empty());
        all.extend_from_slice(b)
    }
    (d, all)
}
fn sample(i: usize, c: usize, bits: u32) -> f32 {
    let period = if c == 0 { 199i64 } else { 137 };
    let a = ((i as i64 * 2) % (2 * period) - period).abs();
    let quant = ((2 * a - period) * ((1i64 << (bits - 1)) - 1)).div_euclid(period * 3);
    quant as f32 / (1u32 << (bits - 1)) as f32
}
#[test]
fn lossless_left_right_all_bits() {
    for (rate, bits) in [(44100, 16), (48000, 24), (96000, 24)] {
        for ext in ["wav", "flac", "wv"] {
            if ext == "wv" && rate != 48000 {
                continue;
            }
            let name = if ext == "wv" {
                "lossless.wv".into()
            } else {
                format!("pcm{bits}-{rate}.{ext}")
            };
            let (d, x) = pcm(&name);
            assert_eq!(d.info().sample_rate, rate);
            assert_eq!(d.info().channels, 2); // FFmpeg writes this WavPack stream as 32-bit samples with eight zero low bits.
            assert_eq!(
                d.info().bit_depth,
                Some(if ext == "wv" { 32 } else { bits }),
                "{name}"
            );
            assert_eq!(x.len(), rate as usize / 5 * 2, "{name}");
            for (j, &s) in x.iter().enumerate() {
                assert_eq!(
                    s.to_bits(),
                    sample(j / 2, j % 2, bits).to_bits(),
                    "{name} sample {j}"
                )
            }
        }
    }
}
#[test]
fn replay_gain_container_tags() {
    let d = TrackDecoder::open_path(&fixture("pcm24-48000.flac")).unwrap();
    let rg = &d.info().replay_gain;
    assert_eq!(rg.track_gain_db, Some(-6.5));
    assert_eq!(rg.album_gain_db, Some(1.25));
    assert_eq!(rg.track_peak, Some(0.75));
    assert_eq!(rg.album_peak, Some(0.9));
    let d = TrackDecoder::open_path(&fixture("cbr.mp3")).unwrap();
    assert_eq!(d.info().replay_gain.track_gain_db, Some(-3.0));
    let d = TrackDecoder::open_path(&fixture("lossless.wv")).unwrap();
    assert_eq!(d.info().replay_gain.track_gain_db, Some(-4.25));
}
#[test]
fn lossy_codecs_have_correct_gapless_frame_count_and_signal() {
    for name in ["cbr.mp3", "vbr.mp3", "vorbis.ogg"] {
        let (d, x) = pcm(name);
        assert_eq!(d.info().sample_rate, 44100);
        assert_eq!(x.len(), 8820 * 2, "gapless {name}");
        let mut numerator = 0.;
        let mut energy = 0.;
        for (i, &v) in x.iter().enumerate() {
            let expect = sample(i / 2, i % 2, 16);
            assert!(v.is_finite());
            numerator += v * expect;
            energy += expect * expect
        }
        assert!(
            numerator / energy > 0.85,
            "{name}: poor signal correlation {}",
            numerator / energy
        );
    }
}
#[test]
fn seek_repositions_to_sample_even_inside_packet() {
    for name in ["pcm24-48000.flac", "pcm24-48000.wav", "lossless.wv"] {
        let mut d = TrackDecoder::open_path(&fixture(name)).unwrap();
        for ms in [50, 10, 199, 0] {
            d.seek_ms(ms).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let b = d.next_block().unwrap().unwrap();
            let i = ms as usize * 48;
            assert_eq!(b[0].to_bits(), sample(i, 0, 24).to_bits(), "{name}: {ms}ms");
        }
        d.seek_ms(10_000).unwrap();
        assert!(d.next_block().unwrap().is_none());
        d.seek_ms(0).unwrap();
        assert!(d.next_block().unwrap().is_some());
    }
}
#[cfg(unix)]
#[test]
fn fd_is_duplicated_and_subsection_is_bounded() {
    use std::os::fd::AsFd;
    let root = std::env::temp_dir().join(format!("soniq-fixture-window-{}", std::process::id()));
    let pcm = std::fs::read(fixture("pcm16-44100.wav")).unwrap();
    let mut f = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&root)
        .unwrap();
    std::fs::remove_file(root).unwrap();
    f.write_all(b"prefix!").unwrap();
    f.write_all(&pcm).unwrap();
    f.write_all(b"trailing").unwrap();
    f.seek(SeekFrom::Start(2)).unwrap();
    assert!(TrackDecoder::open_fd_range(f.as_fd(), 7, Some(u64::MAX), None).is_err());
    let mut d = TrackDecoder::open_fd_range(f.as_fd(), 7, Some(pcm.len() as u64), None).unwrap();
    assert_eq!(f.stream_position().unwrap(), 2);
    drop(f);
    d.seek_ms(100).unwrap();
    assert_eq!(d.next_block().unwrap().unwrap()[0], sample(4410, 0, 16));
}
#[test]
fn bad_file_gives_error() {
    assert!(TrackDecoder::open_path(&fixture("generate.py")).is_err());
    assert!(TrackDecoder::open_path(&fixture("missing")).is_err());
}
#[cfg(unix)]
#[test]
fn interrupted_mp3_recovers_to_end() {
    use std::os::fd::AsFd;
    // Simulate a missing middle frame from the fixed-rate recording. The next
    // valid sync restores playback, rather than crashing or discarding the track.
    let mut broken = std::fs::read(fixture("cbr.mp3")).unwrap();
    let (a, b) = (2173, 2591);
    assert_eq!(&broken[a..a + 2], &broken[b..b + 2]);
    broken[a..b].fill(0);
    let path = std::env::temp_dir().join(format!("soniq-cbr-missing-{}", std::process::id()));
    let mut f = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    std::fs::remove_file(path).unwrap();
    f.write_all(&broken).unwrap();
    let mut d = TrackDecoder::open_fd(f.as_fd(), Some("mp3")).unwrap();
    let mut n = 0;
    let mut tail = 0.;
    while let Some(chunk) = d.next_block().unwrap() {
        n += chunk.len();
        tail = chunk.iter().map(|v| v * v).sum::<f32>();
    }
    assert!(n > 4410 * 2 && n < 8820 * 2, "{n}");
    assert!(tail > 1.);
}
#[cfg(unix)]
#[test]
fn nonseekable_fd_streams_without_length() {
    use std::{
        io::Write,
        os::{fd::AsFd, unix::net::UnixStream},
    };
    let (reader, mut writer) = UnixStream::pair().unwrap();
    let writer = std::thread::spawn(move || {
        let bytes = std::fs::read(fixture("pcm16-44100.flac")).unwrap();
        writer.write_all(&bytes).unwrap()
    });
    let mut d = TrackDecoder::open_fd(reader.as_fd(), None).unwrap();
    drop(reader);
    let mut n = 0;
    while let Some(b) = d.next_block().unwrap() {
        n += b.len();
    }
    assert_eq!(n, 8820 * 2);
    assert!(d.info().bitrate_kbps.is_none());
    assert!(d.seek_ms(10).is_err());
    writer.join().unwrap();
}
#[test]
fn two_files_join_at_the_exact_reference_frame() {
    // Pre-open next and concatenate native PCM blocks, exactly as the worker
    // feeds an unchanged-format route. No priming zeros, repeated or lost frames.
    let mut a = TrackDecoder::open_path(&fixture("part-a.flac")).unwrap();
    let mut b = TrackDecoder::open_path(&fixture("part-b.flac")).unwrap();
    let (_, reference) = pcm("pcm16-44100.wav");
    let mut written = 0;
    for (decoder, end) in [(&mut a, 3713 * 2), (&mut b, reference.len())] {
        while let Some(block) = decoder.next_block().unwrap() {
            assert_eq!(block, &reference[written..written + block.len()]);
            written += block.len();
        }
        assert_eq!(written, end);
    }
}
