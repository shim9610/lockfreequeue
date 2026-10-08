//! Defined-behavior model of two producers following the SPSC load/write/store.
//! Atomic payloads avoid UB so the lost reservation is repeatable natively.
use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};

fn main() {
    let tail = AtomicUsize::new(0);
    let slot = AtomicUsize::new(0);
    let both_loaded = Barrier::new(2);
    std::thread::scope(|scope| {
        for value in [11, 22] {
            let (tail, slot, both_loaded) = (&tail, &slot, &both_loaded);
            scope.spawn(move || {
                let position = tail.load(Ordering::Relaxed);
                both_loaded.wait(); // force both producers to choose slot 0
                slot.store(value, Ordering::Relaxed);
                tail.store(position + 1, Ordering::Release);
            });
        }
    });
    let published = tail.load(Ordering::Acquire);
    println!(
        "attempted=2 published={published} surviving_value={}",
        slot.load(Ordering::Relaxed)
    );
    assert_eq!(
        published, 1,
        "the intentionally broken model loses one item"
    );
}
