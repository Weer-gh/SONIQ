//! USB Audio Class PCM output. Descriptor/rate/packing logic is platform independent.
//! No USB enumeration by native code: only the fd Android explicitly authorized is wrapped.
mod descriptor;
mod pcm;
#[cfg(target_os = "android")]
mod transport;
pub use descriptor::UsbFormat;
#[cfg(target_os = "android")]
pub use transport::{UsbDevice, UsbStream};
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsbError {
    MalformedDescriptor,
    Unsupported,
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
impl std::fmt::Display for UsbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "USB: {:?}", self)
    }
}
impl std::error::Error for UsbError {}
#[cfg(test)]
mod tests;
