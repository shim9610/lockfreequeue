//! SPSC Lock-Free Queue — Buffer<T> 트레이트로 정적/동적 통합
//!
//! 4가지 모드 × 2가지 버퍼 = 같은 코드로 8가지 조합
//!
//! ```
//! use buffer::{Static, Dynamic};
//! // 정적 cached 큐
//! let (p, c) = queue::cached::Queue::<u64, Static<u64, 1024>>::new().split();
//! // 동적 cached 큐 — 같은 push/pop 코드
//! let (p, c) = queue::cached::Queue::<u64, Dynamic<u64>>::new(1024).split();
//! ```

use crate::buffer::{Buffer, Static, Dynamic};
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

// ============================================================
// 1. Basic — modulo, 캐싱 없음, 패딩 없음
// ============================================================
pub mod basic {
    use super::*;

    pub struct Queue<T, B: Buffer<T>> {
        buf: B,
        head: AtomicU32,
        tail: AtomicU32,
        _t: PhantomData<T>,
    }

    impl<T: Send, const N: usize> Queue<T, Static<T, N>> {
        pub fn new() -> Self {
            Self { buf: Static::new(), head: AtomicU32::new(0), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }
    impl<T: Send> Queue<T, Dynamic<T>> {
        pub fn new(cap: u32) -> Self {
            Self { buf: Dynamic::new(cap), head: AtomicU32::new(0), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }

    impl<T: Send, B: Buffer<T>> Queue<T, B> {
        pub fn split(self) -> (Producer<T, B>, Consumer<T, B>) {
            let inner = Arc::new(self);
            (Producer { inner: inner.clone() }, Consumer { inner })
        }
    }

    impl<T, B: Buffer<T>> Drop for Queue<T, B> {
        fn drop(&mut self) {
            let (mut h, t, cap) = (*self.head.get_mut(), *self.tail.get_mut(), self.buf.cap());
            while h != t {
                unsafe { self.buf.ptr().add((h % cap) as usize).drop_in_place(); }
                h = (h + 1) % cap;
            }
        }
    }

    pub struct Producer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>> }
    pub struct Consumer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>> }

    impl<T: Send, B: Buffer<T>> Producer<T, B> {
        #[inline]
        pub fn push(&mut self, data: T) -> bool {
            let tail = self.inner.tail.load(Ordering::Relaxed);
            let next = (tail + 1) % self.inner.buf.cap();
            if next == self.inner.head.load(Ordering::Acquire) { return false; }
            unsafe { self.inner.buf.ptr().add(tail as usize).write(MaybeUninit::new(data)); }
            self.inner.tail.store(next, Ordering::Release);
            true
        }
    }

    impl<T: Send, B: Buffer<T>> Consumer<T, B> {
        #[inline]
        pub fn pop(&mut self) -> Option<T> {
            let head = self.inner.head.load(Ordering::Relaxed);
            if head == self.inner.tail.load(Ordering::Acquire) { return None; }
            let val = unsafe { self.inner.buf.ptr().add(head as usize).read().assume_init() };
            self.inner.head.store((head + 1) % self.inner.buf.cap(), Ordering::Release);
            Some(val)
        }
    }

    unsafe impl<T: Send, B: Buffer<T>> Send for Producer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Send for Consumer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Sync for Queue<T, B> {}
}

// ============================================================
// 2. Padded — modulo, 캐싱 없음, 캐시라인 패딩
// ============================================================
pub mod padded {
    use super::*;

    #[repr(C)] struct Pad([u8; 60]);

    #[repr(C)]
    pub struct Queue<T, B: Buffer<T>> {
        buf: B,
        _pad1: Pad,
        head: AtomicU32,
        _pad2: Pad,
        tail: AtomicU32,
        _t: PhantomData<T>,
    }

