use super::{
    volume::{self, Access},
    UsbError,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Range {
    pub lo: u32,
    pub hi: u32,
    pub step: u32,
}
impl Range {
    fn valid(self) -> bool {
        self.lo >= 1000 && self.lo <= self.hi && self.hi <= 1_536_000
    }
    fn contains(self, r: u32) -> bool {
        r >= self.lo && r <= self.hi && (self.step == 0 || (r - self.lo) % self.step == 0)
    }
    pub(super) fn candidates(self, source: u32) -> Vec<u32> {
        if !self.valid() {
            return vec![];
        }
        let step = self.step.max(1);
        let nearest = self.lo + ((source.clamp(self.lo, self.hi) - self.lo) / step) * step;
        let mut rates = vec![self.lo, self.hi, nearest, nearest.saturating_add(step)];
        rates.extend([
            8000, 11025, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400, 192000,
            352800, 384000, 705600, 768000,
        ]);
        if source > 0 {
            let multiple = self.lo.div_ceil(source).max(1);
            // Common rates and the first allowed multiple across a continuous range.
            rates.push(source.saturating_mul(multiple));
            if self.step != 0 {
                let mut m = multiple;
                while m <= self.hi / source && m <= 1536 {
                    let r = source * m;
                    if self.contains(r) {
                        rates.push(r);
                        break;
                    }
                    m += 1;
                }
            }
        }
        rates.retain(|&r| self.contains(r));
        rates.sort_unstable();
        rates.dedup();
        rates
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ep {
    pub address: u8,
    pub max_packet: usize,
    pub interval: u8,
    pub sync: u8,
}
#[derive(Clone, Debug)]
pub struct Alt {
    pub ac: u8,
    pub as_iface: u8,
    pub alt: u8,
    pub v2: bool,
    pub channels: u8,
    pub bits: u8,
    pub slot: u8,
    pub data: Ep,
    pub feedback: Option<Ep>,
    pub rate_control: bool,
    pub clock: Option<u8>,
    pub clock_writable: bool,
    pub clock_valid_readable: bool,
    pub feature: Option<u8>,
    pub(super) volume_controls: Vec<Access>,
    pub rates: Vec<Range>,
}
#[derive(Clone, Debug)]
pub struct UsbFormat {
    pub rate: u32,
    pub bits: u8,
    pub channels: u8,
    pub slot_bytes: u8,
    pub(crate) index: usize,
}
pub fn choose(
    alts: &[Alt],
    source: u32,
    channels: u16,
    bits: u16,
    high_speed: bool,
) -> Result<UsbFormat, UsbError> {
    if source == 0 || channels == 0 {
        return Err(UsbError::NoRate);
    }
    alts.iter()
        .enumerate()
        .filter(|(_, a)| u16::from(a.channels) == channels)
        .flat_map(|(i, a)| {
            a.rates
                .iter()
                .flat_map(move |r| r.candidates(source))
                .map(move |r| (i, a, r))
        })
        .filter(|(_, a, r)| fits(a, *r, high_speed))
        .min_by_key(|(_, a, r)| {
            (
                if *r == source {
                    0
                } else if *r % source == 0 {
                    1
                } else {
                    2
                },
                r.abs_diff(source),
                if bits == 0 || u16::from(a.bits) >= bits {
                    0
                } else {
                    1
                },
                u16::from(a.bits).abs_diff(bits),
            )
        })
        .map(|(index, a, rate)| UsbFormat {
            index,
            rate,
            bits: a.bits,
            channels: a.channels,
            slot_bytes: a.slot,
        })
        .ok_or(UsbError::NoRate)
}
pub(super) fn fits(a: &Alt, rate: u32, high_speed: bool) -> bool {
    let period = interval_us(a.data.interval, high_speed);
    (u64::from(rate) * u64::from(period)).div_ceil(1_000_000)
        * u64::from(a.channels)
        * u64::from(a.slot)
        <= a.data.max_packet as u64
}
pub fn interval_us(interval: u8, high_speed: bool) -> u32 {
    (if high_speed { 125 } else { 1000 }) << (interval.clamp(1, 16) - 1)
}
struct Feature {
    id: u8,
    source: u8,
    volume: Vec<Access>,
}
fn feature(d: &[u8], v2: bool) -> Option<Feature> {
    let (start, width) = if v2 {
        (5, 4)
    } else {
        (6, usize::from(*d.get(5)?))
    };
    if width == 0 || d.len() <= start + 1 || (d.len() - start - 1) % width != 0 {
        return None;
    }
    let volume: Vec<_> = d[start..d.len() - 1]
        .chunks_exact(width)
        .map(|f| {
            if v2 {
                match (f[0] >> 2) & 3 {
                    0 => Access::Absent,
                    1 => Access::ReadOnly,
                    3 => Access::ReadWrite,
                    _ => Access::Reserved,
                }
            } else if f[0] & 2 != 0 {
                Access::ReadWrite
            } else {
                Access::Absent
            }
        })
        .collect();
    if volume.len() > 33 {
        return None;
    }
    Some(Feature {
        id: *d.get(3)?,
        source: *d.get(4)?,
        volume,
    })
}
#[derive(Default)]
struct Ac {
    id: u8,
    v2: bool,
    streams: Vec<u8>,
    inputs: BTreeMap<u8, u8>,
    clocks: BTreeMap<u8, u8>,
    features: Vec<Feature>,
    outputs: Vec<u8>,
}
#[derive(Default)]
struct As {
    no: u8,
    alt: u8,
    v2: bool,
    term: u8,
    pcm: bool,
    ch: u8,
    slot: u8,
    bits: u8,
    rates: Vec<Range>,
    data: Option<Ep>,
    fb: Option<Ep>,
    rate_ctl: bool,
    last_data: bool,
    unsupported: bool,
    fb_addr: u8,
}
fn u24(d: &[u8]) -> u32 {
    u32::from(d[0]) | u32::from(d[1]) << 8 | u32::from(d[2]) << 16
}
pub fn parse(config: &[u8]) -> Result<Vec<Alt>, UsbError> {
    if config.len() < 9
        || config[0] != 9
        || config[1] != 2
        || usize::from(u16::from_le_bytes([config[2], config[3]])) != config.len()
    {
        return Err(UsbError::MalformedDescriptor);
    }
    let mut groups = Vec::<Ac>::new();
    let mut streams = Vec::<As>::new();
    let mut iads = Vec::<(u8, u8)>::new();
    let mut active = (false, false);
    let mut p = 0;
    while p < config.len() {
        let n = usize::from(config[p]);
        if n < 2 || p + n > config.len() {
            return Err(UsbError::MalformedDescriptor);
        }
        let d = &config[p..p + n];
        p += n;
        match d[1] {
            11 if n >= 8 && d[4] == 1 => iads.push((d[2], d[3])),
            4 => {
                if n < 9 {
                    return Err(UsbError::MalformedDescriptor);
                }
                active = (false, false);
                if d[5] != 1 || !matches!(d[7], 0 | 0x20) {
                    continue;
                }
                let v2 = d[7] == 0x20;
                if d[6] == 1 && d[3] == 0 {
                    groups.push(Ac {
                        id: d[2],
                        v2,
                        ..Ac::default()
                    });
                    active.0 = true;
                }
                if d[6] == 2 && d[3] > 0 {
                    streams.push(As {
                        no: d[2],
                        alt: d[3],
                        v2,
                        ..As::default()
                    });
                    active.1 = true;
                }
            }
            0x24 if active.0 && n >= 3 => {
                let g = groups.last_mut().ok_or(UsbError::MalformedDescriptor)?;
                match (d[2], g.v2) {
                    (1, false) if n >= 8 && n >= 8 + usize::from(d[7]) => {
                        g.streams.extend_from_slice(&d[8..8 + usize::from(d[7])])
                    }
                    (2, false) if n >= 12 && d[4..6] == [1, 1] => {
                        g.inputs.insert(d[3], 0);
                    }
                    (2, true) if n >= 17 && d[4..6] == [1, 1] => {
                        g.inputs.insert(d[3], d[7]);
                    }
                    (3, _) if n >= 9 && d[4..6] != [1, 1] => g.outputs.push(d[7]),
                    (6, _) => {
                        if let Some(unit) = feature(d, g.v2) {
                            g.features.push(unit)
                        }
                    }
                    (10, true) if n >= 8 => {
                        g.clocks.insert(d[3], d[5]);
                    }
                    _ => {}
                }
            }
            0x24 if active.1 && n >= 3 => {
                let s = streams.last_mut().ok_or(UsbError::MalformedDescriptor)?;
                match (d[2], s.v2) {
                    (1, false) if n >= 7 => {
                        s.term = d[3];
                        s.pcm = d[5..7] == [1, 0];
                    }
                    (1, true) if n >= 16 => {
                        s.term = d[3];
                        s.pcm = d[5] == 1 && d[6] & 1 != 0;
                        s.ch = d[10];
                    }
                    (2, false) if n >= 8 && d[3] == 1 => {
                        s.ch = d[4];
                        s.slot = d[5];
                        s.bits = d[6];
                        let count = usize::from(d[7]);
                        if count == 0 && n >= 14 {
                            s.rates.push(Range {
                                lo: u24(&d[8..11]),
                                hi: u24(&d[11..14]),
                                step: 0,
                            });
                        }
                        if count > 0 && n >= 8 + 3 * count {
                            for q in d[8..8 + 3 * count].chunks_exact(3) {
                                let lo = u24(q);
                                s.rates.push(Range {
                                    lo,
                                    hi: lo,
                                    step: 0,
                                });
                            }
                        }
                    }
                    (2, true) if n >= 6 && d[3] == 1 => {
                        s.slot = d[4];
                        s.bits = d[5];
                    }
                    _ => {}
                }
            }
            5 if active.1 && n >= 7 => {
                let s = streams.last_mut().ok_or(UsbError::MalformedDescriptor)?;
                s.last_data = false;
                if d[3] & 3 != 1 || !(1..=16).contains(&d[6]) {
                    s.unsupported = true;
                    continue;
                }
                let raw = u16::from_le_bytes([d[4], d[5]]);
                if raw & 0xe000 != 0
                    || raw & 0x1800 == 0x1800
                    || raw & 0x7ff == 0
                    || raw & 0x7ff > 1024
                {
                    s.unsupported = true;
                    continue;
                }
                let ep = Ep {
                    address: d[2],
                    interval: d[6],
                    max_packet: usize::from(raw & 0x7ff) * (1 + usize::from((raw >> 11) & 3)),
                    sync: (d[3] >> 2) & 3,
                };
                match (d[2] & 0x80, (d[3] >> 4) & 3) {
                    (0, 0) if s.data.is_none() => {
                        s.data = Some(ep);
                        s.last_data = true;
                        s.fb_addr = d.get(8).copied().unwrap_or(0);
                    }
                    (0x80, 1) if s.fb.is_none() => s.fb = Some(ep),
                    _ => s.unsupported = true,
                }
            }
            0x25 if active.1 && n >= 4 && d[2] == 1 => {
                let s = streams.last_mut().ok_or(UsbError::MalformedDescriptor)?;
                if s.last_data && !s.v2 {
                    s.rate_ctl = d[3] & 1 != 0;
                }
            }
            _ => {}
        }
    }
    let mut alts = vec![];
    for s in streams {
        let Some(data) = s.data else { continue };
        if !s.pcm
            || s.unsupported
            || s.ch == 0
            || s.ch > 32
            || !matches!((s.slot, s.bits), (2, 16) | (3, 24) | (4, 24) | (4, 32))
            || (s.fb_addr != 0 && s.fb.map(|e| e.address) != Some(s.fb_addr))
            || data.sync == 0
            || (data.sync == 1 && s.fb.is_none())
        {
            continue;
        }
        let matches: Vec<_> = groups
            .iter()
            .filter(|g| {
                g.v2 == s.v2
                    && g.inputs.contains_key(&s.term)
                    && (if s.v2 {
                        iads.iter().any(|&(first, count)| {
                            g.id == first
                                && s.no >= first
                                && u16::from(s.no) < u16::from(first) + u16::from(count)
                        }) || (iads.is_empty() && groups.len() == 1)
                    } else {
                        g.streams.contains(&s.no)
                    })
            })
            .collect();
        if matches.len() != 1 {
            continue;
        }
        let g = matches[0];
        let clock = if s.v2 {
            g.inputs
                .get(&s.term)
                .copied()
                .filter(|id| g.clocks.contains_key(id))
        } else {
            None
        };
        let controls = clock.and_then(|id| g.clocks.get(&id)).copied().unwrap_or(0);
        let writable = controls & 3 == 3;
        if s.v2 && !matches!(controls & 3, 1 | 3) {
            continue;
        }
        // Only a unique, direct streaming-terminal -> Feature Unit -> output
        // terminal path can prove the advertised controls affect this stream.
        let mut units = g
            .features
            .iter()
            .filter(|f| f.source == s.term && g.outputs.contains(&f.id));
        let unit = units.next().filter(|_| units.next().is_none());
        let feature = unit
            .filter(|f| volume::capability(&f.volume, s.ch).is_some())
            .map(|f| f.id);
        let volume_controls = unit.map(|f| f.volume.clone()).unwrap_or_default();
        let mut rates = s.rates;
        rates.retain(|r| r.valid());
        alts.push(Alt {
            ac: g.id,
            as_iface: s.no,
            alt: s.alt,
            v2: s.v2,
            channels: s.ch,
            bits: s.bits,
            slot: s.slot,
            data,
            feedback: s.fb,
            rate_control: s.rate_ctl,
            clock,
            clock_writable: writable,
            clock_valid_readable: controls & 4 != 0,
            feature,
            volume_controls,
            rates,
        });
    }
    if alts.is_empty() {
        Err(UsbError::Unsupported)
    } else {
        Ok(alts)
    }
}
pub fn clock_ranges(bytes: &[u8]) -> Result<Vec<Range>, UsbError> {
    if bytes.len() < 2 {
        return Err(UsbError::MalformedDescriptor);
    }
    let n = usize::from(u16::from_le_bytes([bytes[0], bytes[1]]));
    if n == 0 || n > 128 || bytes.len() != 2 + 12 * n {
        return Err(UsbError::MalformedDescriptor);
    }
    let mut r = vec![];
    for q in bytes[2..].chunks_exact(12) {
        let u = |i: usize| u32::from_le_bytes([q[i], q[i + 1], q[i + 2], q[i + 3]]);
        let range = Range {
            lo: u(0),
            hi: u(4),
            step: u(8),
        };
        if range.valid() {
            r.push(range);
        }
    }
    if r.is_empty() {
        Err(UsbError::NoRate)
    } else {
        Ok(r)
    }
}

/// Linux usbfs exposes its enumeration-time device + configuration descriptors
/// on the same permissioned fd. Never select an unconfirmed configuration.
pub(super) fn cached_configuration(raw: &[u8], active: i32) -> Option<Vec<u8>> {
    if raw.len() < 18 || raw[0] != 18 || raw[1] != 1 {
        return None;
    }
    let mut at = 18usize;
    for _ in 0..raw[17] {
        let h = raw.get(at..at.checked_add(9)?)?;
        let n = usize::from(u16::from_le_bytes([h[2], h[3]]));
        if h[0] != 9 || h[1] != 2 || n < 9 {
            return None;
        }
        let config = raw.get(at..at.checked_add(n)?)?;
        if i32::from(h[5]) == active {
            return Some(config.to_vec());
        }
        at += n;
    }
    None
}

/// A short descriptor inventory for unsupported devices (no serial or personal data).
pub(super) fn interface_inventory(config: &[u8]) -> String {
    let mut entries = Vec::new();
    let mut at = 0;
    while at + 2 <= config.len() && entries.len() < 24 {
        let n = config[at] as usize;
        if n < 2 || at + n > config.len() {
            break;
        }
        let d = &config[at..at + n];
        match d[1] {
            4 if n >= 9 => entries.push(format!(
                "if{} alt{} class={:02x}/{:02x}/{:02x} ep={}",
                d[2], d[3], d[5], d[6], d[7], d[4]
            )),
            5 if n >= 7 => entries.push(format!(
                "ep={:02x} attr={:02x} max={} interval={}",
                d[2],
                d[3],
                u16::from_le_bytes([d[4], d[5]]),
                d[6]
            )),
            _ => (),
        }
        at += n;
    }
    if entries.is_empty() {
        "no audio interface descriptors".into()
    } else {
        entries.join("; ")
    }
}
