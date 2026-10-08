//! Exact delivery check. Not a throughput benchmark.
use concurrency_lab::{
    delivery::{Tracker, encode},
    mpsc, spsc,
};
use std::hint::spin_loop;
use std::sync::{
    Barrier,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

const N: usize = 1024;

// Deliberately wrong multi-producer reservation: SPSC's load/write/store.
// Atomic payloads make this MODEL defined behavior, unlike an actual data race
// on UnsafeCell<T>. This does not make the reservation algorithm correct.
struct BrokenModel {
    head: AtomicUsize,
    tail: AtomicUsize,
    slots: [AtomicU64; N],
}

impl BrokenModel {
    fn new() -> Self {
        Self {
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            slots: std::array::from_fn(|_| AtomicU64::new(u64::MAX)),
        }
    }

    fn push(&self, value: u64) -> bool {
        let tail = self.tail.load(Ordering::Relaxed);
        let next = (tail + 1) & (N - 1);
        if next == self.head.load(Ordering::Acquire) {
            return false;
        }
        self.slots[tail].store(value, Ordering::Relaxed);
        self.tail.store(next, Ordering::Release); // missing CAS reservation
        true
    }

    fn pop(&self) -> Option<u64> {
        let head = self.head.load(Ordering::Relaxed);
        if head == self.tail.load(Ordering::Acquire) {
            return None;
        }
        let value = self.slots[head].load(Ordering::Relaxed);
        self.head.store((head + 1) & (N - 1), Ordering::Release);
        Some(value)
    }
}

fn check<P, C>(name: &str, producers: Vec<P>, mut pop: C, target: usize, healthy: bool)
where
    P: FnMut(u64) -> bool + Send,
    C: FnMut() -> Option<u64>,
{
    let count = producers.len();
    let ready = Barrier::new(count + 1);
    let done = AtomicUsize::new(0);
    let cancel = AtomicBool::new(false);
    let mut tracker = Tracker::new(count, target);
    std::thread::scope(|scope| {
        for (id, mut push) in producers.into_iter().enumerate() {
            let (ready, done, cancel) = (&ready, &done, &cancel);
            scope.spawn(move || {
                ready.wait();
                'send: for i in 0..target {
                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            break 'send;
                        }
                        if push(encode(id, i as u64)) {
                            break;
                        }
                        spin_loop();
                    }
                }
                done.fetch_add(1, Ordering::AcqRel);
            });
        }
        ready.wait();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if Instant::now() >= deadline {
                cancel.store(true, Ordering::Relaxed);
                break;
            }
            if let Some(value) = pop() {
                tracker.record(value);
            } else if done.load(Ordering::Acquire) == count {
                // Recheck after observing completion: no producer can publish
                // after this point. Missing values must not cause an infinite wait.
                if let Some(value) = pop() {
                    tracker.record(value);
                } else {
                    break;
                }
            } else {
                spin_loop();
            }
        }
    });
    assert!(
        !cancel.load(Ordering::Relaxed),
        "{name}: timed out; send incomplete, no loss total reported"
    );
    println!(
        "{name}: target_per_producer={target} invalid={}",
        tracker.invalid
    );
    for (id, c) in tracker.counts().iter().enumerate() {
        println!(
            "  producer={id} received={} unique={} missing={} duplicates={}",
            c.received, c.unique, c.missing, c.duplicates
        );
    }
    if healthy {
        assert!(tracker.is_complete(), "{name}: delivery failed");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let target = args
        .next()
        .map_or(100_000, |s| s.parse().expect("target per producer"));
    let producers = args
        .next()
        .map_or(4, |s| s.parse().expect("producer count"));
    assert!((1..=10_000_000).contains(&target) && (2..=16).contains(&producers));
    assert!(
        args.next().is_none(),
        "usage: delivery_check [target] [producers]"
    );
    let (mut p, mut c) = spsc::channel::<u64, N>();
    check(
        "spsc",
        vec![move |v| p.try_push(v).is_ok()],
        || c.try_pop(),
        target,
        true,
    );
    let (p, mut c) = mpsc::channel::<u64, N>();
    let senders = (0..producers)
        .map(|_| {
            let p = p.clone();
            move |v| p.try_push(v).is_ok()
        })
        .collect();
    check("mpsc", senders, || c.try_pop().ok(), target, true);
    let broken = BrokenModel::new();
    let senders = (0..producers).map(|_| |v| broken.push(v)).collect();
    check(
        "broken_spsc_atomic_payload_model",
        senders,
        || broken.pop(),
        target,
        false,
    );
}
