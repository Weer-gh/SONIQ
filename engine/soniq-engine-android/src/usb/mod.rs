//! USB Audio Class PCM output. Descriptor/rate/packing logic is platform independent.
//! No USB enumeration by native code: only the fd Android explicitly authorized is wrapped.
mod descriptor;
mod pcm;
#[cfg(target_os = "android")]
mod transport;
mod volume;
pub use descriptor::UsbFormat;
#[cfg(target_os = "android")]
pub use transport::{UsbDevice, UsbStream};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsbError {
    MalformedDescriptor,
    Unsupported,
    UnsupportedSpeed {
        libusb: i32,
        kernel: Option<i32>,
    },
    ActiveConfiguration {
        active: i32,
        advertised: Vec<u8>,
    },
    NoPcmAlternates {
        config: u8,
        interfaces: String,
    },
    Stage {
        name: &'static str,
        cause: Box<UsbError>,
    },
    NoRate,
    Permission,
    Disconnected,
    Transport(i32),
    Transfer {
        endpoint: u8,
        status: i32,
    },
    Packet {
        endpoint: u8,
        index: usize,
        status: i32,
    },
    ShortPacket {
        index: usize,
        expected: u32,
        actual: u32,
    },
    InvalidFeedback,
    InvalidVolume,
}
impl UsbError {
    pub(crate) fn at(self, name: &'static str) -> Self {
        Self::Stage {
            name,
            cause: Box::new(self),
        }
    }
    pub(crate) fn cause(&self) -> &Self {
        match self {
            Self::Stage { cause, .. } => cause.cause(),
            other => other,
        }
    }
}
impl std::fmt::Display for UsbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stage { name, cause } => write!(f, "{name}: {cause}"),
            Self::UnsupportedSpeed { libusb, kernel } => write!(f, "unsupported/unreported bus speed (libusb={libusb}, kernel={kernel:?})"),
            Self::ActiveConfiguration { active, advertised } => write!(f, "active configuration {active} absent from advertised configurations {advertised:?}"),
            Self::NoPcmAlternates { config, interfaces } => write!(f, "configuration {config} has no supported PCM OUT alternate ({interfaces})"),
            _ => write!(f, "USB: {:?}", self),
        }
    }
}
impl std::error::Error for UsbError {}
#[cfg(test)]
mod tests;
