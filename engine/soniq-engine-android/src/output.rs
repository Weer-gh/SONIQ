use crate::{
    err,
    render::{Clock, Render},
    ErrCode, E,
};
use engine_api::{ActiveSink, OutputFormat, OutputMode, SampleFormat, SourceFormat};
use ring_buffer::{pcm_ring, Producer};
use std::os::fd::OwnedFd;
use std::sync::{atomic::Ordering, Arc};
pub(crate) struct UsbAttachment {
    pub fd: OwnedFd,
    pub id: i32,
}
pub(crate) struct Route {
    pub clock: Arc<Clock>,
    pub writer: Producer,
    pub format: OutputFormat,
    pub kind: ActiveSink,
    pub rates: Vec<u32>,
    pub warning: Option<String>,
    pub volume_warning: Option<String>,
    sink: Sink,
}
enum Sink {
    #[cfg(target_os = "android")]
    Oboe(crate::oboe_output::OboeOut),
    #[cfg(target_os = "android")]
    Usb(crate::usb::UsbStream),
    #[cfg(test)]
    Test(std::sync::mpsc::Sender<()>),
    #[allow(dead_code)]
    None,
}
fn wire(rate: u32, ch: u16) -> Result<(Arc<Clock>, Producer, Render), E> {
    if !(8000..=768000).contains(&rate) || !(1..=16).contains(&ch) {
        return Err(err(
            ErrCode::UnsupportedFormat,
            "Unsupported channel count or sampling frequency",
        ));
    }
    let (writer, reader) = pcm_ring(rate as usize * 2 * ch as usize)
        .map_err(|e| err(ErrCode::Internal, format!("Ring: {e:?}")))?;
    let clock = Arc::new(Clock::default());
    clock.rate.store(rate, Ordering::Release);
    let render = Render::new(reader, clock.clone(), ch as usize);
    Ok((clock, writer, render))
}
#[cfg(target_os = "android")]
fn usb_failure(stage: &str, e: crate::usb::UsbError) -> E {
    use crate::usb::UsbError::*;
    let code = match e.cause() {
        Permission => ErrCode::UsbPermissionMissing,
        Disconnected => ErrCode::DeviceDisconnected,
        Unsupported
        | NoRate
        | MalformedDescriptor
        | UnsupportedSpeed { .. }
        | ActiveConfiguration { .. }
        | NoPcmAlternates { .. } => ErrCode::UsbDescriptorUnsupported,
        _ => ErrCode::SinkUnavailable,
    };
    err(code, format!("USB {stage}: {e}"))
}
#[cfg(any(target_os = "android", test))]
fn requires_usb(mode: OutputMode, attached: bool) -> bool {
    // Auto with no granted descriptor is a deliberate Android route choice.
    // With an attached DAC, an opening/negotiation failure must not play the
    // same request on the phone speaker while a detach notification is pending.
    mode == OutputMode::UsbDirect || (mode == OutputMode::Auto && attached)
}
impl Route {
    pub fn open(
        src: &SourceFormat,
        mode: OutputMode,
        usb: Option<&UsbAttachment>,
    ) -> Result<Self, E> {
        if mode == OutputMode::LegacyMedia3 {
            return Err(err(
                ErrCode::InvalidState,
                "Legacy playback is owned by Media3",
            ));
        }
        #[cfg(target_os = "android")]
        {
            use std::os::fd::AsFd;
            if requires_usb(mode, usb.is_some()) {
                let usb =
                    usb.ok_or_else(|| err(ErrCode::UsbPermissionMissing, "No permitted USB DAC"))?;
                let device = crate::usb::UsbDevice::open(usb.fd.as_fd())
                    .map_err(|e| usb_failure("open", e))?;
                let fmt = device
                    .negotiate(src.sample_rate, src.channels, src.bit_depth.unwrap_or(16))
                    .map_err(|e| usb_failure("negotiate", e))?;
                let (clock, writer, mut render) = wire(fmt.rate, src.channels)?;
                let stream = device
                    .start(
                        src.sample_rate,
                        src.channels,
                        src.bit_depth.unwrap_or(16),
                        Box::new(move |out| render.fill(out)),
                    )
                    .map_err(|e| usb_failure("start", e))?;
                if stream.rate() != fmt.rate || stream.bits() != fmt.bits {
                    return Err(err(
                        ErrCode::SinkUnavailable,
                        "USB actual format differs from negotiation",
                    ));
                }
                let format = match (fmt.bits, fmt.slot_bytes) {
                    (16, 2) => SampleFormat::I16,
                    (24, 3) => SampleFormat::I24Packed,
                    (32, 4) | (24, 4) => SampleFormat::I32,
                    _ => {
                        return Err(err(
                            ErrCode::UnsupportedFormat,
                            "Noncanonical USB PCM format",
                        ))
                    }
                };
                return Ok(Self {
                    clock,
                    writer,
                    format: OutputFormat {
                        sample_rate: fmt.rate,
                        channels: src.channels,
                        sample_format: format,
                    },
                    rates: stream.rates().to_vec(),
                    kind: ActiveSink::UsbUac,
                    warning: None,
                    volume_warning: None,
                    sink: Sink::Usb(stream),
                });
            }
            let mut last = None;
            for api in [oboe::AudioApi::AAudio, oboe::AudioApi::OpenSLES] {
                let (clock, writer, render) = wire(src.sample_rate.max(48000), src.channels)?;
                match crate::oboe_output::OboeOut::open(render, src.channels as usize, api) {
                    Ok(o) => {
                        return Ok(Self {
                            clock,
                            writer,
                            format: OutputFormat {
                                sample_rate: o.rate,
                                channels: src.channels,
                                sample_format: SampleFormat::F32,
                            },
                            kind: o.kind,
                            rates: vec![],
                            warning: None,
                            volume_warning: None,
                            sink: Sink::Oboe(o),
                        })
                    }
                    Err(e) => last = Some(e),
                }
            }
            Err(last.unwrap_or_else(|| {
                err(ErrCode::SinkUnavailable, "Oboe could not open this device")
            }))
        }
        #[cfg(all(not(target_os = "android"), test))]
        {
            if requires_usb(mode, usb.is_some()) {
                return Err(err(ErrCode::UsbPermissionMissing, "No USB in host tests"));
            }
            let (clock, writer, mut render) = wire(src.sample_rate, src.channels)?;
            let n = (src.sample_rate / 100) as usize * src.channels as usize;
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                let mut buf = vec![0.; n];
                loop {
                    match rx.recv_timeout(std::time::Duration::from_millis(10)) {
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            render.fill(&mut buf);
                        }
                        _ => break,
                    }
                }
            });
            Ok(Self {
                clock,
                writer,
                format: OutputFormat {
                    sample_rate: src.sample_rate,
                    channels: src.channels,
                    sample_format: SampleFormat::F32,
                },
                kind: ActiveSink::OboeAAudio,
                rates: vec![],
                warning: None,
                volume_warning: None,
                sink: Sink::Test(tx),
            })
        }
        #[cfg(all(not(target_os = "android"), not(test)))]
        {
            let _ = (src, mode, usb);
            Err(err(
                ErrCode::SinkUnavailable,
                "Native output is available only on Android",
            ))
        }
    }
    pub fn faulted(&self) -> bool {
        self.clock.disconnected.load(Ordering::Acquire)
            || match &self.sink {
                #[cfg(target_os = "android")]
                Sink::Usb(u) => u.fault().is_some(),
                _ => false,
            }
    }
    pub fn completed_media_frames(&self) -> u64 {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u.completed_media_frames(),
            _ => self.clock.rendered.load(Ordering::Acquire),
        }
    }
    pub fn usb_fault(&self) -> Option<String> {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u.fault().map(ToString::to_string),
            _ => None,
        }
    }
    pub fn usb_diagnostics(&self) -> Option<crate::usb_stats::UsbDiagnostics> {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => Some(u.diagnostics()),
            _ => None,
        }
    }
    pub fn android_device_id(&self) -> Option<i32> {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Oboe(o) => o.device_id(),
            _ => None,
        }
    }
    pub fn xruns(&self) -> u64 {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Oboe(o) => o.xruns(),
            _ => 0,
        }
    }
    pub fn usb_valid_bits(&self) -> Option<u16> {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => Some(u16::from(u.bits())),
            _ => None,
        }
    }
    pub fn usb_volume_capability(&self) -> Option<&'static str> {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => Some(u.volume_capability()),
            _ => None,
        }
    }
    pub fn hardware_verified(&self) -> bool {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u.hardware_verified(),
            _ => false,
        }
    }
    pub fn safe_software_gain(&self, gain: f32) -> f32 {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => gain * u.digital_safety_scale(),
            _ => gain,
        }
    }
    pub fn unsafe_hardware_gain(&self) -> bool {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u.digital_safety_scale() == 0.,
            _ => false,
        }
    }
    pub fn hardware_note(&self) -> Option<String> {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u.volume_note(),
            _ => None,
        }
    }
    pub fn invalidate_hardware_verification(&mut self) {
        #[cfg(target_os = "android")]
        if let Sink::Usb(u) = &mut self.sink {
            u.invalidate_volume_verification();
        }
    }
    pub fn verify_hardware_volume(&mut self) -> Result<f32, E> {
        match &mut self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u
                .verify_volume()
                .map_err(|e| err(ErrCode::SinkUnavailable, format!("USB volume: {e}"))),
            _ => Err(err(
                ErrCode::SinkUnavailable,
                "Hardware volume not available on output",
            )),
        }
    }
    pub fn set_software_gain(&self, gain: f32, emergency: bool) {
        self.clock
            .volume_bits
            .store(gain.to_bits(), Ordering::Release);
        if emergency {
            self.clock.force_attenuate.store(true, Ordering::Release);
        }
    }
    pub fn can_write_hardware_gain(&self) -> bool {
        // A callback acknowledgement alone is not sufficient: queued unity
        // audio must leave the USB transport before the DAC can be changed.
        self.fade_down()
            && !self.faulted()
            && self.completed_media_frames() >= self.clock.rendered.load(Ordering::Acquire)
    }
    pub fn hardware_volume(&mut self, v: f32) -> Result<f32, E> {
        match &mut self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u
                .set_volume_linear(v)
                .map_err(|e| err(ErrCode::SinkUnavailable, format!("USB volume: {e}"))),
            _ => {
                let _ = v;
                Err(err(
                    ErrCode::SinkUnavailable,
                    "Hardware volume not available on output",
                ))
            }
        }
    }
    pub fn volume_db(&self) -> Option<f32> {
        match &self.sink {
            #[cfg(target_os = "android")]
            Sink::Usb(u) => u.volume_db(),
            _ => None,
        }
    }
    /// Returns true only after a callback acknowledges this pause.
    pub fn fade_down(&self) -> bool {
        let s = &self.clock;
        let active = s.wanted.swap(false, Ordering::AcqRel);
        // A stale quiet flag is not an acknowledgement: the callback may
        // have begun rendering since the last paused invocation.
        let epoch = if active {
            s.pause_epoch.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            s.pause_epoch.load(Ordering::Acquire)
        };
        // On USB the fade can already be in a submitted URB but not yet
        // delivered to the DAC. Allow the last media frames to complete before
        // releasing the interface; bound the wait for stalled devices.
        let until = std::time::Instant::now() + std::time::Duration::from_millis(85);
        while (s.paused_epoch.load(Ordering::Acquire) != epoch
            || self.completed_media_frames() < s.rendered.load(Ordering::Acquire))
            && std::time::Instant::now() < until
            && !self.faulted()
        {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        s.paused_epoch.load(Ordering::Acquire) == epoch
    }
}
