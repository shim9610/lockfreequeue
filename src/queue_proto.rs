use std::mem::MaybeUninit;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

#[repr(C)]
pub struct Queue<T> {
    data: *mut MaybeUninit<T>,
    capacity: usize,
    mask: u32,
    _pad1: CacheLinePad,
    read: AtomicU32,
    _pad2: CacheLinePad,
    write: AtomicU32,
}

#[repr(C)]
struct CacheLinePad([u8; 60]);

impl<T> Queue<T> {
    pub fn new(capacity: usize) -> Queue<T> {
        let capacity = capacity.next_power_of_two();
        let data: Box<[MaybeUninit<T>]> = (0..capacity)
            .map(|_| MaybeUninit::uninit())
            .collect();
        let ptr = Box::into_raw(data) as *mut MaybeUninit<T>;

        Self {
            data: ptr,
            capacity,
            mask: (capacity - 1) as u32,
            _pad1: CacheLinePad([0; 60]),
            read: AtomicU32::new(0),
            _pad2: CacheLinePad([0; 60]),
            write: AtomicU32::new(0),
        }
    }

    pub fn split(self) -> (Producer<T>, Consumer<T>) {
        let inner = Arc::new(self);
        (
            Producer {
                inner: inner.clone(),
                cached_read: 0,
            },
            Consumer {
                inner,
                cached_write: 0,
            },
        )
    }
}

impl<T> Drop for Queue<T> {
    fn drop(&mut self) {
        let read = *self.read.get_mut();
        let write = *self.write.get_mut();
        let mut i = read;
        while i != write {
            unsafe { self.data.add((i & self.mask) as usize).drop_in_place(); }
            i = i.wrapping_add(1);
        }
        // 메모리 해제
        unsafe {
            let layout = std::alloc::Layout::array::<MaybeUninit<T>>(self.capacity).unwrap();
            std::alloc::dealloc(self.data as *mut u8, layout);
        }
    }
}

pub struct Producer<T> {
    inner: Arc<Queue<T>>,
    cached_read: u32,
}

impl<T> Producer<T> {
    #[inline]
    pub fn push(&mut self, data: T) -> bool {
        let write_ptr = self.inner.write.load(Ordering::Relaxed);
        let next = write_ptr.wrapping_add(1);

        if next & self.inner.mask == self.cached_read & self.inner.mask {
            self.cached_read = self.inner.read.load(Ordering::Acquire);
            if next & self.inner.mask == self.cached_read & self.inner.mask {
                return false;
            }
        }

        unsafe {
            self.inner.data
                .add((write_ptr & self.inner.mask) as usize)
                .write(MaybeUninit::new(data));
        }
        self.inner.write.store(next, Ordering::Release);
        true
    }
    #[inline]
    pub fn available(&self) -> u32 {
        let write = self.inner.write.load(Ordering::Relaxed);
        let read = self.inner.read.load(Ordering::Acquire);
        self.inner.mask.wrapping_sub(write.wrapping_sub(read)) 
    }

    #[inline]
    pub fn len(&self) -> u32 {
        let write = self.inner.write.load(Ordering::Relaxed);
        let read = self.inner.read.load(Ordering::Acquire);
        write.wrapping_sub(read)
    }
}

pub struct Consumer<T> {
    inner: Arc<Queue<T>>,
    cached_write: u32,
}

impl<T> Consumer<T> {
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        let read_ptr = self.inner.read.load(Ordering::Relaxed);

        if read_ptr == self.cached_write {
            self.cached_write = self.inner.write.load(Ordering::Acquire);
            if read_ptr == self.cached_write {
                return None;
            }
        }

        let val = unsafe {
            self.inner.data
                .add((read_ptr & self.inner.mask) as usize)
                .read()
                .assume_init()
        };
        self.inner.read.store(read_ptr.wrapping_add(1), Ordering::Release);
        Some(val)
    }
    #[inline]
    pub fn available(&self) -> u32 {
        let read = self.inner.read.load(Ordering::Relaxed);
        let write = self.inner.write.load(Ordering::Acquire);
        write.wrapping_sub(read)
    }

    #[inline]
    pub fn remaining(&self) -> u32 {
        let read = self.inner.read.load(Ordering::Relaxed);
        let write = self.inner.write.load(Ordering::Acquire);
        self.inner.mask.wrapping_sub(write.wrapping_sub(read))
    }
}

unsafe impl<T: Send> Send for Producer<T> {}
unsafe impl<T: Send> Send for Consumer<T> {}
unsafe impl<T: Send> Sync for Queue<T> {}