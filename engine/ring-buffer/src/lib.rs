//! Single writer, single reader PCM FIFO. Generation-tagged atomic slots allow the
//! producer to discard unread samples without waiting for the real-time thread.
#![forbid(unsafe_code)]
use std::{
    cell::Cell,
    marker::PhantomData,
    sync::{
        atomic::{
            AtomicU64,
            Ordering::{Acquire, Relaxed, Release},
        },
        Arc,
    },
};
#[repr(align(64))]
struct Cursor(AtomicU64);
struct Ring {
    slots: Box<[AtomicU64]>,
    mask: usize,
    capacity: u32,
    head: Cursor,
    tail: Cursor,
}
pub struct Producer {
    ring: Arc<Ring>,
    single: PhantomData<Cell<()>>,
}
pub struct Consumer {
    ring: Arc<Ring>,
    single: PhantomData<Cell<()>>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingError {
    InvalidCapacity,
    OutOfMemory,
}
impl std::fmt::Display for RingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PCM ring: {:?}", self)
    }
}
impl std::error::Error for RingError {}
fn pack(g: u32, i: u32) -> u64 {
    ((g as u64) << 32) | i as u64
}
fn gen(v: u64) -> u32 {
    (v >> 32) as u32
}
fn occupied(head: u64, tail: u64) -> u32 {
    (head as u32).wrapping_sub(if gen(tail) == gen(head) {
        tail as u32
    } else {
        0
    })
}
pub fn pcm_ring(capacity_samples: usize) -> Result<(Producer, Consumer), RingError> {
    if capacity_samples == 0 || capacity_samples > 1 << 24 {
        return Err(RingError::InvalidCapacity);
    }
    let physical = capacity_samples.next_power_of_two();
    let mut slots = Vec::new();
    slots
        .try_reserve_exact(physical)
        .map_err(|_| RingError::OutOfMemory)?;
    slots.resize_with(physical, || AtomicU64::new(0));
    let r = Arc::new(Ring {
        slots: slots.into_boxed_slice(),
        mask: physical - 1,
        capacity: capacity_samples as u32,
        head: Cursor(AtomicU64::new(0)),
        tail: Cursor(AtomicU64::new(0)),
    });
    Ok((
        Producer {
            ring: r.clone(),
            single: PhantomData,
        },
        Consumer {
            ring: r,
            single: PhantomData,
        },
    ))
}
impl Producer {
    pub fn capacity(&self) -> usize {
        self.ring.capacity as usize
    }
    pub fn generation(&self) -> u32 {
        gen(self.ring.head.0.load(Relaxed))
    }
    pub fn available_samples(&self) -> usize {
        occupied(
            self.ring.head.0.load(Relaxed),
            self.ring.tail.0.load(Acquire),
        ) as usize
    }
    pub fn free_samples(&self) -> usize {
        self.capacity().saturating_sub(self.available_samples())
    }
    pub fn needs_refill(&self, watermark_samples: usize) -> bool {
        self.available_samples() <= watermark_samples.min(self.capacity())
    }
    pub fn write(&mut self, src: &[f32]) -> usize {
        let r = &self.ring;
        let head = r.head.0.load(Relaxed);
        let g = gen(head);
        let h = head as u32;
        let n = src.len().min(
            r.capacity
                .saturating_sub(occupied(head, r.tail.0.load(Acquire))) as usize,
        );
        for (i, s) in src.iter().take(n).enumerate() {
            r.slots[(h.wrapping_add(i as u32) as usize) & r.mask]
                .store(pack(g, s.to_bits()), Relaxed);
        }
        r.head.0.store(pack(g, h.wrapping_add(n as u32)), Release);
        n
    }
    /// Constant time; slots from the old timeline can immediately be overwritten.
    pub fn clear(&mut self) -> u32 {
        let g = self.generation().wrapping_add(1);
        self.ring.head.0.store(pack(g, 0), Release);
        g
    }
}
impl Consumer {
    pub fn generation(&self) -> u32 {
        gen(self.ring.head.0.load(Acquire))
    }
    pub fn available_samples(&self) -> usize {
        occupied(
            self.ring.head.0.load(Acquire),
            self.ring.tail.0.load(Relaxed),
        )
        .min(self.ring.capacity) as usize
    }
    /// Returns only valid samples. Remaining destination elements are untouched.
    pub fn read(&mut self, dst: &mut [f32]) -> usize {
        let r = &self.ring;
        let head = r.head.0.load(Acquire);
        let tail = r.tail.0.load(Relaxed);
        let g = gen(head);
        let t = if gen(tail) == g { tail as u32 } else { 0 };
        let n = dst
            .len()
            .min((head as u32).wrapping_sub(t).min(r.capacity) as usize);
        for (i, s) in dst.iter_mut().take(n).enumerate() {
            let item = r.slots[(t.wrapping_add(i as u32) as usize) & r.mask].load(Relaxed);
            if gen(item) != g {
                dst[..i].fill(0.0);
                return 0;
            }
            *s = f32::from_bits(item as u32);
        }
        if gen(r.head.0.load(Acquire)) != g {
            dst[..n].fill(0.0);
            return 0;
        }
        r.tail.0.store(pack(g, t.wrapping_add(n as u32)), Release);
        n
    }
    pub fn read_or_silence(&mut self, dst: &mut [f32]) -> usize {
        let n = self.read(dst);
        dst[n..].fill(0.);
        n
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finite_and_wrap() {
        let (mut p, mut c) = pcm_ring(3).unwrap();
        assert_eq!(p.write(&[1., 2., 3., 4.]), 3);
        assert!(!p.needs_refill(2));
        let mut x = [0.; 2];
        assert_eq!(c.read(&mut x), 2);
        assert_eq!(x, [1., 2.]);
        assert_eq!(p.write(&[4., 5.]), 2);
        let mut y = [0.; 4];
        assert_eq!(c.read_or_silence(&mut y), 3);
        assert_eq!(y, [3., 4., 5., 0.]);
    }
    #[test]
    fn clear_immediately_reuses_full_buffer() {
        let (mut p, mut c) = pcm_ring(2).unwrap();
        p.write(&[1., 2.]);
        assert_eq!(p.clear(), 1);
        assert_eq!(c.available_samples(), 0);
        p.write(&[-0., f32::from_bits(1)]);
        let mut y = [0.; 2];
        assert_eq!(c.read(&mut y), 2);
        assert_eq!(y.map(f32::to_bits), [(-0f32).to_bits(), 1]);
    }
    #[test]
    fn threaded_fifo() {
        let (mut p, mut c) = pcm_ring(31).unwrap();
        let worker = std::thread::spawn(move || {
            for i in 0..20000 {
                while p.write(&[i as f32]) == 0 {
                    std::thread::yield_now()
                }
            }
        });
        let mut next = 0;
        let mut chunk = [0.; 11];
        while next < 20000 {
            let n = c.read(&mut chunk);
            for &v in &chunk[..n] {
                assert_eq!(v, next as f32);
                next += 1
            }
            if n == 0 {
                std::thread::yield_now()
            }
        }
        worker.join().unwrap();
    }
    #[test]
    fn counter_wrap() {
        let (mut p, mut c) = pcm_ring(3).unwrap();
        let at = pack(5, u32::MAX - 1);
        p.ring.head.0.store(at, Relaxed);
        p.ring.tail.0.store(at, Relaxed);
        assert_eq!(p.write(&[1., 2., 3.]), 3);
        let mut dst = [0.; 3];
        assert_eq!(c.read(&mut dst), 3);
        assert_eq!(dst, [1., 2., 3.]);
    }
    #[test]
    fn invalid_capacity() {
        assert!(pcm_ring(0).is_err());
        assert!(pcm_ring(usize::MAX).is_err());
    }
}
#[cfg(test)]
mod race_tests {
    use super::*;
    #[test]
    fn clearing_never_mixes_timelines() {
        let (mut p, mut c) = pcm_ring(257).unwrap();
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let w = std::thread::spawn(move || {
            for era in 1..8192 {
                p.clear();
                let data = [era as f32; 257];
                p.write(&data);
                std::thread::yield_now();
            }
            flag.store(true, Release)
        });
        let mut block = [0.; 33];
        loop {
            let n = c.read(&mut block);
            if n != 0 {
                assert!(block[..n].iter().all(|v| *v == block[0]));
            } else if done.load(Acquire) && c.available_samples() == 0 {
                break;
            } else {
                std::thread::yield_now()
            }
        }
        w.join().unwrap();
    }
}
