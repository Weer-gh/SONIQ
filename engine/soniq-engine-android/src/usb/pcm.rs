// Fixed-point phase accumulator retains fractional sample frames across packets.
pub(crate) struct PacketClock {
    phase: u64,
    increment: u64,
    nominal: u64,
    period: u32,
    high_speed: bool,
}
impl PacketClock {
    pub fn new(rate: u32, period: u32, high_speed: bool) -> Self {
        let nominal =
            ((u128::from(rate) * u128::from(period) * (1u128 << 32) + 500_000) / 1_000_000) as u64;
        Self {
            phase: 1 << 31,
            increment: nominal,
            nominal,
            period,
            high_speed,
        }
    }
    pub fn feedback(&mut self, data: &[u8]) -> bool {
        let (raw, bits) = match data {
            [a, b, c] if !self.high_speed => (u32::from_le_bytes([*a, *b, *c, 0]), 14),
            [a, b, c, d] => (u32::from_le_bytes([*a, *b, *c, *d]), 16),
            _ => return false,
        };
        let base = if self.high_speed { 125 } else { 1000 };
        let q = (u128::from(raw) << (32 - bits)) * u128::from(self.period / base);
        if q > u128::from(u64::MAX) {
            return false;
        }
        let q = q as u64;
        if q.abs_diff(self.nominal) > self.nominal / 50 {
            return false;
        }
        self.increment = q;
        true
    }
    pub fn feedback_hz(&self) -> u32 {
        let hz = (u128::from(self.increment) * 1_000_000) / u128::from(self.period.max(1));
        ((hz + (1 << 31)) >> 32) as u32
    }
    pub fn frames(&mut self) -> usize {
        let next = self.phase + self.increment;
        self.phase = next & 0xffff_ffff;
        (next >> 32) as usize
    }
}
pub fn pack(src: &[f32], dst: &mut [u8], bits: u8, slot: u8) -> bool {
    if !matches!((bits, slot), (16, 2) | (24, 3) | (24, 4) | (32, 4)) {
        return false;
    }
    let n = usize::from(slot);
    let shift = 8 * slot - bits;
    if src.len().checked_mul(n) != Some(dst.len()) {
        return false;
    }
    for (&s, out) in src.iter().zip(dst.chunks_exact_mut(n)) {
        let x = if s.is_finite() {
            f64::from(s).clamp(-1., 1.)
        } else {
            0.
        };
        let scale = (1_i64 << (bits - 1)) as f64;
        let q = (x * scale).round().clamp(-scale, scale - 1.) as i32;
        out.copy_from_slice(&(q << shift).to_le_bytes()[..n]);
    }
    true
}
