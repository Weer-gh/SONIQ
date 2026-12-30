//! A bounded fd source. On Unix pread keeps the Android provider's cursor untouched
//! even though dup() shares its open file description.
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};
use symphonia::core::io::MediaSource;

pub struct Window {
    file: File,
    start: u64,
    len: Option<u64>,
    pos: u64,
    seekable: bool,
}
impl Window {
    pub fn new(file: File, start: u64, len: Option<u64>) -> io::Result<Self> {
        let meta = file.metadata()?;
        let regular = meta.is_file();
        if regular && (start > meta.len() || len.is_some_and(|l| l > meta.len() - start)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "source subsection exceeds file",
            ));
        }
        if !regular && start != 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "non-seekable provider with nonzero start",
            ));
        }
        Ok(Self {
            file,
            start,
            len: len.or(if regular {
                Some(meta.len() - start)
            } else {
                None
            }),
            pos: 0,
            seekable: regular,
        })
    }
}
impl MediaSource for Window {
    fn is_seekable(&self) -> bool {
        self.seekable
    }
    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}
impl Read for Window {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let allowed = self
            .len
            .map(|l| l.saturating_sub(self.pos).min(buf.len() as u64) as usize)
            .unwrap_or(buf.len());
        let target = &mut buf[..allowed];
        if target.is_empty() {
            return Ok(0);
        }
        let n = if self.seekable {
            let at = self
                .start
                .checked_add(self.pos)
                .ok_or_else(|| io::Error::other("source offset overflow"))?;
            #[cfg(unix)]
            {
                self.file.read_at(target, at)?
            }
            #[cfg(not(unix))]
            {
                self.file.seek(SeekFrom::Start(at))?;
                self.file.read(target)?
            }
        } else {
            self.file.read(target)?
        };
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}
impl Seek for Window {
    fn seek(&mut self, whence: SeekFrom) -> io::Result<u64> {
        if !self.seekable {
            return Err(io::Error::from(io::ErrorKind::Unsupported));
        }
        let pos = match whence {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.len.and_then(|l| l.checked_add_signed(n)),
        }
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid seek"))?;
        self.pos = pos;
        Ok(pos)
    }
}
