//! End-to-end u64 transfers, including retry loops and a consumer checksum.
//! Construction/thread creation/destruction are outside the timed interval.
use concurrency_lab::{mpsc, spsc};
use std::hint::{black_box, spin_loop};
use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const CAPACITY: usize = 1024;

fn measure<P, C>(producers: Vec<P>, mut pop: C, items: u64) -> Duration
where
    P: FnMut(u64) -> bool + Send,
    C: FnMut() -> Option<u64>,
{
    let count = producers.len();
    let per_producer = items / count as u64;
    let barrier = Barrier::new(count + 1);
    let go = AtomicBool::new(false);
    let (elapsed, checksum) = std::thread::scope(|scope| {
        for (id, mut push) in producers.into_iter().enumerate() {
            let barrier = &barrier;
            let go = &go;
            scope.spawn(move || {
                barrier.wait();
                while !go.load(Ordering::Acquire) {
                    spin_loop();
                }
                for i in 0..per_producer {
                    let value = id as u64 * per_producer + i;
                    while !push(value) {
                        spin_loop();
                    }
                }
            });
        }
        barrier.wait();
        let start = Instant::now();
        go.store(true, Ordering::Release);
        let mut checksum = 0u64;
        for _ in 0..items {
            let value = loop {
                if let Some(value) = pop() {
                    break value;
                }
                spin_loop();
            };
            checksum = checksum.wrapping_add(value);
        }
        (start.elapsed(), checksum)
    });
    assert_eq!(black_box(checksum), items * (items - 1) / 2);
    elapsed
}

fn spsc_run(items: u64) -> Duration {
    let (mut p, mut c) = spsc::channel::<u64, CAPACITY>();
    measure(vec![move |v| p.try_push(v).is_ok()], || c.try_pop(), items)
}

fn mpsc_run(producers: usize, items: u64) -> Duration {
    let (p, mut c) = mpsc::channel::<u64, CAPACITY>();
    let producers = (0..producers)
        .map(|_| {
            let p = p.clone();
            move |v| p.try_push(v).is_ok()
        })
        .collect();
    measure(producers, || c.try_pop().ok(), items)
}

// No cross-thread handoff: isolate local protocol work as a control case.
fn same_thread(
    mut push: impl FnMut(u64) -> bool,
    mut pop: impl FnMut() -> Option<u64>,
    items: u64,
) -> Duration {
    let mut checksum = 0u64;
    let start = Instant::now();
    for value in 0..items {
        assert!(push(black_box(value)));
        checksum = checksum.wrapping_add(pop().unwrap());
    }
    let elapsed = start.elapsed();
    assert_eq!(black_box(checksum), items * (items - 1) / 2);
    elapsed
}

fn run(case: usize, items: u64) -> (&'static str, &'static str, usize, usize, Duration) {
    match case {
        0 => ("threaded", "spsc", 1, CAPACITY - 1, spsc_run(items)),
        1 => ("threaded", "mpsc", 1, CAPACITY, mpsc_run(1, items)),
        2 => ("threaded", "mpsc", 2, CAPACITY, mpsc_run(2, items)),
        3 => ("threaded", "mpsc", 4, CAPACITY, mpsc_run(4, items)),
        4 => {
            let (mut p, mut c) = spsc::channel::<u64, CAPACITY>();
            (
                "same_thread",
                "spsc",
                1,
                CAPACITY - 1,
                same_thread(|v| p.try_push(v).is_ok(), || c.try_pop(), items),
            )
        }
        _ => {
            let (p, mut c) = mpsc::channel::<u64, CAPACITY>();
            (
                "same_thread",
                "mpsc",
                1,
                CAPACITY,
                same_thread(|v| p.try_push(v).is_ok(), || c.try_pop().ok(), items),
            )
        }
    }
}

fn main() {
    let mut items = 1_000_000u64;
    let mut rounds = 5usize;
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().expect("--items NUMBER / --rounds NUMBER");
        match flag.as_str() {
            "--items" => items = value.parse().expect("integer items"),
            "--rounds" => rounds = value.parse().expect("integer rounds"),
            _ => panic!("unknown argument {flag}"),
        }
    }
    assert!((4..=1_000_000_000).contains(&items) && items.is_multiple_of(4));
    assert!(rounds > 0);
    for case in 0..6 {
        run(case, items.min(40_000));
    }
    println!(
        "round,mode,kind,producers,allocated_slots,usable_slots,items,seconds,million_items_per_second,ns_per_item"
    );
    for round in 0..rounds {
        for offset in 0..6 {
            let (mode, kind, producers, usable, elapsed) = run((round + offset) % 6, items);
            let seconds = elapsed.as_secs_f64();
            println!(
                "{},{mode},{kind},{producers},{CAPACITY},{usable},{items},{seconds:.9},{:.3},{:.3}",
                round + 1,
                items as f64 / seconds / 1e6,
                seconds * 1e9 / items as f64
            );
        }
    }
}
