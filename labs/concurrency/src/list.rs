//! A singly linked, front-inserted list for studying Crossbeam's mechanisms.
//!
//! Each linked node owns ONE structural reference, transferred between head and
//! predecessor on insertion/unlink. Entries add explicit references. A Guard
//! protects transient reads without incrementing each visited node's count.
//! Zero references schedules destruction; the read domain delays it until safe.
//!
//! Only a marked prefix can be helped out. This is deliberately not a sorted
//! list, arbitrary-position deletion algorithm, or a copy of SkipMap.

use crate::reclaim::{Guard, ReadDomain};
use std::marker::PhantomData;
use std::ops::Deref;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering, fence};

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
    next: AtomicPtr<Node<T>>,
    removed: AtomicBool,
    refs: AtomicUsize,
    stats: Arc<Stats>,
}

impl<T> Drop for Node<T> {
    fn drop(&mut self) {
        self.stats.finalized.fetch_add(1, Ordering::Relaxed);
        // AtomicPtr::drop does not free next. Its structural reference belongs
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

/// Caller owns one structural/entry reference and uses the node's domain.
unsafe fn release<T: Send + Sync + 'static>(ptr: *mut Node<T>, guard: &Guard) {
    // SAFETY: the owned reference and guard both keep this address allocated.
    let node = unsafe { &*ptr };
    if node.refs.fetch_sub(1, Ordering::Release) == 1 {
        fence(Ordering::Acquire);
        node.stats.retired.fetch_add(1, Ordering::Relaxed);
        // SAFETY: no owning references remain. Existing readers are pinned
        // in this domain; nodes are never reinserted or resurrected.
        unsafe { guard.retire(ptr) };
    }
}

pub struct List<T: Send + Sync + 'static> {
    head: AtomicPtr<Node<T>>,
    domain: ReadDomain,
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
            head: AtomicPtr::new(std::ptr::null_mut()),
            domain: ReadDomain::default(),
            stats: Arc::default(),
        }
    }

    pub fn pin(&self) -> Guard {
        self.domain.pin()
    }

    pub fn stats(&self) -> Arc<Stats> {
        self.stats.clone()
    }

    fn check_guard(&self, guard: &Guard) {
        // Mixing domains would make the safe interface unsound.
        assert!(guard.belongs_to(&self.domain), "pin this list's domain");
    }

    pub fn push_front(&self, value: T, guard: &Guard) {
        self.check_guard(guard);
        self.stats.allocated.fetch_add(1, Ordering::Relaxed);
        let new = Box::into_raw(Box::new(Node {
            value,
            next: AtomicPtr::new(std::ptr::null_mut()),
            removed: AtomicBool::new(false),
            refs: AtomicUsize::new(1),
            stats: self.stats.clone(),
        }));
        let mut head = self.head.load(Ordering::SeqCst);
        loop {
            // Unpublished allocation: the writer still owns it exclusively.
            // SAFETY: CAS has not yet published new; only this thread writes it.
            unsafe { (*new).next.store(head, Ordering::Relaxed) };
            match self
                .head
                .compare_exchange(head, new, Ordering::SeqCst, Ordering::SeqCst)
            {
                Ok(_) => return,
                Err(current) => head = current,
            }
        }
    }

    /// Marks the observed head. It may become an interior node if a push races.
    pub fn mark_front(&self, guard: &Guard) -> bool {
        self.check_guard(guard);
        let head = self.head.load(Ordering::SeqCst);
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
            let head = self.head.load(Ordering::SeqCst);
            // SAFETY: this domain's guard protects the loaded node.
            let Some(node) = (unsafe { head.as_ref() }) else {
                break;
            };
            if !node.removed.load(Ordering::Acquire) {
                break;
            }
            let next = node.next.load(Ordering::Relaxed);
            if self
                .head
                .compare_exchange(head, next, Ordering::SeqCst, Ordering::SeqCst)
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
            let head = self.head.load(Ordering::SeqCst);
            // SAFETY: guard was pinned before reading head.
            let node = unsafe { head.as_ref() }?;
            if node.removed.load(Ordering::Acquire) {
                return None;
            }
            if try_retain(node) {
                return Some(Entry {
                    // SAFETY: as_ref established non-null; owning ref acquired.
                    node: unsafe { NonNull::new_unchecked(head) },
                    domain: self.domain.clone(),
                });
            }
        }
    }

    /// Weakly consistent traversal: concurrent changes do not form a snapshot.
    pub fn iter<'g>(&'g self, guard: &'g Guard) -> Iter<'g, T> {
        self.check_guard(guard);
        Iter {
            next: self.head.load(Ordering::SeqCst),
            _guard: guard,
            _value: PhantomData,
        }
    }

    pub fn clear(&self, guard: &Guard) {
        self.check_guard(guard);
        let mut ptr = self.head.swap(std::ptr::null_mut(), Ordering::SeqCst);
        // Detached chain has immutable next links. Concurrent new insertions
        // belong to a new chain and are not part of this clear.
        while let Some(node) = unsafe { ptr.as_ref() } {
            let next = node.next.load(Ordering::Relaxed);
            // SAFETY: swap transferred the entire chain's structural references.
            unsafe { release(ptr, guard) };
            ptr = next;
        }
    }
}

impl<T: Send + Sync + 'static> Drop for List<T> {
    fn drop(&mut self) {
        let guard = self.domain.pin();
        self.clear(&guard);
        guard.flush();
    }
}

pub struct Entry<T: Send + Sync + 'static> {
    node: NonNull<Node<T>>,
    domain: ReadDomain,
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
            domain: self.domain.clone(),
        }
    }
}

impl<T: Send + Sync + 'static> Drop for Entry<T> {
    fn drop(&mut self) {
        let guard = self.domain.pin();
        let ptr = self.node.as_ptr();
        // SAFETY: releases our reference in the same domain as the list.
        unsafe { release(ptr, &guard) };
        guard.flush();
    }
}

pub struct Iter<'g, T> {
    next: *mut Node<T>,
    _guard: &'g Guard,
    _value: PhantomData<&'g T>,
}

impl<'g, T: 'g> Iterator for Iter<'g, T> {
    type Item = &'g T;
    fn next(&mut self) -> Option<Self::Item> {
        // SAFETY: next pointers were published through head and never mutate.
        // All nodes followed were reachable during this pin, so their delayed
        // destruction cannot finish until this guard's protected interval ends.
        while let Some(node) = unsafe { self.next.as_ref() } {
            self.next = node.next.load(Ordering::Relaxed);
            if !node.removed.load(Ordering::Acquire) {
                return Some(&node.value);
            }
        }
        None
    }
}
