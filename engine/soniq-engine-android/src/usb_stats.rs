//! Published outside the audio/USB callbacks. Flight counters are per stream;
//! they are diagnostic observations, not proof of audible corruption.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub(crate) struct UsbDiagnostics {
    pub alt_setting: u8,
    pub endpoint: u8,
    pub bits: u8,
    pub slot_bytes: u8,
    pub interval_us: u32,
    pub queue_us: u64,
    pub packet_errors: u64,
    pub short_packets: u64,
    pub transfer_errors: u64,
    pub feedback_ok: u64,
    pub feedback_rejected: u64,
    pub feedback_min_hz: Option<u32>,
    pub feedback_max_hz: Option<u32>,
    pub scheduled_frames: u64,
    pub max_refill_gap_us: u64,
}

// Fixed four-packet URBs offered only 4ms of runway on high-speed altsettings
// serviced every 125us. Use the actual endpoint interval: about 4ms per URB,
// eight in flight, with a bound of 32 iso descriptors per submission.
pub(crate) const DATA_URBS: usize = 8;
pub(crate) fn packets_per_urb(period_us: u32) -> usize {
    4000_u32.div_ceil(period_us.max(1)).clamp(1, 32) as usize
}
#[test]
fn endpoint_time_not_packet_count_sets_usb_runway() {
    for period in [125_u32, 250, 500, 1000, 2000, 4000] {
        assert_eq!(packets_per_urb(period) * period as usize * DATA_URBS, 32000);
    }
    assert_eq!(packets_per_urb(8000), 1);
}
