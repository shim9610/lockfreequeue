//! Bounded, single-consumer ring using per-slot sequence numbers.
//!
//! CAS reserves a slot; a separate Release store publishes the initialized value.
//! No allocation, epoch pin, or reference-count update occurs on push/pop.
//! A producer paused after reservation can block FIFO consumption: this is NOT
//! a claim of formal lock-freedom. `Pending` exposes that state explicitly.
//! Based on the per-slot sequence technique in Dmitry Vyukov's bounded queue:
//! <https://www.1024cores.net/home/lock-free-algorithms/queues/bounded-mpmc-queue>

use crate::Padded;
use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Slot<T> {
    sequence: AtomicUsize,
    value: UnsafeCell<MaybeUninit<T>>,
}

struct Ring<T, const N: usize> {
    head: Padded<AtomicUsize>,
    tail: Padded<AtomicUsize>,
    slots: Box<[Slot<T>]>,
}

// SAFETY: CAS gives one producer exclusive ownership of a slot. The consumer
// reads only after its publication Acquire, then releases it for reuse.
unsafe impl<T: Send, const N: usize> Sync for Ring<T, N> {}

pub struct Producer<T, const N: usize> {
    ring: Arc<Ring<T, N>>,
}

/// Not clonable: only this handle may advance the consumer position.
pub struct Consumer<T, const N: usize> {
    ring: Arc<Ring<T, N>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PopError {
    Empty,
    /// The next FIFO slot was reserved, but its producer has not published it.
    Pending,
}

pub fn channel<T: Send, const N: usize>() -> (Producer<T, N>, Consumer<T, N>) {
    channel_at(0)
}

fn channel_at<T: Send, const N: usize>(start: usize) -> (Producer<T, N>, Consumer<T, N>) {
    assert!(N >= 2 && N.is_power_of_two() && N <= isize::MAX as usize / 2);
    assert_eq!(start & (N - 1), 0);
    let ring = Arc::new(Ring {
        head: Padded(AtomicUsize::new(start)),
        tail: Padded(AtomicUsize::new(start)),
        slots: (0..N)
            .map(|i| Slot {
                sequence: AtomicUsize::new(start.wrapping_add(i)),
                value: UnsafeCell::new(MaybeUninit::uninit()),
            })
            .collect(),
    });
    (Producer { ring: ring.clone() }, Consumer { ring })
}

impl<T, const N: usize> Clone for Producer<T, N> {
    fn clone(&self) -> Self {
        Self {
            ring: self.ring.clone(),
        }
    }
}

impl<T, const N: usize> Producer<T, N> {
    /// Returns the original value when there is no reusable slot.
    pub fn try_push(&self, value: T) -> Result<(), T> {
        let Some(position) = self.reserve() else {
            return Err(value);
        };
        // Nothing between reserve and publish allocates or calls user code.
        // SAFETY: this successful reservation belongs exclusively to this call.
        unsafe { self.publish(position, value) };
        Ok(())
    }

    fn reserve(&self) -> Option<usize> {
        let mut position = self.ring.tail.0.load(Ordering::Relaxed);
        loop {
            let slot = &self.ring.slots[position & (N - 1)];
            let sequence = slot.sequence.load(Ordering::Acquire);
            let difference = sequence.wrapping_sub(position) as isize;
            if difference == 0 {
                match self.ring.tail.0.compare_exchange_weak(
                    position,
                    position.wrapping_add(1),
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => return Some(position),
                    Err(actual) => position = actual,
                }
            } else if difference < 0 {
                return None;
            } else {
                position = self.ring.tail.0.load(Ordering::Relaxed);
            }
        }
    }

    unsafe fn publish(&self, position: usize, value: T) {
        let slot = &self.ring.slots[position & (N - 1)];
        // SAFETY: caller owns this reservation; consumer cannot read it yet.
        unsafe { (*slot.value.get()).write(value) };
        slot.sequence
            .store(position.wrapping_add(1), Ordering::Release);
    }
}

impl<T, const N: usize> Consumer<T, N> {
    pub fn try_pop(&mut self) -> Result<T, PopError> {
        let position = self.ring.head.0.load(Ordering::Relaxed);
        let slot = &self.ring.slots[position & (N - 1)];
        if slot.sequence.load(Ordering::Acquire) != position.wrapping_add(1) {
            return if self.ring.tail.0.load(Ordering::Relaxed) == position {
                Err(PopError::Empty)
            } else {
                Err(PopError::Pending)
            };
        }
        // SAFETY: publication was acquired; there is exactly one consumer.
        let value = unsafe { (*slot.value.get()).assume_init_read() };
        self.ring
            .head
            .0
            .store(position.wrapping_add(1), Ordering::Relaxed);
        slot.sequence
            .store(position.wrapping_add(N), Ordering::Release);
        Ok(value)
    }
}

impl<T, const N: usize> Drop for Ring<T, N> {
    fn drop(&mut self) {
        // Last Arc: no push/pop can overlap this exclusive destruction.
        let mut position = *self.head.0.get_mut();
        let tail = *self.tail.0.get_mut();
        while position != tail {
            let slot = &mut self.slots[position & (N - 1)];
            if *slot.sequence.get_mut() == position.wrapping_add(1) {
                // SAFETY: published and unconsumed; each slot is visited once.
                unsafe { slot.value.get_mut().assume_init_drop() };
            }
            position = position.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_publication_does_not_expose_an_unwritten_slot() {
        let (p, mut c) = channel::<String, 4>();
        let first = p.reserve().unwrap(); // producer 1 is paused here
        p.clone().try_push("second".into()).unwrap();
        assert_eq!(c.try_pop(), Err(PopError::Pending));
        // SAFETY: the test owns the outstanding first reservation.
        unsafe { p.publish(first, "first".into()) };
        assert_eq!(c.try_pop().unwrap(), "first");
        assert_eq!(c.try_pop().unwrap(), "second");
        assert_eq!(c.try_pop(), Err(PopError::Empty));
    }

    #[test]
    fn sequence_numbers_cross_usize_wrap() {
        let (p, mut c) = channel_at::<usize, 4>(usize::MAX - 3);
        for batch in 0..4 {
            for i in 0..4 {
                p.try_push(batch * 4 + i).unwrap();
            }
            assert!(p.try_push(99).is_err());
            for i in 0..4 {
                assert_eq!(c.try_pop(), Ok(batch * 4 + i));
            }
            assert_eq!(c.try_pop(), Err(PopError::Empty));
        }
    }
}
