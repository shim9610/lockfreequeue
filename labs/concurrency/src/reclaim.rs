//! Small std-only grace-period reclaimer, NOT Crossbeam's epoch algorithm.
//!
//! Pin BEFORE a SeqCst shared-pointer load. Unlink with SeqCst BEFORE retiring.
//! Collection first detaches a batch, then checks for zero active guards. Thus
//! old readers must have left, and a new reader's SeqCst load cannot observe a
//! link removed before that batch was detached. One global reader counter is
//! intentionally conservative: any active guard delays the entire batch.

use std::marker::PhantomData;
use std::ptr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

struct Retired {
    pointer: *mut (),
    destroy: unsafe fn(*mut ()),
    next: *mut Retired,
}

#[derive(Default)]
struct Inner {
    readers: AtomicUsize,
    retired: AtomicPtr<Retired>,
    collecting: AtomicBool,
}

#[derive(Clone, Default)]
pub struct ReadDomain {
    inner: Arc<Inner>,
}

pub struct Guard {
    domain: ReadDomain,
    // Keep the protected interval on its calling thread, as a local guard.
    _local: PhantomData<Rc<()>>,
}

impl ReadDomain {
    pub fn pin(&self) -> Guard {
        if self.inner.readers.fetch_add(1, Ordering::SeqCst) >= isize::MAX as usize {
            std::process::abort();
        }
        Guard {
            domain: self.clone(),
            _local: PhantomData,
        }
    }
}

impl Guard {
    pub(crate) fn belongs_to(&self, domain: &ReadDomain) -> bool {
        Arc::ptr_eq(&self.domain.inner, &domain.inner)
    }

    /// Attempts collection, without overriding active guards. In this simple
    /// domain our own pin also blocks reclamation; dropping the last guard (or
    /// the last domain owner) drives actual destruction. A busy collector may
    /// leave a batch queued until a later attempt.
    pub fn flush(&self) {
        self.domain.inner.collect();
    }

    /// Caller detached this Box allocation with SeqCst, owns its destruction,
    /// uses this domain for every transient reader, and prevents resurrection.
    pub(crate) unsafe fn retire<T: Send + 'static>(&self, pointer: *mut T) {
        unsafe fn destroy<T>(pointer: *mut ()) {
            // SAFETY: retire's caller transfers exactly one Box allocation.
            unsafe { drop(Box::from_raw(pointer.cast::<T>())) };
        }
        let record = Box::into_raw(Box::new(Retired {
            pointer: pointer.cast(),
            destroy: destroy::<T>,
            next: ptr::null_mut(),
        }));
        let mut head = self.domain.inner.retired.load(Ordering::SeqCst);
        loop {
            // SAFETY: unpublished record, exclusively owned by this call.
            unsafe { (*record).next = head };
            match self.domain.inner.retired.compare_exchange_weak(
                head,
                record,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(current) => head = current,
            }
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.domain.inner.readers.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.domain.inner.collect();
        }
    }
}

impl Inner {
    fn collect(&self) {
        // A busy collector is skipped, never waited on. Pin and list operations
        // do not acquire this flag. It serializes batch ownership/requeue only.
        if self
            .collecting
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        struct Reset<'a>(&'a AtomicBool);
        impl Drop for Reset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _reset = Reset(&self.collecting);
        // The order matters: snapshot FIRST, check readers SECOND. Checking
        // readers first could free a later retirement read by a newly pinned reader.
        let batch = self.retired.swap(ptr::null_mut(), Ordering::SeqCst);
        if batch.is_null() {
            return;
        }
        if self.readers.load(Ordering::SeqCst) == 0 {
            // SAFETY: all readers of this detached batch have left. New pins
            // precede SeqCst loads, ordered after its unlink/retirement.
            unsafe { destroy_batch(batch) };
        } else {
            // SAFETY: swap gave exclusive ownership of this chain. Other
            // collectors skip the collecting flag, so no record is freed here.
            let mut tail = batch;
            unsafe {
                while !(*tail).next.is_null() {
                    tail = (*tail).next;
                }
            }
            let mut head = self.retired.load(Ordering::SeqCst);
            loop {
                // SAFETY: tail remains private until this CAS succeeds.
                unsafe { (*tail).next = head };
                match self.retired.compare_exchange_weak(
                    head,
                    batch,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                ) {
                    Ok(_) => break,
                    Err(current) => head = current,
                }
            }
        }
    }
}

unsafe fn destroy_batch(mut record: *mut Retired) {
    while !record.is_null() {
        // SAFETY: caller owns the detached chain and established a grace period.
        let retired = unsafe { Box::from_raw(record) };
        record = retired.next;
        unsafe { (retired.destroy)(retired.pointer) };
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Last Arc: every Guard/Entry/List using this domain is gone.
        debug_assert_eq!(*self.readers.get_mut(), 0);
        // SAFETY: exclusive ownership; no reader or collector remains.
        unsafe { destroy_batch(*self.retired.get_mut()) };
    }
}
