//! libusb 1.0 asynchronous transport for explicitly authorised Android USB descriptors.
//! The libusb completion callback only publishes an atomic flag. One event thread
//! owns all slot buffers and refills/re-submits them. Shutdown drains every queued
//! cancellation before releasing either the transfer, interface, context, or fd.
use super::{
    descriptor::{self, Alt, Range, UsbFormat},
    pcm::{self, PacketClock},
    UsbError,
};
use libusb1_sys as lu;
use lu::constants::*;
use std::{
    ffi::c_void,
    os::fd::{AsRawFd, BorrowedFd, OwnedFd},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicI32, Ordering},
        Arc,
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
    fn config(&self) -> Result<Vec<u8>> {
        let mut active = 0;
        checked(unsafe { lu::libusb_get_configuration(self.dev, &mut active) })?;
        let mut device = [0; 18];
        self.exact(0x80, 6, 0x0100, 0, &mut device)?;
        for idx in 0..device[17] {
            let val = 0x0200 | u16::from(idx);
            let mut head = [0; 9];
            self.exact(0x80, 6, val, 0, &mut head)?;
            if i32::from(head[5]) != active {
                continue;
            }
            let len = usize::from(u16::from_le_bytes([head[2], head[3]]));
            if len < 9 {
                return Err(UsbError::MalformedDescriptor);
            }
            let mut d = vec![0; len];
            self.exact(0x80, 6, val, 0, &mut d)?;
            return Ok(d);
        }
        Err(UsbError::Unsupported)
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
        checked(unsafe { libusb_init_context(&mut h.ctx, &opt, 1) })?;
        // libusb C signature takes intptr_t (fd value, NOT a pointer to fd).
        // sys 0.7 models it as *mut c_int; intptr_t and pointers have identical ABI.
        checked(unsafe {
            lu::libusb_wrap_sys_device(
                h.ctx,
                h._fd.as_raw_fd() as isize as *mut libc::c_int,
                &mut h.dev,
            )
        })?;
        let speed = unsafe { lu::libusb_get_device_speed(lu::libusb_get_device(h.dev)) };
        if !matches!(speed, LIBUSB_SPEED_FULL | LIBUSB_SPEED_HIGH) {
            return Err(UsbError::Unsupported);
        }
        let mut alts = descriptor::parse(&h.config()?)?;
        // Only audio interfaces selected by the descriptors can be claimed.
        // Never reset the device or switch USB configurations.
        checked(unsafe { lu::libusb_set_auto_detach_kernel_driver(h.dev, 1) })?;
        for a in &mut alts {
            if let Some(id) = a.clock {
                if h.claim(a.ac).is_err() {
                    continue;
                }
                let ix = u16::from(a.ac) | (u16::from(id) << 8);
                a.rates = get_clock_rates(&h, ix, a.clock_writable).unwrap_or_default();
            }
            if !a.v2 && !a.rate_control && !(a.rates.len() == 1 && a.rates[0].lo == a.rates[0].hi) {
                a.rates.clear(); // Multiple selectable rates without an advertised rate control are ambiguous.
            }
        }
        if alts.iter().all(|a| a.rates.is_empty()) {
            return Err(UsbError::NoRate);
        }
        Ok(Self {
            h,
            alts,
            high_speed: speed == LIBUSB_SPEED_HIGH,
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
        render: Box<dyn FnMut(&mut [f32]) + Send>,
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
        let volume = volume_info(&h, &alt).ok();
        let initial = volume
            .as_ref()
            .and_then(|v| v.read(&h).ok())
            .map(i32::from)
            .unwrap_or(i32::MIN);
        let stopping = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
        let (h2, stop2, fail2) = (Arc::clone(&h), Arc::clone(&stopping), Arc::clone(&failed));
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
                ) {
                    fail2.store(true, Ordering::Release);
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
            stopping,
            failed,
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
    ranges: Vec<(i16, i16, i16)>,
}
impl Volume {
    fn read(&self, h: &Handle) -> Result<i16> {
        let mut b = [0; 2];
        h.exact(
            0xa1,
            if self.v2 { 1 } else { 0x81 },
            0x0200,
            self.ix,
            &mut b,
        )?;
        Ok(i16::from_le_bytes(b))
    }
}
fn volume_info(h: &Handle, a: &Alt) -> Result<Volume> {
    let id = a.feature.ok_or(UsbError::InvalidVolume)?;
    let ix = (u16::from(id) << 8) | u16::from(a.ac);
    let mut v = Volume {
        ix,
        v2: a.v2,
        ranges: vec![],
    };
    if a.v2 {
        let mut count = [0; 2];
        h.exact(0xa1, 2, 0x0200, ix, &mut count)?;
        let n = usize::from(u16::from_le_bytes(count));
        if n == 0 || n > 64 {
            return Err(UsbError::InvalidVolume);
        }
        let mut buf = vec![0; 2 + 6 * n];
        h.exact(0xa1, 2, 0x0200, ix, &mut buf)?;
        if buf[..2] != count {
            return Err(UsbError::InvalidVolume);
        }
        for q in buf[2..].chunks_exact(6) {
            v.ranges.push((
                i16::from_le_bytes([q[0], q[1]]),
                i16::from_le_bytes([q[2], q[3]]),
                i16::from_le_bytes([q[4], q[5]]),
            ));
        }
    } else {
        let get = |req| {
            let mut b = [0; 2];
            h.exact(0xa1, req, 0x0200, ix, &mut b)?;
            Ok::<_, UsbError>(i16::from_le_bytes(b))
        };
        v.ranges.push((get(0x82)?, get(0x83)?, get(0x84)?));
    }
    v.ranges.retain(|(lo, hi, step)| lo <= hi && *step >= 0);
    if v.ranges.is_empty() {
        return Err(UsbError::InvalidVolume);
    }
    Ok(v)
}
pub struct UsbStream {
    h: Arc<Handle>,
    fmt: UsbFormat,
    rates: Vec<u32>,
    volume: Option<Volume>,
    db: AtomicI32,
    stopping: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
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
    pub fn faulted(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
    pub fn volume_db(&self) -> Option<f32> {
        let q = self.db.load(Ordering::Relaxed);
        (q != i32::MIN).then_some(q as f32 / 256.)
    }
    pub fn set_volume_linear(&self, linear: f32) -> Result<f32> {
        // 0 must be a true silence; never map mute to the lowest non-mute hardware step.
        if !linear.is_finite() || !(0.0..=1.).contains(&linear) || linear == 0. {
            return Err(UsbError::InvalidVolume);
        }
        let v = self.volume.as_ref().ok_or(UsbError::InvalidVolume)?;
        let target = (20. * linear.log10() * 256.)
            .floor()
            .max(f32::from(i16::MIN) + 1.) as i32;
        // Never round up or amplify above the requested attenuation.
        let q = v
            .ranges
            .iter()
            .filter_map(|&(lo, hi, st)| {
                let lo = i32::from(lo);
                let hi = i32::from(hi);
                let step = i32::from(st).max(1);
                if target < lo {
                    return None;
                };
                Some((lo + (target.min(hi) - lo) / step * step) as i16)
            })
            .max()
            .ok_or(UsbError::InvalidVolume)?;
        self.h.exact(0x21, 1, 0x0200, v.ix, &mut q.to_le_bytes())?;
        let actual = v.read(&self.h)?;
        self.db.store(i32::from(actual), Ordering::Relaxed);
        Ok(f32::from(actual) / 256.)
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
const PACKETS: usize = 4;
impl Slot {
    fn new(h: &Handle, ep: descriptor::Ep, fb: bool) -> Result<Self> {
        let n = if fb { 1 } else { PACKETS };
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
        render: &mut dyn FnMut(&mut [f32]),
    ) -> Result<()> {
        let mut pos = 0;
        for i in 0..PACKETS {
            let n = clock
                .frames()
                .checked_mul(usize::from(a.channels))
                .ok_or(UsbError::NoRate)?;
            let bytes = n * usize::from(a.slot);
            if bytes > a.data.max_packet || n > scratch.len() || pos + bytes > self.bytes.len() {
                return Err(UsbError::NoRate);
            }
            let samples = &mut scratch[..n];
            samples.fill(0.);
            render(samples);
            if !pcm::pack(samples, &mut self.bytes[pos..pos + bytes], a.bits, a.slot) {
                return Err(UsbError::Unsupported);
            }
            self.packet(i).length = bytes as u32;
            pos += bytes;
        }
        unsafe {
            (*self.x).length = pos as i32;
        }
        Ok(())
    }
}
fn event_loop(
    h: &Handle,
    a: &Alt,
    f: &UsbFormat,
    hs: bool,
    mut render: Box<dyn FnMut(&mut [f32]) + Send>,
    stop: &AtomicBool,
    ack: &std::sync::mpsc::SyncSender<Result<()>>,
) -> Result<()> {
    let period = descriptor::interval_us(a.data.interval, hs);
    let mut clock = PacketClock::new(f.rate, period, hs);
    let mut scratch = vec![0f32; a.data.max_packet / usize::from(a.slot)];
    let mut slots = Vec::with_capacity(9);
    // Keep eight data URBs in flight (four packets each); allocate everything up front.
    for _ in 0..8 {
        slots.push(Slot::new(h, a.data, false)?);
    }
    if let Some(fb) = a.feedback {
        if !(3..=4).contains(&fb.max_packet) {
            return Err(UsbError::Unsupported);
        }
        slots.push(Slot::new(h, fb, true)?);
    }
    let result = (|| -> Result<()> {
        for s in &mut slots {
            if !s.fb {
                s.fill(a, &mut clock, &mut scratch, &mut render)?;
            }
            s.submit()?;
        }
        let _ = ack.send(Ok(()));
        let mut bad_feedback = 0;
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
                if unsafe { (*s.x).status } != LIBUSB_TRANSFER_COMPLETED {
                    return Err(UsbError::Transport(-1));
                }
                if s.fb {
                    let p = s.packet(0);
                    let status = p.status;
                    let n = p.actual_length as usize;
                    if status != LIBUSB_TRANSFER_COMPLETED {
                        return Err(UsbError::Transport(-1));
                    }
                    if n != 0 && n <= s.bytes.len() && clock.feedback(&s.bytes[..n]) {
                        bad_feedback = 0;
                    } else {
                        bad_feedback += 1;
                        if bad_feedback > 32 {
                            return Err(UsbError::NoRate);
                        }
                    }
                } else {
                    for i in 0..PACKETS {
                        let p = s.packet(i);
                        if p.status != LIBUSB_TRANSFER_COMPLETED || p.actual_length != p.length {
                            return Err(UsbError::Transport(-1));
                        }
                    }
                    s.fill(a, &mut clock, &mut scratch, &mut render)?;
                }
                s.submit()?;
            }
        }
        Ok(())
    })();
    if let Err(ref err) = result {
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
