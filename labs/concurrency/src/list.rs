//! A singly linked, front-inserted list for studying Crossbeam's mechanisms.
//!
//! Each linked node owns ONE structural reference, transferred between head and
//! predecessor on insertion/unlink. Entries add explicit references. A Guard
//! protects transient reads without incrementing each visited node's count.
//! Zero references schedules destruction; epoch decides when it is safe.
//!
//! Only a marked prefix can be helped out. This is deliberately not a sorted
//! list, arbitrary-position deletion algorithm, or a copy of SkipMap.

use crossbeam_epoch::{Atomic, Collector, Guard, LocalHandle, Owned, Shared};
use std::ops::Deref;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering, fence};

#[derive(Default)]
pub struct Stats {
    allocated: AtomicUsize,
    retired: AtomicUsize,
    finalized: AtomicUsize,
}

impl Stats {
    /// (allocations, zero-ref retirements, actual destructors)
    pub fn counts(&self) -> (usize, usize, usize) {
        (
            self.allocated.load(Ordering::Relaxed),
            self.retired.load(Ordering::Relaxed),
            self.finalized.load(Ordering::Relaxed),
        )
    }
}

struct Node<T> {
    value: T,
    next: Atomic<Node<T>>,
    removed: AtomicBool,
    refs: AtomicUsize,
    stats: Arc<Stats>,
}

impl<T> Drop for Node<T> {
    fn drop(&mut self) {
        self.stats.finalized.fetch_add(1, Ordering::Relaxed);
        // Atomic::drop does not free next. Its structural reference belongs
        // to the live list, not to this retired node's stale pointer bits.
    }
}

fn try_retain<T>(node: &Node<T>) -> bool {
    let mut refs = node.refs.load(Ordering::Relaxed);
    loop {
        if refs == 0 {
            return false;
        } // never resurrect a retired node
        if refs >= isize::MAX as usize {
            std::process::abort();
        }
        match node
            .refs
            .compare_exchange_weak(refs, refs + 1, Ordering::Relaxed, Ordering::Relaxed)
        {
            Ok(_) => return true,
            Err(actual) => refs = actual,
        }
    }
}

/// Caller owns one structural/entry reference and uses the node's collector.
unsafe fn release<T: Send + Sync + 'static>(ptr: Shared<'_, Node<T>>, guard: &Guard) {
    // SAFETY: the owned reference and guard both keep this address allocated.
    let node = unsafe { ptr.deref() };
    if node.refs.fetch_sub(1, Ordering::Release) == 1 {
        fence(Ordering::Acquire);
        node.stats.retired.fetch_add(1, Ordering::Relaxed);
        // SAFETY: no owning references remain. Existing readers are pinned
        // in this collector; nodes are never reinserted or resurrected.
        unsafe { guard.defer_destroy(ptr) };
    }
}

pub struct List<T: Send + Sync + 'static> {
    head: Atomic<Node<T>>,
    collector: Collector,
    stats: Arc<Stats>,
}

impl<T: Send + Sync + 'static> Default for List<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Send + Sync + 'static> List<T> {
    pub fn new() -> Self {
        Self {
            head: Atomic::null(),
            collector: Collector::new(),
            stats: Arc::default(),
        }
    }

    pub fn register(&self) -> LocalHandle {
        self.collector.register()
    }

    pub fn stats(&self) -> Arc<Stats> {
        self.stats.clone()
    }

    fn check_guard(&self, guard: &Guard) {
        // Mixing collectors would make the safe interface unsound.
        assert_eq!(
            guard.collector(),
            Some(&self.collector),
            "pin this list's collector"
        );
    }

    pub fn push_front(&self, value: T, guard: &Guard) {
        self.check_guard(guard);
        self.stats.allocated.fetch_add(1, Ordering::Relaxed);
        let mut new = Owned::new(Node {
            value,
            next: Atomic::null(),
            removed: AtomicBool::new(false),
            refs: AtomicUsize::new(1),
            stats: self.stats.clone(),
        });
        let mut head = self.head.load(Ordering::Acquire, guard);
        loop {
            // Unpublished allocation: the writer still owns it exclusively.
            new.next.store(head, Ordering::Relaxed);
            match self
                .head
                .compare_exchange(head, new, Ordering::AcqRel, Ordering::Acquire, guard)
            {
                Ok(_) => return,
                Err(error) => {
                    head = error.current;
                    new = error.new;
                }
            }
        }
    }

    /// Marks the observed head. It may become an interior node if a push races.
    pub fn mark_front(&self, guard: &Guard) -> bool {
        self.check_guard(guard);
        let head = self.head.load(Ordering::Acquire, guard);
        // SAFETY: pin preceded the shared load; no reference count needed.
        unsafe { head.as_ref() }.is_some_and(|node| {
            node.removed
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        })
    }

