//! Text interchange for Equalizer APO/AutoEQ parametric presets. Keep the
//! imported explicit preamp, without adding a second auto-compensation pass.
use super::{DspConfig, DspError, FilterKind, PeqBand, MAX_BANDS};
use engine_api::{EngineError, ErrorCode};
use std::fmt::Write as _;
fn err(line: usize, detail: &str) -> DspError {
    EngineError::new(
        ErrorCode::InvalidArgument,
        format!("APO line {line}: {detail}"),
    )
}
fn number(s: &str, n: usize) -> Result<f32, DspError> {
    s.parse::<f32>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| err(n, "expected a finite number"))
}
fn flat() -> PeqBand {
    PeqBand {
        enabled: false,
        kind: FilterKind::Peak,
        freq_hz: 1000.,
        gain_db: 0.,
        q: 0.707,
    }
}
pub fn parse(input: &str) -> Result<DspConfig, DspError> {
    if input.len() > 64 * 1024 {
        return Err(err(0, "preset is too large"));
    }
    let mut cfg = DspConfig {
        peq_enabled: true,
        auto_preamp: false,
        ..DspConfig::default()
    };
    let mut seen = [false; MAX_BANDS];
    let mut any = false;
    let mut preamp = false;
    let mut original_auto = None;
    for (k, line) in input.trim_start_matches('\u{feff}').lines().enumerate() {
        let n = k + 1;
        // A comment understood by SONIQ only. Never let a stale comment
        // override a standard Preamp line edited in another application.
        if let Some(meta) = line.trim().strip_prefix("# SONIQ-AUTO v1 ") {
            let mut fields = meta.split_whitespace();
            original_auto = fields
                .next()
                .and_then(|v| v.parse::<u32>().ok())
                .zip(fields.next().and_then(|v| v.parse::<f32>().ok()))
                .filter(|(rate, db)| {
                    (8000..=768000).contains(rate)
                        && (-60.0..=60.0).contains(db)
                        && fields.next().is_none()
                });
        }
        let s = line.split('#').next().unwrap_or("").trim();
        if s.is_empty() {
            continue;
        }
        let (key, body) = s.split_once(':').ok_or_else(|| err(n, "missing colon"))?;
        let key: Vec<_> = key.split_whitespace().collect();
        let body: Vec<_> = body.split_whitespace().collect();
        if key.len() == 1 && key[0].eq_ignore_ascii_case("preamp") {
            if preamp || body.len() != 2 || !body[1].eq_ignore_ascii_case("db") {
                return Err(err(n, "expected Preamp: value dB"));
            }
            cfg.preamp_db = number(body[0], n)?;
            preamp = true;
            any = true;
            continue;
        }
        if key.len() != 2 || !key[0].eq_ignore_ascii_case("filter") {
            return Err(err(n, "expected Filter N"));
        }
        let idx = key[1]
            .parse::<usize>()
            .ok()
            .filter(|v| (1..=MAX_BANDS).contains(v))
            .ok_or_else(|| err(n, "band index outside 1..10"))?
            - 1;
        if seen[idx] {
            return Err(err(n, "duplicate band index"));
        }
        if body.len() < 2 {
            return Err(err(n, "expected ON/OFF and a filter kind"));
        }
        let enabled = match body[0].to_ascii_uppercase().as_str() {
            "ON" => true,
            "OFF" => false,
            _ => return Err(err(n, "band must be ON or OFF")),
        };
        if !enabled && body.len() == 2 && body[1].eq_ignore_ascii_case("none") {
            if cfg.bands.len() <= idx {
                cfg.bands.resize(idx + 1, flat());
            }
            cfg.bands[idx] = flat();
            seen[idx] = true;
            any = true;
            continue;
        }
        let kind = match body[1].to_ascii_uppercase().as_str() {
            "PK" | "PEQ" => FilterKind::Peak,
            "LS" | "LSC" | "LSQ" => FilterKind::LowShelf,
            "HS" | "HSC" | "HSQ" => FilterKind::HighShelf,
            "LP" | "LPQ" => FilterKind::LowPass,
            "HP" | "HPQ" => FilterKind::HighPass,
            _ => return Err(err(n, "unsupported filter kind")),
        };
        let mut i = 2;
        let (mut fc, mut gain, mut q) = (None, None, None);
        while let Some(&v) = body.get(i) {
            let val = body
                .get(i + 1)
                .ok_or_else(|| err(n, "missing parameter value"))?;
            match v.to_ascii_uppercase().as_str() {
                "FC" if fc.is_none()
                    && body
                        .get(i + 2)
                        .is_some_and(|s| s.eq_ignore_ascii_case("hz")) =>
                {
                    fc = Some(number(val, n)?);
                    i += 3;
                }
                "GAIN"
                    if gain.is_none()
                        && body
                            .get(i + 2)
                            .is_some_and(|s| s.eq_ignore_ascii_case("db")) =>
                {
                    gain = Some(number(val, n)?);
                    i += 3;
                }
                "Q" if q.is_none() => {
                    q = Some(number(val, n)?);
                    i += 2;
                }
                _ => return Err(err(n, "unknown/duplicate parameter or invalid unit")),
            }
        }
        let g = match kind {
            FilterKind::Peak | FilterKind::LowShelf | FilterKind::HighShelf => {
                gain.ok_or_else(|| err(n, "missing gain"))?
            }
            _ => gain.unwrap_or(0.),
        };
        let b = PeqBand {
            enabled,
            kind,
            freq_hz: fc.ok_or_else(|| err(n, "missing Fc"))?,
            gain_db: g,
            q: q.unwrap_or(0.70710677),
        };
        if !(20. ..=20000.).contains(&b.freq_hz)
            || !(-18. ..=18.).contains(&b.gain_db)
            || !(0.1..=18.).contains(&b.q)
        {
            return Err(err(n, "band parameter is outside the supported range"));
        }
        if cfg.bands.len() <= idx {
            cfg.bands.resize(idx + 1, flat());
        }
        cfg.bands[idx] = b;
        seen[idx] = true;
        any = true;
    }
    if !any {
        return Err(err(0, "empty preset"));
    }
    if preamp {
        if let Some((rate, user_db)) = original_auto {
            let exported = cfg.preamp_db;
            let mut original = cfg.clone();
            original.preamp_db = user_db;
            original.auto_preamp = true;
            if (eq_preamp(&original, rate)? - exported).abs() <= 0.0001 {
                cfg = original;
            }
        }
    }
    cfg.validate()?;
    Ok(cfg)
}
fn eq_preamp(cfg: &DspConfig, rate: u32) -> Result<f32, DspError> {
    // APO represents EQ, not track-dependent ReplayGain / limiter settings.
    let mut only_eq = cfg.clone();
    only_eq.peq_enabled = true;
    only_eq.replay_gain = super::ReplayGainMode::Off;
    Ok(super::Bank::build(rate, &only_eq, Default::default())?.gain_db)
}
pub fn export(cfg: &DspConfig) -> Result<String, DspError> {
    export_at_rate(cfg, 48_000)
}
/// Materialize the effective EQ preamp for external players that have no
/// automatic headroom stage. The SONIQ-only comment allows native round trips.
pub fn export_at_rate(cfg: &DspConfig, rate: u32) -> Result<String, DspError> {
    cfg.validate()?;
    if !(8000..=768000).contains(&rate) {
        return Err(err(0, "unsupported reference sample rate"));
    }
    let mut out = String::new();
    if cfg.auto_preamp && cfg.bands.iter().any(|b| b.enabled) {
        let effective = eq_preamp(cfg, rate)?;
        writeln!(
            out,
            "Preamp: {effective} dB\n# SONIQ-AUTO v1 {rate} {}",
            cfg.preamp_db
        )
        .map_err(|_| err(0, "formatting failed"))?;
    } else {
        writeln!(out, "Preamp: {} dB", cfg.preamp_db).map_err(|_| err(0, "formatting failed"))?;
    }
    for (i, b) in cfg.bands.iter().enumerate() {
        let kind = match b.kind {
            FilterKind::Peak => "PK",
            FilterKind::LowShelf => "LSC",
            FilterKind::HighShelf => "HSC",
            FilterKind::LowPass => "LPQ",
            FilterKind::HighPass => "HPQ",
        };
        let on = if b.enabled { "ON" } else { "OFF" };
        write!(out, "Filter {}: {on} {kind} Fc {} Hz", i + 1, b.freq_hz)
            .map_err(|_| err(0, "formatting failed"))?;
        if !matches!(b.kind, FilterKind::LowPass | FilterKind::HighPass) {
            write!(out, " Gain {} dB", b.gain_db).map_err(|_| err(0, "formatting failed"))?;
        }
        writeln!(out, " Q {}", b.q).map_err(|_| err(0, "formatting failed"))?;
    }
    Ok(out)
}
