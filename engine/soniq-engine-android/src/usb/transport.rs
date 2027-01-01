//! libusb 1.0 asynchronous transport for explicitly authorised Android USB descriptors.
//! The libusb completion callback only publishes an atomic flag. One event thread
//! owns all slot buffers and refills/re-submits them. Shutdown drains every queued
//! cancellation before releasing either the transfer, interface, context, or fd.
use super::{
    descriptor::{self, Alt, Range, UsbFormat},
    pcm::{self, PacketClock},
    volume::{self, Capability, Control},
    UsbError,
};
use crate::usb_stats::{packets_per_urb, UsbDiagnostics, DATA_URBS};
use libusb1_sys as lu;
use lu::constants::*;
use std::{
    ffi::c_void,
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::fd::{AsRawFd, BorrowedFd, OwnedFd},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering},
        Arc, OnceLock,
    },
    thread,
};

type Result<T> = std::result::Result<T, UsbError>;
fn checked(code: i32) -> Result<i32> {
    match code {
        c if c >= 0 => Ok(c),
        LIBUSB_ERROR_ACCESS => Err(UsbError::Permission),
        LIBUSB_ERROR_NO_DEVICE => Err(UsbError::Disconnected),
        c => Err(UsbError::Transport(c)),
    }
}
#[repr(C)]
struct InitOption {
    option: libc::c_int,
    value: usize,
}
// Vendored libusb >=1.0.27; the Rust sys crate does not expose per-context init options.
unsafe extern "system" {
    fn libusb_init_context(
        context: *mut *mut lu::libusb_context,
        options: *const InitOption,
        num_options: libc::c_int,
    ) -> libc::c_int;
}