    impl<T: Send, const N: usize> Queue<T, Static<T, N>> {
        pub fn new() -> Self {
            Self { buf: Static::new(), _pad1: Pad([0;60]), head: AtomicU32::new(0), _pad2: Pad([0;60]), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }
    impl<T: Send> Queue<T, Dynamic<T>> {
        pub fn new(cap: u32) -> Self {
            Self { buf: Dynamic::new(cap), _pad1: Pad([0;60]), head: AtomicU32::new(0), _pad2: Pad([0;60]), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }

    impl<T: Send, B: Buffer<T>> Queue<T, B> {
        pub fn split(self) -> (Producer<T, B>, Consumer<T, B>) {
            let inner = Arc::new(self);
            (Producer { inner: inner.clone() }, Consumer { inner })
        }
    }

    impl<T, B: Buffer<T>> Drop for Queue<T, B> {
        fn drop(&mut self) {
            let (mut h, t, cap) = (*self.head.get_mut(), *self.tail.get_mut(), self.buf.cap());
            while h != t {
                unsafe { self.buf.ptr().add((h % cap) as usize).drop_in_place(); }
                h = (h + 1) % cap;
            }
        }
    }

    pub struct Producer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>> }
    pub struct Consumer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>> }

    impl<T: Send, B: Buffer<T>> Producer<T, B> {
        #[inline]
        pub fn push(&mut self, data: T) -> bool {
            let tail = self.inner.tail.load(Ordering::Relaxed);
            let next = (tail + 1) % self.inner.buf.cap();
            if next == self.inner.head.load(Ordering::Acquire) { return false; }
            unsafe { self.inner.buf.ptr().add(tail as usize).write(MaybeUninit::new(data)); }
            self.inner.tail.store(next, Ordering::Release);
            true
        }
    }

    impl<T: Send, B: Buffer<T>> Consumer<T, B> {
        #[inline]
        pub fn pop(&mut self) -> Option<T> {
            let head = self.inner.head.load(Ordering::Relaxed);
            if head == self.inner.tail.load(Ordering::Acquire) { return None; }
            let val = unsafe { self.inner.buf.ptr().add(head as usize).read().assume_init() };
            self.inner.head.store((head + 1) % self.inner.buf.cap(), Ordering::Release);
            Some(val)
        }
    }

    unsafe impl<T: Send, B: Buffer<T>> Send for Producer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Send for Consumer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Sync for Queue<T, B> {}
}

// ============================================================
// 3. Cached — modulo, cached index, 캐시라인 패딩
// ============================================================
pub mod cached {
    use super::*;

    #[repr(C)] struct Pad([u8; 60]);

    #[repr(C)]
    pub struct Queue<T, B: Buffer<T>> {
        buf: B,
        _pad1: Pad,
        head: AtomicU32,
        _pad2: Pad,
        tail: AtomicU32,
        _t: PhantomData<T>,
    }

    impl<T: Send, const N: usize> Queue<T, Static<T, N>> {
        pub fn new() -> Self {
            Self { buf: Static::new(), _pad1: Pad([0;60]), head: AtomicU32::new(0), _pad2: Pad([0;60]), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }
    impl<T: Send> Queue<T, Dynamic<T>> {
        pub fn new(cap: u32) -> Self {
            Self { buf: Dynamic::new(cap), _pad1: Pad([0;60]), head: AtomicU32::new(0), _pad2: Pad([0;60]), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }

    impl<T: Send, B: Buffer<T>> Queue<T, B> {
        pub fn split(self) -> (Producer<T, B>, Consumer<T, B>) {
            let inner = Arc::new(self);
            (Producer { inner: inner.clone(), cached_head: 0 }, Consumer { inner, cached_tail: 0 })
        }
    }

    impl<T, B: Buffer<T>> Drop for Queue<T, B> {
        fn drop(&mut self) {
            let (mut h, t, cap) = (*self.head.get_mut(), *self.tail.get_mut(), self.buf.cap());
            while h != t {
                unsafe { self.buf.ptr().add((h % cap) as usize).drop_in_place(); }
                h = (h + 1) % cap;
            }
        }
    }

    pub struct Producer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>>, cached_head: u32 }
    pub struct Consumer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>>, cached_tail: u32 }

    impl<T: Send, B: Buffer<T>> Producer<T, B> {
        #[inline]
        pub fn push(&mut self, data: T) -> bool {
            let tail = self.inner.tail.load(Ordering::Relaxed);
            let next = (tail + 1) % self.inner.buf.cap();
            if next == self.cached_head {
                self.cached_head = self.inner.head.load(Ordering::Acquire);
                if next == self.cached_head { return false; }
            }
            unsafe { self.inner.buf.ptr().add(tail as usize).write(MaybeUninit::new(data)); }
            self.inner.tail.store(next, Ordering::Release);
            true
        }
    }

    impl<T: Send, B: Buffer<T>> Consumer<T, B> {
        #[inline]
        pub fn pop(&mut self) -> Option<T> {
            let head = self.inner.head.load(Ordering::Relaxed);
            if head == self.cached_tail {
                self.cached_tail = self.inner.tail.load(Ordering::Acquire);
                if head == self.cached_tail { return None; }
            }
            let val = unsafe { self.inner.buf.ptr().add(head as usize).read().assume_init() };
            self.inner.head.store((head + 1) % self.inner.buf.cap(), Ordering::Release);
            Some(val)
        }
    }

    unsafe impl<T: Send, B: Buffer<T>> Send for Producer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Send for Consumer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Sync for Queue<T, B> {}
}

// ============================================================
// 4. Masked — 비트마스킹, cached index, 캐시라인 패딩
// ============================================================
pub mod masked {
    use super::*;

