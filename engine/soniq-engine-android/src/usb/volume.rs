//! USB Audio Feature Unit volume (signed Q8 dB). No vendor/HID guesses.
//! All writable controls are explicitly advertised and every active control is
//! read back. The caller must silence/drain PCM before hardware writes.
use super::UsbError;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Access {
    Absent,
    ReadOnly,
    ReadWrite,
    Reserved,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Capability {
    Master,
    Channels,
}
impl Capability {
    pub fn label(self) -> &'static str {
        match self {
            Self::Master => "Master",
            Self::Channels => "Channels",
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Range {
    pub lo: i16,
    pub hi: i16,
    pub step: i16,
}
impl Range {
    pub fn valid(self) -> bool {
        self.lo <= self.hi && self.step >= 0
    }
    pub fn contains(self, value: i16) -> bool {
        let d = i32::from(value) - i32::from(self.lo);
        self.valid()
            && value != i16::MIN
            && d >= 0
            && value <= self.hi
            && (self.step == 0 || d % i32::from(self.step) == 0)
    }
    fn floor(self, target: i32) -> Option<i16> {
        if !self.valid() || target < i32::from(self.lo) {
            return None;
        }
        let lo = i32::from(self.lo);
        let step = i32::from(self.step).max(1);
        let q = (lo + (target.min(i32::from(self.hi)) - lo) / step * step) as i16;
        self.contains(q).then_some(q)
    }
}
/// A full Feature Unit descriptor has one control field for master, then one
/// for each channel. Missing/ambiguous controls are not invented.
pub(super) fn capability(access: &[Access], channels: u8) -> Option<Capability> {
    if channels == 0
        || access.len() != usize::from(channels) + 1
        || access.contains(&Access::Reserved)
    {
        return None;
    }
    if access[0] == Access::ReadWrite {
        Some(Capability::Master)
    } else if access[1..].iter().all(|&a| a == Access::ReadWrite) {
        Some(Capability::Channels)
    } else {
        None
    }
}
#[derive(Clone, Debug)]
pub(super) struct Control {
    pub access: Access,
    pub ranges: Vec<Range>,
}
/// Read-only and writable controls both participate in safety verification.
pub(super) trait Io {
    fn read(&mut self, channel: u8) -> Result<i16, UsbError>;
    fn write(&mut self, channel: u8, value: i16) -> Result<(), UsbError>;
}
fn read_all(io: &mut impl Io, controls: &[Control]) -> Result<Vec<i16>, UsbError> {
    controls
        .iter()
        .enumerate()
        .map(|(i, c)| match c.access {
            Access::Absent => Ok(0),
            Access::Reserved => Err(UsbError::InvalidVolume),
            _ => io.read(i as u8),
        })
        .collect()
}
fn max_positive_channel(levels: &[i16]) -> i32 {
    i32::from(levels[1..].iter().copied().max().unwrap_or(0).max(0))
}
/// Ignore additional negative attenuation when establishing an upper bound:
/// master and channel reports can mirror controls; don't count attenuation twice.
fn upper_gain(mode: Capability, levels: &[i16]) -> Option<i32> {
    if levels.len() < 2 || levels.contains(&i16::MIN) {
        return None;
    }
    match mode {
        Capability::Master => Some(i32::from(levels[0]) + max_positive_channel(levels)),
        Capability::Channels => {
            Some(i32::from(levels[0].max(0)) + i32::from(*levels[1..].iter().max()?))
        }
    }
}
fn writable(mode: Capability, channels: usize) -> impl Iterator<Item = usize> {
    let (a, b) = match mode {
        Capability::Master => (0, 1),
        Capability::Channels => (1, channels),
    };
    a..b
}
fn target_q(linear: f32) -> Result<i32, UsbError> {
    // Zero is true digital mute, not the lowest non-mute hardware step.
    if !linear.is_finite() || !(0.0..=1.0).contains(&linear) || linear == 0. {
        return Err(UsbError::InvalidVolume);
    }
    let q = (20.0 * f64::from(linear).log10() * 256.0).floor();
    if q <= f64::from(i16::MIN) {
        return Err(UsbError::InvalidVolume);
    }
    Ok(q as i32)
}
/// Build every target before the first write. Verify all real controls after
/// the entire transaction; partial writes or optimistic/ignored SET_CUR must
/// never authorize unity PCM. None of these operations restores DAC unity.
pub(super) fn set_verified(
    io: &mut impl Io,
    controls: &[Control],
    mode: Capability,
    linear: f32,
) -> Result<f32, UsbError> {
    let target = target_q(linear)?;
    let before = read_all(io, controls).map_err(|e| e.at("read Feature Unit before SET_CUR"))?;
    if before.len() < 2 {
        return Err(UsbError::InvalidVolume);
    }
    let extra = match mode {
        Capability::Master => max_positive_channel(&before),
        Capability::Channels => i32::from(before[0].max(0)),
    };
    let wanted = (target - extra).min(0);
    let writes: Vec<(usize, i16)> = writable(mode, controls.len())
        .map(|i| {
            controls[i]
                .ranges
                .iter()
                .filter_map(|r| r.floor(wanted))
                .max()
                .map(|q| (i, q))
                .ok_or(
                    UsbError::InvalidVolume
                        .at("requested attenuation is outside advertised volume range"),
                )
        })
        .collect::<Result<_, _>>()?;
    for (i, q) in writes {
        io.write(i as u8, q)
            .map_err(|e| e.at("SET_CUR Feature Unit volume"))?;
    }
    verify(io, controls, mode, linear)
}
pub(super) fn verify(
    io: &mut impl Io,
    controls: &[Control],
    mode: Capability,
    linear: f32,
) -> Result<f32, UsbError> {
    let target = target_q(linear)?;
    let after = read_all(io, controls).map_err(|e| e.at("read back Feature Unit volume"))?;
    let upper = upper_gain(mode, &after).ok_or(UsbError::InvalidVolume)?;
    if upper > target
        || writable(mode, controls.len())
            .any(|i| !controls[i].ranges.iter().any(|r| r.contains(after[i])))
    {
        return Err(UsbError::InvalidVolume
            .at("hardware readback exceeds requested gain or advertised range"));
    }
    Ok(upper as f32 / 256.0)
}
pub(super) fn observed(
    io: &mut impl Io,
    controls: &[Control],
    mode: Capability,
) -> Result<f32, UsbError> {
    let after = read_all(io, controls)?;
    upper_gain(mode, &after)
        .map(|q| q as f32 / 256.0)
        .ok_or(UsbError::InvalidVolume)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake {
        levels: Vec<i16>,
        writes: Vec<(u8, i16)>,
        ignore: Option<u8>,
        fail: Option<u8>,
    }
    impl Io for Fake {
        fn read(&mut self, ch: u8) -> Result<i16, UsbError> {
            Ok(self.levels[ch as usize])
        }
        fn write(&mut self, ch: u8, value: i16) -> Result<(), UsbError> {
            self.writes.push((ch, value));
            if self.fail == Some(ch) {
                return Err(UsbError::InvalidVolume);
            }
            if self.ignore != Some(ch) {
                self.levels[ch as usize] = value;
            }
            Ok(())
        }
    }
    fn c(access: Access) -> Control {
        Control {
            access,
            ranges: vec![Range {
                lo: -80 * 256,
                hi: 0,
                step: 256,
            }],
        }
    }
    fn fake(levels: Vec<i16>) -> Fake {
        Fake {
            levels,
            writes: vec![],
            ignore: None,
            fail: None,
        }
    }
    #[test]
    fn master_accounts_for_positive_channel_gain_and_does_not_count_negative_twice() {
        let controls = [
            c(Access::ReadWrite),
            c(Access::ReadOnly),
            c(Access::ReadOnly),
        ];
        let mut io = fake(vec![0, 6 * 256, -10 * 256]);
        let actual = set_verified(&mut io, &controls, Capability::Master, 0.0101).unwrap();
        assert_eq!(io.writes, vec![(0, -46 * 256)]);
        assert_eq!(actual, -40.0);
        io.levels[1] = -30 * 256;
        assert_eq!(
            verify(&mut io, &controls, Capability::Master, 0.0101).unwrap(),
            -46.0
        );
    }
    #[test]
    fn channel_only_must_verify_each_channel_and_partial_writes_fail() {
        let controls = [
            c(Access::Absent),
            c(Access::ReadWrite),
            c(Access::ReadWrite),
        ];
        let mut io = fake(vec![0, 0, 0]);
        assert_eq!(
            set_verified(&mut io, &controls, Capability::Channels, 0.016).unwrap(),
            -36.0
        );
        assert_eq!(io.writes, vec![(1, -36 * 256), (2, -36 * 256)]);
        let mut ignored = fake(vec![0, 0, 0]);
        ignored.ignore = Some(2);
        assert!(set_verified(&mut ignored, &controls, Capability::Channels, 0.016).is_err());
        let mut failed = fake(vec![0, 0, 0]);
        failed.fail = Some(2);
        assert!(set_verified(&mut failed, &controls, Capability::Channels, 0.016).is_err());
    }
    #[test]
    fn mute_impossible_range_and_unverified_channels_never_write_or_claim_success() {
        let mut controls = [c(Access::ReadWrite), c(Access::Absent), c(Access::Absent)];
        let mut io = fake(vec![0, 0, 0]);
        assert!(set_verified(&mut io, &controls, Capability::Master, 0.).is_err());
        controls[0].ranges[0].lo = -10 * 256;
        assert!(set_verified(&mut io, &controls, Capability::Master, 0.016).is_err());
        assert!(io.writes.is_empty());
        assert_eq!(
            capability(&[Access::Absent, Access::ReadWrite, Access::Absent], 2),
            None
        );
        assert_eq!(
            capability(&[Access::ReadWrite, Access::Reserved, Access::Absent], 2),
            None
        );
        assert_eq!(capability(&[Access::ReadWrite], 2), None);
    }
}
