//! EXPECTED FAILURE under Miri; never run an actual data race natively.
#[cfg(not(miri))]
fn main() {
    eprintln!("Use: cargo +nightly miri run --features broken-demo --bin broken_spsc");
    std::process::exit(2);
}

#[cfg(miri)]
fn main() {
    use std::cell::UnsafeCell;
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Broken {
        tail: AtomicUsize,
        slot: UnsafeCell<usize>,
        both_loaded: Barrier,
    }
    // INTENTIONALLY UNSOUND: the SPSC exclusive-producer contract is violated.
    unsafe impl Sync for Broken {}
    let queue = Broken {
        tail: AtomicUsize::new(0),
        slot: UnsafeCell::new(0),
        both_loaded: Barrier::new(2),
    };
    std::thread::scope(|scope| {
        for value in [11, 22] {
            let queue = &queue;
            scope.spawn(move || {
                let position = queue.tail.load(Ordering::Relaxed);
                queue.both_loaded.wait();
                // INTENTIONAL DATA RACE: different producers write the same slot.
                unsafe { *queue.slot.get() = value };
                queue.tail.store(position + 1, Ordering::Release);
            });
        }
    });
}