    #[repr(C)] struct Pad([u8; 60]);

    #[repr(C)]
    pub struct Queue<T, B: Buffer<T>> {
        buf: B,
        mask: u32,
        _pad1: Pad,
        head: AtomicU32,
        _pad2: Pad,
        tail: AtomicU32,
        _t: PhantomData<T>,
    }

    impl<T: Send, const N: usize> Queue<T, Static<T, N>> {
        pub fn new() -> Self {
            assert!(N.is_power_of_two());
            Self { buf: Static::new(), mask: (N - 1) as u32, _pad1: Pad([0;60]), head: AtomicU32::new(0), _pad2: Pad([0;60]), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }
    impl<T: Send> Queue<T, Dynamic<T>> {
        pub fn new(cap: u32) -> Self {
            let cap = cap.next_power_of_two();
            Self { buf: Dynamic::new(cap), mask: cap - 1, _pad1: Pad([0;60]), head: AtomicU32::new(0), _pad2: Pad([0;60]), tail: AtomicU32::new(0), _t: PhantomData }
        }
    }

    impl<T: Send, B: Buffer<T>> Queue<T, B> {
        pub fn split(self) -> (Producer<T, B>, Consumer<T, B>) {
            let inner = Arc::new(self);
            (Producer { inner: inner.clone(), cached_head: 0 }, Consumer { inner, cached_tail: 0 })
        }
    }

    impl<T, B: Buffer<T>> Drop for Queue<T, B> {
        fn drop(&mut self) {
            let (mut h, t) = (*self.head.get_mut(), *self.tail.get_mut());
            while h != t {
                unsafe { self.buf.ptr().add((h & self.mask) as usize).drop_in_place(); }
                h = h.wrapping_add(1);
            }
        }
    }

    pub struct Producer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>>, cached_head: u32 }
    pub struct Consumer<T, B: Buffer<T>> { inner: Arc<Queue<T, B>>, cached_tail: u32 }

    impl<T: Send, B: Buffer<T>> Producer<T, B> {
        #[inline]
        pub fn push(&mut self, data: T) -> bool {
            let tail = self.inner.tail.load(Ordering::Relaxed);
            let next = tail.wrapping_add(1);
            if (next & self.inner.mask) == (self.cached_head & self.inner.mask) {
                self.cached_head = self.inner.head.load(Ordering::Acquire);
                if (next & self.inner.mask) == (self.cached_head & self.inner.mask) { return false; }
            }
            unsafe { self.inner.buf.ptr().add((tail & self.inner.mask) as usize).write(MaybeUninit::new(data)); }
            self.inner.tail.store(next, Ordering::Release);
            true
        }
    }

    impl<T: Send, B: Buffer<T>> Consumer<T, B> {
        #[inline]
        pub fn pop(&mut self) -> Option<T> {
            let head = self.inner.head.load(Ordering::Relaxed);
            if head == self.cached_tail {
                self.cached_tail = self.inner.tail.load(Ordering::Acquire);
                if head == self.cached_tail { return None; }
            }
            let val = unsafe { self.inner.buf.ptr().add((head & self.inner.mask) as usize).read().assume_init() };
            self.inner.head.store(head.wrapping_add(1), Ordering::Release);
            Some(val)
        }
    }

    unsafe impl<T: Send, B: Buffer<T>> Send for Producer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Send for Consumer<T, B> {}
    unsafe impl<T: Send, B: Buffer<T>> Sync for Queue<T, B> {}
}