    /// Physically detaches marked heads; does not wait for their destructors.
    pub fn unlink_removed(&self, guard: &Guard) -> usize {
        self.check_guard(guard);
        let mut unlinked = 0;
        loop {
            let head = self.head.load(Ordering::Acquire, guard);
            // SAFETY: this collector's guard protects the loaded node.
            let Some(node) = (unsafe { head.as_ref() }) else {
                break;
            };
            if !node.removed.load(Ordering::Acquire) {
                break;
            }
            let next = node.next.load(Ordering::Relaxed, guard);
            if self
                .head
                .compare_exchange(head, next, Ordering::AcqRel, Ordering::Acquire, guard)
                .is_ok()
            {
                // next's structural reference moves from predecessor to head.
                // SAFETY: only the successful unlink releases head's reference.
                unsafe { release(head, guard) };
                unlinked += 1;
            }
        }
        unlinked
    }

    /// Acquires an owning entry for the observed head, unless it is marked.
    /// Unlike a borrowed iteration item, an Entry may outlive this guard/list.
    pub fn front_entry(&self, guard: &Guard) -> Option<Entry<T>> {
        self.check_guard(guard);
        loop {
            let head = self.head.load(Ordering::Acquire, guard);
            // SAFETY: guard was pinned before reading head.
            let node = unsafe { head.as_ref() }?;
            if node.removed.load(Ordering::Acquire) {
                return None;
            }
            if try_retain(node) {
                return Some(Entry {
                    // SAFETY: as_ref established non-null; owning ref acquired.
                    node: unsafe { NonNull::new_unchecked(head.as_raw().cast_mut()) },
                    collector: self.collector.clone(),
                });
            }
        }
    }

    /// Weakly consistent traversal: concurrent changes do not form a snapshot.
    pub fn iter<'g>(&'g self, guard: &'g Guard) -> Iter<'g, T> {
        self.check_guard(guard);
        Iter {
            next: self.head.load(Ordering::Acquire, guard),
            guard,
        }
    }

    pub fn clear(&self, guard: &Guard) {
        self.check_guard(guard);
        let mut ptr = self.head.swap(Shared::null(), Ordering::AcqRel, guard);
        // Detached chain has immutable next links. Concurrent new insertions
        // belong to a new chain and are not part of this clear.
        while let Some(node) = unsafe { ptr.as_ref() } {
            let next = node.next.load(Ordering::Relaxed, guard);
            // SAFETY: swap transferred the entire chain's structural references.
            unsafe { release(ptr, guard) };
            ptr = next;
        }
    }
}

impl<T: Send + Sync + 'static> Drop for List<T> {
    fn drop(&mut self) {
        let local = self.collector.register();
        let guard = local.pin();
        self.clear(&guard);
        guard.flush();
    }
}

pub struct Entry<T: Send + Sync + 'static> {
    node: NonNull<Node<T>>,
    collector: Collector,
}

// SAFETY: owning reference keeps immutable T alive; T permits sharing/transfer.
unsafe impl<T: Send + Sync + 'static> Send for Entry<T> {}
unsafe impl<T: Send + Sync + 'static> Sync for Entry<T> {}

impl<T: Send + Sync + 'static> Deref for Entry<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: this handle owns one reference for the duration of &self.
        unsafe { &self.node.as_ref().value }
    }
}

impl<T: Send + Sync + 'static> Clone for Entry<T> {
    fn clone(&self) -> Self {
        // SAFETY: our owning reference guarantees the count is nonzero.
        assert!(try_retain(unsafe { self.node.as_ref() }));
        Self {
            node: self.node,
            collector: self.collector.clone(),
        }
    }
}

impl<T: Send + Sync + 'static> Drop for Entry<T> {
    fn drop(&mut self) {
        let local = self.collector.register();
        let guard = local.pin();
        let ptr = Shared::from(self.node.as_ptr().cast_const());
        // SAFETY: releases our reference in the same collector as the list.
        unsafe { release(ptr, &guard) };
        guard.flush();
    }
}

pub struct Iter<'g, T> {
    next: Shared<'g, Node<T>>,
    guard: &'g Guard,
}

impl<'g, T> Iterator for Iter<'g, T> {
    type Item = &'g T;
    fn next(&mut self) -> Option<Self::Item> {
        // SAFETY: next pointers were published through head and never mutate.
        // All nodes followed were reachable during this pin, so their delayed
        // destruction cannot finish until this guard's protected interval ends.
        while let Some(node) = unsafe { self.next.as_ref() } {
            self.next = node.next.load(Ordering::Relaxed, self.guard);
            if !node.removed.load(Ordering::Acquire) {
                return Some(&node.value);
            }
        }
        None
    }
}
