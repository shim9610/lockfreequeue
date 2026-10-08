//! End-to-end u64 transfers, including retry loops and a consumer checksum.
//! Construction/thread creation/destruction are outside the timed interval.
use concurrency_lab::{mpsc, spsc};
use std::hint::{black_box, spin_loop};
use std::sync::Barrier;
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
    let (elapsed, checksum) = std::thread::scope(|scope| {
        for (id, mut push) in producers.into_iter().enumerate() {
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                for i in 0..per_producer {
                    let value = id as u64 * per_producer + i;
                    while !push(value) {
                        spin_loop();
                    }
                }
            });
        }
        let start = Instant::now();
        barrier.wait();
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
    // Equal warm-up work for each case, excluded from the CSV.
    let warmup = items.min(40_000);
    spsc_run(warmup);
    for p in [1, 2, 4] {
        mpsc_run(p, warmup);
    }
    println!(
        "round,kind,producers,allocated_slots,usable_slots,items,seconds,million_items_per_second,ns_per_item"
    );
    // Rotate case order to avoid always placing the four-producer run last.
    for round in 0..rounds {
        for offset in 0..4 {
            let case = (round + offset) % 4;
            let (kind, producers, usable, elapsed) = match case {
                0 => ("spsc", 1, CAPACITY - 1, spsc_run(items)),
                1 => ("mpsc", 1, CAPACITY, mpsc_run(1, items)),
                2 => ("mpsc", 2, CAPACITY, mpsc_run(2, items)),
                _ => ("mpsc", 4, CAPACITY, mpsc_run(4, items)),
            };
            let seconds = elapsed.as_secs_f64();
            println!(
                "{},{kind},{producers},{CAPACITY},{usable},{items},{seconds:.9},{:.3},{:.3}",
                round + 1,
                items as f64 / seconds / 1e6,
                seconds * 1e9 / items as f64
            );
        }
    }
}
