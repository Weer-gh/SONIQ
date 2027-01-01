use engine_api::ReplayGainTags;
use symphonia::core::meta::{RawValue, StandardTag, Tag};
pub fn apply(tags: &mut ReplayGainTags, key: &str, text: &str) {
    let (dst, peak) = if key.eq_ignore_ascii_case("REPLAYGAIN_TRACK_GAIN") {
        (&mut tags.track_gain_db, false)
    } else if key.eq_ignore_ascii_case("REPLAYGAIN_ALBUM_GAIN") {
        (&mut tags.album_gain_db, false)
    } else if key.eq_ignore_ascii_case("REPLAYGAIN_TRACK_PEAK") {
        (&mut tags.track_peak, true)
    } else if key.eq_ignore_ascii_case("REPLAYGAIN_ALBUM_PEAK") {
        (&mut tags.album_peak, true)
    } else {
        return;
    };
    let text = text.trim();
    let number = if text
        .as_bytes()
        .last_chunk::<2>()
        .is_some_and(|s| s.eq_ignore_ascii_case(b"db"))
    {
        text.get(..text.len() - 2).unwrap_or("").trim_end()
    } else {
        text
    };
    if let Ok(n) = number.parse::<f32>() {
        if n.is_finite() && (!peak || n >= 0.) {
            *dst = Some(n)
        }
    }
}
pub fn collect(tags: &mut ReplayGainTags, entries: &[Tag]) {
    for tag in entries {
        use StandardTag::*;
        match &tag.std {
            Some(ReplayGainTrackGain(v)) => apply(tags, "REPLAYGAIN_TRACK_GAIN", v),
            Some(ReplayGainAlbumGain(v)) => apply(tags, "REPLAYGAIN_ALBUM_GAIN", v),
            Some(ReplayGainTrackPeak(v)) => apply(tags, "REPLAYGAIN_TRACK_PEAK", v),
            Some(ReplayGainAlbumPeak(v)) => apply(tags, "REPLAYGAIN_ALBUM_PEAK", v),
            _ => {
                if let RawValue::String(v) = &tag.raw.value {
                    apply(tags, &tag.raw.key, v)
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variants() {
        let mut t = ReplayGainTags::default();
        apply(&mut t, "rEpLaYgAiN_Track_Gain", " -7.25 Db ");
        apply(&mut t, "REPLAYGAIN_ALBUM_PEAK", "1.02");
        apply(&mut t, "REPLAYGAIN_TRACK_GAIN", "NaN");
        apply(&mut t, "REPLAYGAIN_TRACK_PEAK", "-4");
        assert_eq!(t.track_gain_db, Some(-7.25));
        assert_eq!(t.album_peak, Some(1.02));
        assert_eq!(t.track_peak, None);
    }
}
