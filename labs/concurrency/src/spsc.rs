//! A small, audited baseline adapted from the original `cached`/`masked` queue.
//! Fixed power-of-two capacity, padded indices, producer/consumer-local caches.
//! N - 1 usable slots, matching the original ring's empty/full convention.

use crate::Padded;
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Ring<T, const N: usize> {
    head: Padded<AtomicUsize>,
    tail: Padded<AtomicUsize>,
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
}

// SAFETY: one Producer, one Consumer; Release/Acquire transfers slot ownership.
unsafe impl<T: Send, const N: usize> Sync for Ring<T, N> {}

pub struct Producer<T, const N: usize> {
    ring: Arc<Ring<T, N>>,
    cached_head: usize,
}

pub struct Consumer<T, const N: usize> {
    ring: Arc<Ring<T, N>>,
    cached_tail: usize,
}

pub fn channel<T: Send, const N: usize>() -> (Producer<T, N>, Consumer<T, N>) {
    assert!(N >= 2 && N.is_power_of_two());
    let ring = Arc::new(Ring {
        head: Padded(AtomicUsize::new(0)),
        tail: Padded(AtomicUsize::new(0)),
        slots: (0..N)
            .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
            .collect(),
    });
    (
        Producer {
            ring: ring.clone(),
            cached_head: 0,
        },
        Consumer {
            ring,
            cached_tail: 0,
        },
    )
}

impl<T, const N: usize> Producer<T, N> {
    pub fn try_push(&mut self, value: T) -> Result<(), T> {
        let tail = self.ring.tail.0.load(Ordering::Relaxed);
        let next = (tail + 1) & (N - 1);
        if next == self.cached_head {
            self.cached_head = self.ring.head.0.load(Ordering::Acquire);
            if next == self.cached_head {
                return Err(value);
            }
        }
        // SAFETY: sole producer and the consumer has released this slot.
        unsafe { (*self.ring.slots[tail].get()).write(value) };
        self.ring.tail.0.store(next, Ordering::Release);
        Ok(())
    }
}

impl<T, const N: usize> Consumer<T, N> {
    pub fn try_pop(&mut self) -> Option<T> {
        let head = self.ring.head.0.load(Ordering::Relaxed);
        if head == self.cached_tail {
            self.cached_tail = self.ring.tail.0.load(Ordering::Acquire);
            if head == self.cached_tail {
                return None;
            }
        }
        // SAFETY: sole consumer, observing the producer's publication.
        let value = unsafe { (*self.ring.slots[head].get()).assume_init_read() };
        self.ring
            .head
            .0
            .store((head + 1) & (N - 1), Ordering::Release);
        Some(value)
    }
}

impl<T, const N: usize> Drop for Ring<T, N> {
    fn drop(&mut self) {
        let mut head = *self.head.0.get_mut();
        let tail = *self.tail.0.get_mut();
        while head != tail {
            // SAFETY: last Arc, initialized slots between head and tail only.
            unsafe { self.slots[head].get_mut().assume_init_drop() };
            head = (head + 1) & (N - 1);
        }
    }
}