struct Handle {
    ctx: *mut lu::libusb_context,
    dev: *mut lu::libusb_device_handle,
    _fd: OwnedFd,
    claimed: Vec<u8>,
    alt_iface: Option<u8>,
}
// libusb context/handle functions are thread safe. Only event thread touches transfers.
// Released once the last owning Arc, including the event thread, is gone.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            if !self.dev.is_null() {
                if let Some(i) = self.alt_iface {
                    lu::libusb_set_interface_alt_setting(self.dev, i32::from(i), 0);
                }
                for i in self.claimed.iter().rev() {
                    lu::libusb_release_interface(self.dev, i32::from(*i));
                }
                lu::libusb_close(self.dev);
            }
            if !self.ctx.is_null() {
                lu::libusb_exit(self.ctx);
            }
        }
    }
}
impl Handle {
    fn control(&self, ty: u8, req: u8, val: u16, index: u16, data: &mut [u8]) -> Result<usize> {
        let len = u16::try_from(data.len()).map_err(|_| UsbError::MalformedDescriptor)?;
        checked(unsafe {
            lu::libusb_control_transfer(self.dev, ty, req, val, index, data.as_mut_ptr(), len, 350)
        })
        .map(|v| v as usize)
    }
    fn exact(&self, ty: u8, req: u8, val: u16, index: u16, data: &mut [u8]) -> Result<()> {
        if self.control(ty, req, val, index, data)? == data.len() {
            Ok(())
        } else {
            Err(UsbError::Transport(-1))
        }
    }
    fn claim(&mut self, i: u8) -> Result<()> {
        if !self.claimed.contains(&i) {
            checked(unsafe { lu::libusb_claim_interface(self.dev, i32::from(i)) })?;
            self.claimed.push(i);
        }
        Ok(())
    }
    fn cached_config(&self, active: i32) -> Option<Vec<u8>> {
        // libusb itself reads descriptors from usbfs during wrap. The cached
        // kernel copy is preferable to giving up on transient GET_DESCRIPTOR
        // failures, but only when its configuration value exactly matches.
        let mut f = File::from(self._fd.try_clone().ok()?);
        f.seek(SeekFrom::Start(0)).ok()?;
        let mut raw = Vec::new();
        f.take(1_048_576).read_to_end(&mut raw).ok()?;
        descriptor::cached_configuration(&raw, active)
    }
    fn live_config(&self, active: i32) -> Result<Vec<u8>> {
        let mut device = [0; 18];
        self.exact(0x80, 6, 0x0100, 0, &mut device)
            .map_err(|e| e.at("device descriptor"))?;
        let mut advertised = Vec::new();
        for idx in 0..device[17] {
            let val = 0x0200 | u16::from(idx);
            let mut head = [0; 9];
            self.exact(0x80, 6, val, 0, &mut head)
                .map_err(|e| e.at("configuration header"))?;
            advertised.push(head[5]);
            if i32::from(head[5]) != active {
                continue;
            }
            let len = usize::from(u16::from_le_bytes([head[2], head[3]]));
            if head[0] != 9 || head[1] != 2 || len < 9 {
                return Err(UsbError::MalformedDescriptor);
            }
            let mut d = vec![0; len];
            self.exact(0x80, 6, val, 0, &mut d)
                .map_err(|e| e.at("configuration descriptor"))?;
            if d[0] != 9 || d[1] != 2 || d[5] != head[5] {
                return Err(UsbError::MalformedDescriptor);
            }
            return Ok(d);
        }
        Err(UsbError::ActiveConfiguration { active, advertised })
    }
    fn config(&self) -> Result<Vec<u8>> {
        // A newly attached DAC can briefly report zero/unknown configuration
        // while Android is binding audio. Try twice more, without selecting
        // a new configuration or issuing a device reset.
        for attempt in 0..3 {
            let mut active = 0;
            let result = checked(unsafe { lu::libusb_get_configuration(self.dev, &mut active) })
                .map_err(|e| e.at("GET_CONFIGURATION"))
                .and_then(|_| {
                    self.live_config(active).or_else(|error| {
                        if matches!(error.cause(), UsbError::Permission | UsbError::Disconnected) {
                            return Err(error);
                        }
                        self.cached_config(active).ok_or(error)
                    })
                });
            match result {
                Ok(config) => return Ok(config),
                Err(error)
                    if attempt == 2
                        || matches!(
                            error.cause(),
                            UsbError::Permission | UsbError::Disconnected
                        ) =>
                {
                    return Err(error)
                }
                _ => thread::sleep(std::time::Duration::from_millis(75)),
            }
        }
        unreachable!()
    }
}
// Android/Linux USBDEVFS_GET_SPEED and read-only CONNINFO_EX(24) from
// include/uapi/linux/usbdevice_fs.h. Unlike bcdUSB/packet-size guesses,
// both return the actual negotiated bus speed for this authorized fd.
#[cfg(target_os = "android")]
fn kernel_speed(fd: &OwnedFd) -> Option<i32> {
    const GET_SPEED: u32 = ('U' as u32) << 8 | 31;
    const CONNINFO_EX: u32 = (2 << 30) | (24 << 16) | (('U' as u32) << 8) | 32;
    let speed = unsafe { libc::ioctl(fd.as_raw_fd(), GET_SPEED as _) };
    if speed > 0 {
        return Some(speed);
    }
    let mut words = [0_u32; 6]; // size, bus, dev, speed, and port bytes
    let rc = unsafe { libc::ioctl(fd.as_raw_fd(), CONNINFO_EX as _, words.as_mut_ptr()) };
    (rc == 0 && words[0] >= 16).then_some(words[3] as i32)
}
fn bus_high_speed(speed: i32, fd: &OwnedFd) -> Result<bool> {
    match speed {
        LIBUSB_SPEED_FULL => Ok(false),
        LIBUSB_SPEED_HIGH => Ok(true),
        _ => {
            let mut kernel = None;
            #[cfg(target_os = "android")]
            if speed == LIBUSB_SPEED_UNKNOWN {
                for _ in 0..3 {
                    kernel = kernel_speed(fd);
                    match kernel {
                        Some(2) => return Ok(false), // Linux USB_SPEED_FULL
                        Some(3) => return Ok(true),  // Linux USB_SPEED_HIGH
                        Some(n) if n != 0 => break,
                        _ => thread::sleep(std::time::Duration::from_millis(40)),
                    }
                }
            }
            let _ = fd;
            Err(UsbError::UnsupportedSpeed {
                libusb: speed,
                kernel,
            })
        }
    }
}
pub struct UsbDevice {
    h: Handle,
    alts: Vec<Alt>,
    high_speed: bool,
}
impl UsbDevice {
    pub fn open(fd: BorrowedFd<'_>) -> Result<Self> {
        let own = fd.try_clone_to_owned().map_err(|_| UsbError::Permission)?;
        let mut h = Handle {
            ctx: ptr::null_mut(),
            dev: ptr::null_mut(),
            _fd: own,
            claimed: vec![],
            alt_iface: None,
        };
        let opt = InitOption {
            option: 2,
            value: 0,
        }; // LIBUSB_OPTION_NO_DEVICE_DISCOVERY
        checked(unsafe { libusb_init_context(&mut h.ctx, &opt, 1) })
            .map_err(|e| e.at("libusb_init_context"))?;
        // libusb C signature takes intptr_t (fd value, NOT a pointer to fd).
        // sys 0.7 models it as *mut c_int; intptr_t and pointers have identical ABI.
        checked(unsafe {
            lu::libusb_wrap_sys_device(
                h.ctx,
                h._fd.as_raw_fd() as isize as *mut libc::c_int,
                &mut h.dev,
            )
        })
        .map_err(|e| e.at("libusb_wrap_sys_device"))?;
        let speed = unsafe { lu::libusb_get_device_speed(lu::libusb_get_device(h.dev)) };
        let high_speed = bus_high_speed(speed, &h._fd)?;
        let config = h.config().map_err(|e| e.at("active descriptors"))?;
        let mut alts = descriptor::parse(&config).or_else(|error| {
            // Some firmware returns different descriptor bytes via control
            // transfers versus usbfs enumeration. Both remain independently
            // validated by the original strict PCM parser.
            if let Some(alts) = config
                .get(5)
                .and_then(|&id| h.cached_config(i32::from(id)))
                .filter(|cached| cached != &config)
                .and_then(|cached| descriptor::parse(&cached).ok())
            {
                return Ok(alts);
            }
            if error == UsbError::Unsupported {
                Err(UsbError::NoPcmAlternates {
                    config: config.get(5).copied().unwrap_or(0),
                    interfaces: descriptor::interface_inventory(&config),
                })
            } else {
                Err(error.at("parse audio descriptors"))
            }
        })?;
        // Only audio interfaces selected by the descriptors can be claimed.
        // Never reset the device or switch USB configurations.
        checked(unsafe { lu::libusb_set_auto_detach_kernel_driver(h.dev, 1) })
            .map_err(|e| e.at("auto-detach kernel audio driver"))?;
        let mut clock_error = None;
        for a in &mut alts {
            if let Some(id) = a.clock {
                if let Err(e) = h.claim(a.ac) {
                    clock_error.get_or_insert(e.at("claim AudioControl interface"));
                    continue;
                }
                let ix = u16::from(a.ac) | (u16::from(id) << 8);
                a.rates = match get_clock_rates(&h, ix, a.clock_writable) {
                    Ok(rates) => rates,
                    Err(e) => {
                        clock_error.get_or_insert(e.at("read UAC2 clock rates"));
                        Vec::new()
                    }
                };
            }
            if !a.v2 && !a.rate_control && !(a.rates.len() == 1 && a.rates[0].lo == a.rates[0].hi) {
                a.rates.clear(); // Multiple selectable rates without an advertised rate control are ambiguous.
            }
        }
        if alts.iter().all(|a| a.rates.is_empty()) {
            return Err(clock_error.unwrap_or(UsbError::NoRate.at("no validated PCM clock rates")));
        }
        Ok(Self {
            h,
            alts,
            high_speed,
        })
    }
    pub fn negotiate(&self, rate: u32, channels: u16, bits: u16) -> Result<UsbFormat> {
        descriptor::choose(&self.alts, rate, channels, bits, self.high_speed)
    }
    pub fn start(
        mut self,
        rate: u32,
        channels: u16,
        bits: u16,
        render: Box<dyn FnMut(&mut [f32]) -> usize + Send>,
    ) -> Result<UsbStream> {
        let fmt = self.negotiate(rate, channels, bits)?;
        let alt = self.alts[fmt.index].clone();
        let mut rates: Vec<u32> = self
            .alts
            .iter()
            .filter(|a| a.channels == fmt.channels)
            .flat_map(|a| {
                a.rates
                    .iter()
                    .flat_map(|r| r.candidates(rate))
                    .filter(|&hz| descriptor::fits(a, hz, self.high_speed))
            })
            .collect();
        rates.sort_unstable();
        rates.dedup();
        self.h.claim(alt.ac)?;
        self.h.claim(alt.as_iface)?;
        if let Some(clock) = alt.clock {
            let ix = (u16::from(clock) << 8) | u16::from(alt.ac);
            let mut cur = [0; 4];
            self.h.exact(0xa1, 1, 0x0100, ix, &mut cur)?;
            if u32::from_le_bytes(cur) != fmt.rate {
                if !alt.clock_writable {
                    return Err(UsbError::NoRate);
                }
                self.h
                    .exact(0x21, 1, 0x0100, ix, &mut fmt.rate.to_le_bytes())?;
                self.h.exact(0xa1, 1, 0x0100, ix, &mut cur)?;
                if u32::from_le_bytes(cur) != fmt.rate {
                    return Err(UsbError::NoRate);
                }
            }
        }
        if let Some(clock) = alt.clock.filter(|_| alt.clock_valid_readable) {
            let ix = (u16::from(clock) << 8) | u16::from(alt.ac);
            let mut valid = [0];
            let mut locked = false;
            for _ in 0..15 {
                self.h.exact(0xa1, 1, 0x0200, ix, &mut valid)?;
                if valid[0] == 1 {
                    locked = true;
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            if !locked {
                return Err(UsbError::NoRate);
            }
        }
        checked(unsafe {
            lu::libusb_set_interface_alt_setting(self.h.dev, alt.as_iface.into(), alt.alt.into())
        })?;
        self.h.alt_iface = Some(alt.as_iface);
        if !alt.v2 && alt.rate_control {
            let mut hz = fmt.rate.to_le_bytes();
            self.h
                .exact(0x22, 1, 0x0100, alt.data.address.into(), &mut hz[..3])?;
            let mut back = [0; 4];
            self.h
                .exact(0xa2, 0x81, 0x0100, alt.data.address.into(), &mut back[..3])?;
            if u32::from_le_bytes(back) != fmt.rate {
                return Err(UsbError::NoRate);
            }
        }
        let h = Arc::new(self.h);
        let (volume, initial, discovery_note) = match volume_info(&h, &alt) {
            Ok(v) => {
                let observed = volume::observed(&mut v.io(&h), &v.controls, v.mode);
                let (db, note) = match observed {
                    Ok(db) => ((db * 256.) as i32, None),
                    Err(e) => (
                        i32::MIN,
                        Some(format!("Initial DAC volume readback unavailable: {e}")),
                    ),
                };
                (Some(v), db, note)
            }
            Err(e) => (
                None,
                i32::MIN,
                Some(format!("Standard hardware volume unavailable: {e}")),
            ),
        };
        let stopping = Arc::new(AtomicBool::new(false));
        let fault = Arc::new(OnceLock::new());
        let stats = Arc::new(Counters::default());
        let period = descriptor::interval_us(alt.data.interval, self.high_speed);
        let info = UsbDiagnostics {
            alt_setting: alt.alt,
            endpoint: alt.data.address,
            bits: alt.bits,
            slot_bytes: alt.slot,
            interval_us: period,
            queue_us: period as u64 * packets_per_urb(period) as u64 * DATA_URBS as u64,
            ..Default::default()
        };
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
        let (h2, stop2, fault2, counters) =
            (h.clone(), stopping.clone(), fault.clone(), stats.clone());
        let negotiated = fmt.clone();
        let worker = thread::Builder::new()
            .name("soniq-usb-iso".into())
            .spawn(move || {
                if let Err(err) = event_loop(
                    &h2,
                    &alt,
                    &negotiated,
                    self.high_speed,
                    render,
                    &stop2,
                    &ack_tx,
                    &fault2,
                    &counters,
                ) {
                    let _ = fault2.set(err.clone());
                    let _ = ack_tx.try_send(Err(err));
                }
            })
            .map_err(|_| UsbError::Transport(-11))?;
        match ack_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => {}
            v => {
                stopping.store(true, Ordering::Release);
                join_bounded(worker);
                return Err(v
                    .ok()
                    .and_then(|v| v.err())
                    .unwrap_or(UsbError::Disconnected));
            }
        }
        Ok(UsbStream {
            h,
            fmt,
            rates,
            volume,
            db: AtomicI32::new(initial),
            verified_linear: None,
            digital_safety_scale: if initial == i32::MIN {
                1.0
            } else {
                digital_scale(initial as f32 / 256.)
            },
            volume_note: discovery_note.clone(),
            discovery_note,
            stopping,
            fault,
            info,
            stats,
            worker: Some(worker),
        })
    }
}
fn get_clock_rates(h: &Handle, ix: u16, writable: bool) -> Result<Vec<Range>> {
    if writable {
        let mut count = [0; 2];
        if h.exact(0xa1, 2, 0x0100, ix, &mut count).is_ok() {
            let n = usize::from(u16::from_le_bytes(count));
            if (1..=128).contains(&n) {
                let mut buf = vec![0; 2 + n * 12];
                if h.exact(0xa1, 2, 0x0100, ix, &mut buf).is_ok() {
                    if let Ok(r) = descriptor::clock_ranges(&buf) {
                        return Ok(r);
                    }
                }
            }
        }
    }
    let mut cur = [0; 4];
    h.exact(0xa1, 1, 0x0100, ix, &mut cur)?;
    let v = u32::from_le_bytes(cur);
    if !(1000..=1_536_000).contains(&v) {
        return Err(UsbError::NoRate);
    }
    Ok(vec![Range {
        lo: v,
        hi: v,
        step: 0,
    }])
}
struct Volume {
    ix: u16,
    v2: bool,
    mode: Capability,
    controls: Vec<Control>,
}
struct FeatureIo<'a> {
    h: &'a Handle,
    ix: u16,
    v2: bool,
    attempted_write: bool,
}
impl volume::Io for FeatureIo<'_> {
    fn read(&mut self, channel: u8) -> Result<i16> {
        let mut b = [0; 2];
        self.h.exact(
            0xa1,
            if self.v2 { 1 } else { 0x81 },
            0x0200 | u16::from(channel),
            self.ix,
            &mut b,
        )?;
        Ok(i16::from_le_bytes(b))
    }
    fn write(&mut self, channel: u8, value: i16) -> Result<()> {
        self.attempted_write = true;
        self.h.exact(
            0x21,
            1,
            0x0200 | u16::from(channel),
            self.ix,
            &mut value.to_le_bytes(),
        )
    }
}
impl Volume {
    fn io<'a>(&self, h: &'a Handle) -> FeatureIo<'a> {
        FeatureIo {
            h,
            ix: self.ix,
            v2: self.v2,
            attempted_write: false,
        }
    }
}
fn read_volume_ranges(h: &Handle, ix: u16, channel: u8, v2: bool) -> Result<Vec<volume::Range>> {
    let val = 0x0200 | u16::from(channel);
    let mut ranges = Vec::new();
    if v2 {
        let parse = |buf: &[u8]| -> Result<Vec<volume::Range>> {
            if buf.len() < 2 {
                return Err(UsbError::InvalidVolume);
            }
            let n = usize::from(u16::from_le_bytes([buf[0], buf[1]]));
            if !(1..=64).contains(&n) || buf.len() < 2 + 6 * n {
                return Err(UsbError::InvalidVolume);
            }
            Ok(buf[2..2 + 6 * n]
                .chunks_exact(6)
                .map(|p| volume::Range {
                    lo: i16::from_le_bytes([p[0], p[1]]),
                    hi: i16::from_le_bytes([p[2], p[3]]),
                    step: i16::from_le_bytes([p[4], p[5]]),
                })
                .collect())
        };
        // Standard header-length GET_RANGE; some firmware only accepts a
        // complete RANGE payload, so retry one bounded complete read.
        let mut count = [0; 2];
        let first = h.exact(0xa1, 2, val, ix, &mut count).and_then(|_| {
            let n = usize::from(u16::from_le_bytes(count));
            if !(1..=64).contains(&n) {
                return Err(UsbError::InvalidVolume);
            }
            let mut buf = vec![0; 2 + 6 * n];
            h.exact(0xa1, 2, val, ix, &mut buf)?;
            if buf[..2] != count {
                return Err(UsbError::InvalidVolume);
            }
            parse(&buf)
        });
        ranges = match first {
            Ok(ranges) => ranges,
            Err(_) => {
                let mut buf = [0; 2 + 6 * 64];
                let len = h.control(0xa1, 2, val, ix, &mut buf)?;
                parse(buf.get(..len).ok_or(UsbError::InvalidVolume)?)?
            }
        };
    } else {
        let get = |req| {
            let mut b = [0; 2];
            h.exact(0xa1, req, val, ix, &mut b)?;
            Ok::<_, UsbError>(i16::from_le_bytes(b))
        };
        ranges.push(volume::Range {
            lo: get(0x82)?,
            hi: get(0x83)?,
            step: get(0x84)?,
        });
    }
    ranges.retain(|r| r.valid());
    if ranges.is_empty() {
        return Err(UsbError::InvalidVolume);
    }
    Ok(ranges)
}
fn volume_info(h: &Handle, a: &Alt) -> Result<Volume> {
    let mode = volume::capability(&a.volume_controls, a.channels).ok_or(
        UsbError::InvalidVolume.at("no advertised writable master or all-channel Feature Unit"),
    )?;
    let id = a
        .feature
        .ok_or(UsbError::InvalidVolume.at("no unique playback Feature Unit path"))?;
    let ix = (u16::from(id) << 8) | u16::from(a.ac);
    let mut controls = Vec::new();
    for (i, &access) in a.volume_controls.iter().enumerate() {
        let writable = match mode {
            Capability::Master => i == 0,
            Capability::Channels => i != 0,
        };
        let ranges = if writable {
            read_volume_ranges(h, ix, i as u8, a.v2)
                .map_err(|e| e.at("Feature Unit volume range query"))?
        } else {
            vec![]
        };
        controls.push(Control { access, ranges });
    }
    Ok(Volume {
        ix,
        v2: a.v2,
        mode,
        controls,
    })
}
#[derive(Default)]
struct Counters {
    packet_errors: AtomicU64,
    short_packets: AtomicU64,
    transfer_errors: AtomicU64,
    feedback_ok: AtomicU64,
    feedback_rejected: AtomicU64,
    // Zero = no accepted sample (not a measured 0 Hz).
    feedback_min_hz: AtomicU32,
    feedback_max_hz: AtomicU32,
    scheduled_frames: AtomicU64,
    completed_media_frames: AtomicU64,
    max_refill_gap_us: AtomicU64,
}
pub struct UsbStream {
    h: Arc<Handle>,
    fmt: UsbFormat,
    rates: Vec<u32>,
    volume: Option<Volume>,
    db: AtomicI32,
    verified_linear: Option<f32>,
    digital_safety_scale: f32,
    discovery_note: Option<String>,
    volume_note: Option<String>,
    stopping: Arc<AtomicBool>,
    fault: Arc<OnceLock<UsbError>>,
    info: UsbDiagnostics,
    stats: Arc<Counters>,
    worker: Option<thread::JoinHandle<()>>,
}
impl UsbStream {
    pub fn rate(&self) -> u32 {
        self.fmt.rate
    }
    pub fn bits(&self) -> u8 {
        self.fmt.bits
    }
    pub fn rates(&self) -> &[u32] {
        &self.rates
    }
    pub fn fault(&self) -> Option<&UsbError> {
        self.fault.get()
    }
    pub fn completed_media_frames(&self) -> u64 {
        self.stats.completed_media_frames.load(Ordering::Acquire)
    }
    pub fn diagnostics(&self) -> UsbDiagnostics {
        let c = &self.stats;
        let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
        let hz = |a: &AtomicU32| match a.load(Ordering::Relaxed) {
            0 => None,
            n => Some(n),
        };
        UsbDiagnostics {
            packet_errors: load(&c.packet_errors),
            short_packets: load(&c.short_packets),
            transfer_errors: load(&c.transfer_errors),
            feedback_ok: load(&c.feedback_ok),
            feedback_rejected: load(&c.feedback_rejected),
            feedback_min_hz: hz(&c.feedback_min_hz),
            feedback_max_hz: hz(&c.feedback_max_hz),
            scheduled_frames: load(&c.scheduled_frames),
            max_refill_gap_us: load(&c.max_refill_gap_us),
            ..self.info.clone()
        }
    }
    pub fn volume_db(&self) -> Option<f32> {
        let q = self.db.load(Ordering::Relaxed);
        (q != i32::MIN).then_some(q as f32 / 256.)
    }
    pub fn volume_capability(&self) -> &'static str {
        self.volume
            .as_ref()
            .map(|v| v.mode.label())
            .unwrap_or("Unavailable")
    }
    pub fn hardware_verified(&self) -> bool {
        self.verified_linear.is_some()
    }
    pub fn volume_note(&self) -> Option<String> {
        self.volume_note.clone()
    }
    pub fn invalidate_volume_verification(&mut self) {
        self.verified_linear = None;
        // If a hardware write left unknown gain, retain the mute and its
        // explanation until fresh measurement or explicit reconnection.
        if self.digital_safety_scale == 1. {
            self.volume_note = self.discovery_note.clone();
        }
    }
    pub fn digital_safety_scale(&self) -> f32 {
        self.digital_safety_scale
    }
    fn report_volume_result(
        &mut self,
        result: Result<f32>,
        linear: f32,
        may_have_changed: bool,
        fresh: Option<f32>,
    ) -> Result<f32> {
        match result {
            Ok(db) => {
                self.db.store((db * 256.) as i32, Ordering::Relaxed);
                self.digital_safety_scale = digital_scale(db);
                self.verified_linear = Some(linear);
                self.volume_note = None;
                Ok(db)
            }
            Err(e) => {
                self.verified_linear = None;
                if let Some(db) = fresh {
                    self.db.store((db * 256.) as i32, Ordering::Relaxed);
                    self.digital_safety_scale = digital_scale(db);
                    self.volume_note =
                        Some(format!("{e}; DAC readback {db:.1} dB, digital fallback"));
                } else if may_have_changed {
                    // A partial SET_CUR or changed/failed readback after unity
                    // PCM could leave an unknown analogue gain. Mute instead of
                    // assuming a safe hardware state.
                    self.db.store(i32::MIN, Ordering::Relaxed);
                    self.digital_safety_scale = 0.;
                    self.volume_note = Some(format!("{e}; DAC gain unknown, output muted"));
                } else {
                    self.volume_note = Some(e.to_string());
                }
                Err(e)
            }
        }
    }
    pub fn set_volume_linear(&mut self, linear: f32) -> Result<f32> {
        let was_verified = self.verified_linear.take().is_some();
        let (result, wrote, fresh) = match &self.volume {
            Some(v) => {
                let mut io = v.io(&self.h);
                let result = volume::set_verified(&mut io, &v.controls, v.mode, linear);
                let wrote = io.attempted_write;
                let fresh = if result.is_err() {
                    volume::observed(&mut io, &v.controls, v.mode).ok()
                } else {
                    None
                };
                (result, wrote, fresh)
            }
            None => (
                Err(UsbError::InvalidVolume.at("standard hardware volume unavailable")),
                false,
                None,
            ),
        };
        let result = self.report_volume_result(result, linear, wrote || was_verified, fresh);
        if self.volume.is_none() {
            self.volume_note = self.discovery_note.clone();
        }
        result
    }
    pub fn verify_volume(&mut self) -> Result<f32> {
        let target = self.verified_linear.ok_or(UsbError::InvalidVolume)?;
        let (result, fresh) = match &self.volume {
            Some(v) => {
                let mut io = v.io(&self.h);
                let result = volume::verify(&mut io, &v.controls, v.mode, target);
                let fresh = if result.is_err() {
                    volume::observed(&mut io, &v.controls, v.mode).ok()
                } else {
                    None
                };
                (result, fresh)
            }
            None => (Err(UsbError::InvalidVolume), None),
        };
        self.report_volume_result(result, target, true, fresh)
    }
}
fn digital_scale(db: f32) -> f32 {
    if db.is_finite() {
        10_f32.powf(-db.max(0.) / 20.)
    } else {
        0.
    }
}
impl Drop for UsbStream {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            join_bounded(w);
        }
    }
}
// Do not block the player indefinitely on a broken kernel driver. The event
// thread owns its Arc<Handle> and every submitted buffer until cancellation
// completes, including when its JoinHandle is detached after the grace period.
fn join_bounded(worker: thread::JoinHandle<()>) {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(350);
    while !worker.is_finished() && std::time::Instant::now() < until {
        thread::sleep(std::time::Duration::from_millis(2));
    }
    if worker.is_finished() {
        let _ = worker.join();
    }
}
struct Slot {
    x: *mut lu::libusb_transfer,
    bytes: Vec<u8>,
    ready: Box<AtomicBool>,
    pending: bool,
    fb: bool,
    packets: usize,
    scheduled: u64,
    media: u64,
}
impl Drop for Slot {
    fn drop(&mut self) {
        debug_assert!(!self.pending);
        unsafe { lu::libusb_free_transfer(self.x) }
    }
}
extern "system" fn completed(t: *mut lu::libusb_transfer) {
    // Context is a boxed AtomicBool with lifetime extending through cancellation completion.
    unsafe {
        (&*((*t).user_data as *const AtomicBool)).store(true, Ordering::Release);
    }
}
impl Slot {
    fn new(h: &Handle, ep: descriptor::Ep, fb: bool, n: usize) -> Result<Self> {
        let x = unsafe { lu::libusb_alloc_transfer(n as i32) };
        if x.is_null() {
            return Err(UsbError::Transport(-11));
        }
        let ready = Box::new(AtomicBool::new(false));
        let mut bytes = vec![0u8; ep.max_packet * n];
        unsafe {
            lu::libusb_fill_iso_transfer(
                x,
                h.dev,
                ep.address,
                bytes.as_mut_ptr(),
                bytes.len() as i32,
                n as i32,
                completed,
                &*ready as *const AtomicBool as *mut c_void,
                1000,
            );
            lu::libusb_set_iso_packet_lengths(x, ep.max_packet as u32);
        }
        Ok(Self {
            x,
            bytes,
            ready,
            pending: false,
            fb,
            packets: n,
            scheduled: 0,
            media: 0,
        })
    }
    fn packet(&mut self, i: usize) -> &mut lu::libusb_iso_packet_descriptor {
        // libusb_alloc_transfer reserves one/four trailing packet descriptors per Slot.
        unsafe { &mut *(*self.x).iso_packet_desc.as_mut_ptr().add(i) }
    }
    fn submit(&mut self) -> Result<()> {
        self.ready.store(false, Ordering::Relaxed);
        checked(unsafe { lu::libusb_submit_transfer(self.x) })?;
        self.pending = true;
        Ok(())
    }
    fn fill(
        &mut self,
        a: &Alt,
        clock: &mut PacketClock,
        scratch: &mut [f32],
        render: &mut dyn FnMut(&mut [f32]) -> usize,
    ) -> Result<()> {
        let frame_bytes = usize::from(a.channels) * usize::from(a.slot);
        let mut frames = 0;
        for i in 0..self.packets {
            let n = clock.frames();
            let bytes = n.checked_mul(frame_bytes).ok_or(UsbError::NoRate)?;
            if bytes > a.data.max_packet {
                return Err(UsbError::NoRate);
            }
            self.packet(i).length = bytes as u32;
            frames += n;
        }
        let bytes = frames * frame_bytes;
        let samples = scratch
            .get_mut(..frames * usize::from(a.channels))
            .ok_or(UsbError::NoRate)?;
        let out = self.bytes.get_mut(..bytes).ok_or(UsbError::NoRate)?;
        // Consecutive variable-sized ISO packets are packed tightly. Fetch
        // all their PCM in one contiguous callback (not ~8000 ring wakeups/s).
        self.scheduled = frames as u64;
        self.media = render(samples) as u64;
        if !pcm::pack(samples, out, a.bits, a.slot) {
            return Err(UsbError::Unsupported);
        }
        unsafe {
            (*self.x).length = bytes as i32;
        }
        Ok(())
    }
}
fn event_loop(
    h: &Handle,
    a: &Alt,
    f: &UsbFormat,
    hs: bool,
    mut render: Box<dyn FnMut(&mut [f32]) -> usize + Send>,
    stop: &AtomicBool,
    ack: &std::sync::mpsc::SyncSender<Result<()>>,
    fault: &OnceLock<UsbError>,
    stats: &Counters,
) -> Result<()> {
    let period = descriptor::interval_us(a.data.interval, hs);
    let mut clock = PacketClock::new(f.rate, period, hs);
    let mut scratch = vec![0f32; packets_per_urb(period) * a.data.max_packet / usize::from(a.slot)];
    let mut slots = Vec::with_capacity(DATA_URBS + 1);
    // Allocate the entire queue before playback.
    for _ in 0..DATA_URBS {
        slots.push(Slot::new(h, a.data, false, packets_per_urb(period))?);
    }
    if let Some(fb) = a.feedback {
        if !(3..=4).contains(&fb.max_packet) {
            return Err(UsbError::Unsupported);
        }
        slots.push(Slot::new(h, fb, true, 1)?);
    }
    let result = (|| -> Result<()> {
        for s in &mut slots {
            if !s.fb {
                s.fill(a, &mut clock, &mut scratch, &mut render)?;
            }
            s.submit().inspect_err(|_| {
                stats.transfer_errors.fetch_add(1, Ordering::Relaxed);
            })?;
            stats
                .scheduled_frames
                .fetch_add(s.scheduled, Ordering::Relaxed);
        }
        let _ = ack.send(Ok(()));
        let mut bad_feedback = 0;
        let mut last_refill = std::time::Instant::now();
        while !stop.load(Ordering::Acquire) {
            let t = libc::timeval {
                tv_sec: 0,
                tv_usec: 2000,
            };
            let rc = unsafe { lu::libusb_handle_events_timeout(h.ctx, &t) };
            if rc == LIBUSB_ERROR_INTERRUPTED {
                continue;
            }
            checked(rc)?;
            for s in &mut slots {
                if !s.ready.swap(false, Ordering::Acquire) {
                    continue;
                }
                s.pending = false;
                let status = unsafe { (*s.x).status };
                let ep = unsafe { (*s.x).endpoint };
                if status != LIBUSB_TRANSFER_COMPLETED {
                    stats.transfer_errors.fetch_add(1, Ordering::Relaxed);
                    return Err(UsbError::Transfer {
                        endpoint: ep,
                        status,
                    });
                }
                if s.fb {
                    let p = s.packet(0);
                    let status = p.status;
                    let n = p.actual_length as usize;
                    if status != LIBUSB_TRANSFER_COMPLETED {
                        stats.packet_errors.fetch_add(1, Ordering::Relaxed);
                        return Err(UsbError::Packet {
                            endpoint: ep,
                            index: 0,
                            status,
                        });
                    }
                    if n != 0 && n <= s.bytes.len() && clock.feedback(&s.bytes[..n]) {
                        let hz = clock.feedback_hz();
                        if stats.feedback_ok.fetch_add(1, Ordering::Relaxed) == 0 {
                            stats.feedback_min_hz.store(hz, Ordering::Relaxed);
                        } else {
                            stats.feedback_min_hz.fetch_min(hz, Ordering::Relaxed);
                        }
                        stats.feedback_max_hz.fetch_max(hz, Ordering::Relaxed);
                        bad_feedback = 0;
                    } else {
                        stats.feedback_rejected.fetch_add(1, Ordering::Relaxed);
                        bad_feedback += 1;
                        if bad_feedback > 32 {
                            return Err(UsbError::InvalidFeedback);
                        }
                    }
                } else {
                    let now = std::time::Instant::now();
                    stats.max_refill_gap_us.fetch_max(
                        now.duration_since(last_refill).as_micros() as u64,
                        Ordering::Relaxed,
                    );
                    last_refill = now;
                    for i in 0..s.packets {
                        let p = s.packet(i);
                        if p.status != LIBUSB_TRANSFER_COMPLETED {
                            stats.packet_errors.fetch_add(1, Ordering::Relaxed);
                            return Err(UsbError::Packet {
                                endpoint: ep,
                                index: i,
                                status: p.status,
                            });
                        }
                        if p.actual_length != p.length {
                            stats.short_packets.fetch_add(1, Ordering::Relaxed);
                            return Err(UsbError::ShortPacket {
                                index: i,
                                expected: p.length,
                                actual: p.actual_length,
                            });
                        }
                    }
                    stats
                        .completed_media_frames
                        .fetch_add(s.media, Ordering::Release);
                    s.fill(a, &mut clock, &mut scratch, &mut render)?;
                }
                s.submit().inspect_err(|_| {
                    stats.transfer_errors.fetch_add(1, Ordering::Relaxed);
                })?;
                stats
                    .scheduled_frames
                    .fetch_add(s.scheduled, Ordering::Relaxed);
            }
        }
        Ok(())
    })();
    if let Err(ref err) = result {
        // Publish the reason immediately, even if a kernel cancellation stalls.
        let _ = fault.set(err.clone());
        let _ = ack.try_send(Err(err.clone()));
    }
    // Exactly one terminal callback for each successful submit is required before free.
    for s in &mut slots {
        if s.pending {
            unsafe {
                lu::libusb_cancel_transfer(s.x);
            }
        }
    }
    while slots.iter().any(|s| s.pending) {
        let t = libc::timeval {
            tv_sec: 0,
            tv_usec: 20_000,
        };
        unsafe {
            lu::libusb_handle_events_timeout(h.ctx, &t);
        }
        for s in &mut slots {
            if s.pending && s.ready.load(Ordering::Acquire) {
                s.pending = false;
            }
        }
    }
    result
}
