//! 큐 버퍼 추상화 — 정적/동적 버퍼를 동일한 인터페이스로 사용
//!
//! ```
//! // 정적: 컴파일 타임에 크기 확정 → 컴파일러가 modulo 최적화
//! let q = Queue::<u64, Static<u64, 1024>>::new();
//!
//! // 동적: 런타임에 크기 결정 → 같은 큐 코드, 다른 버퍼
//! let q = Queue::<u64, Dynamic<u64>>::new(1024);
//! ```

use std::mem::MaybeUninit;

pub trait Buffer<T>: Send + Sync {
    fn ptr(&self) -> *mut MaybeUninit<T>;
    fn cap(&self) -> u32;
}

// ── 정적 버퍼 (const generic) ──────────────────────────────
pub struct Static<T, const N: usize>(Box<[MaybeUninit<T>; N]>);

impl<T, const N: usize> Static<T, N> {
    pub fn new() -> Self {
        Self(Box::new(unsafe { MaybeUninit::<[MaybeUninit<T>; N]>::uninit().assume_init() }))
    }
}

impl<T: Send, const N: usize> Buffer<T> for Static<T, N> {
    #[inline(always)]
    fn ptr(&self) -> *mut MaybeUninit<T> { self.0.as_ptr() as *mut _ }
    #[inline(always)]
    fn cap(&self) -> u32 { N as u32 }
}

unsafe impl<T: Send, const N: usize> Sync for Static<T, N> {}

// ── 동적 버퍼 (런타임 크기) ────────────────────────────────
pub struct Dynamic<T> {
    ptr: *mut MaybeUninit<T>,
    cap: u32,
}

impl<T> Dynamic<T> {
    pub fn new(cap: u32) -> Self {
        let data: Box<[MaybeUninit<T>]> =
            (0..cap as usize).map(|_| MaybeUninit::uninit()).collect();
        Self { ptr: Box::into_raw(data) as *mut MaybeUninit<T>, cap }
    }
}

impl<T: Send> Buffer<T> for Dynamic<T> {
    #[inline(always)]
    fn ptr(&self) -> *mut MaybeUninit<T> { self.ptr }
    #[inline(always)]
    fn cap(&self) -> u32 { self.cap }
}

impl<T> Drop for Dynamic<T> {
    fn drop(&mut self) {
        unsafe {
            let layout = std::alloc::Layout::array::<MaybeUninit<T>>(self.cap as usize).unwrap();
            std::alloc::dealloc(self.ptr as *mut u8, layout);
        }
    }
}

unsafe impl<T: Send> Send for Dynamic<T> {}
unsafe impl<T: Send> Sync for Dynamic<T> {}
