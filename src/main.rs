pub mod buffer;
pub mod queue;
pub mod queue_proto; // 기존 구현 (참조용)

use buffer::{Static, Dynamic};
use std::thread;
use std::time::Instant;

const ROUNDS: usize = 5;

// --- 벤치 헬퍼 ---
fn bench<P, C>(mut prod: P, mut cons: C, count: u64) -> (f64, f64)
where
    P: FnMut(u64) -> bool + Send + 'static,
    C: FnMut() -> Option<u64> + Send + 'static,
{
    let producer = thread::spawn(move || {
        for i in 0..count {
            while !prod(i) { std::hint::spin_loop(); }
        }
    });
    let consumer = thread::spawn(move || {
        let start = Instant::now();
        for _ in 0..count {
            loop {
                if cons().is_some() { break; }
                std::hint::spin_loop();
            }
        }
        start.elapsed()
    });
    producer.join().unwrap();
    let elapsed = consumer.join().unwrap();
    let ops = count as f64 / elapsed.as_secs_f64() / 1_000_000.0;
    let ns = elapsed.as_nanos() as f64 / count as f64;
    (ops, ns)
}

fn avg(results: &[(f64, f64)]) -> (f64, f64) {
    let n = results.len() as f64;
    (results.iter().map(|r| r.0).sum::<f64>() / n,
     results.iter().map(|r| r.1).sum::<f64>() / n)
}

fn correctness<P, C>(name: &str, mut prod: P, mut cons: C, count: u64)
where
    P: FnMut(u64) -> bool + Send + 'static,
    C: FnMut() -> Option<u64> + Send + 'static,
{
    let pt = thread::spawn(move || {
        for i in 0..count { while !prod(i) { std::hint::spin_loop(); } }
    });
    let ct = thread::spawn(move || {
        for i in 0..count {
            loop {
                if let Some(v) = cons() { assert_eq!(v, i); break; }
                std::hint::spin_loop();
            }
        }
    });
    pt.join().unwrap();
    ct.join().unwrap();
    println!("  {name}: OK");
}

fn main() {
    let test_count = 100_000u64;
    let count = 10_000_000u64;

    // === 정확성 테스트 ===
    println!("=== correctness ===");
    {
        let (mut p, mut c) = queue::basic::Queue::<u64, Dynamic<u64>>::new(1024).split();
        correctness("dynamic basic ", move |v| p.push(v), move || c.pop(), test_count);
    }
    {
        let (mut p, mut c) = queue::cached::Queue::<u64, Dynamic<u64>>::new(1024).split();
        correctness("dynamic cached", move |v| p.push(v), move || c.pop(), test_count);
    }
    {
        let (mut p, mut c) = queue::basic::Queue::<u64, Static<u64, 1024>>::new().split();
        correctness("static  basic ", move |v| p.push(v), move || c.pop(), test_count);
    }
    {
        let (mut p, mut c) = queue::cached::Queue::<u64, Static<u64, 1024>>::new().split();
        correctness("static  cached", move |v| p.push(v), move || c.pop(), test_count);
    }
    {
        let (mut p, mut c) = queue::masked::Queue::<u64, Static<u64, 1024>>::new().split();
        correctness("static  masked", move |v| p.push(v), move || c.pop(), test_count);
    }
    println!();

    // === 동적 벤치마크 ===
    println!("=== dynamic (runtime capacity) === [{ROUNDS} rounds avg]");
    println!(
        "{:>8} | {:>12} {:>8} | {:>12} {:>8} | {:>12} {:>8} | {:>12} {:>8} | {:>12} {:>8}",
        "cap", "basic M/s", "ns/op", "padded M/s", "ns/op",
        "cached M/s", "ns/op", "masked M/s", "ns/op", "rtrb M/s", "ns/op",
    );
    println!("{}", "-".repeat(130));

    for &cap in &[64u32, 256, 1024, 4096, 65536] {
        let r: Vec<_> = (0..ROUNDS).map(|_| {
            let (mut p, mut c) = queue::basic::Queue::<u64, Dynamic<u64>>::new(cap).split();
            bench(move |v| p.push(v), move || c.pop(), count)
        }).collect();
        let (b_ops, b_ns) = avg(&r);

        let r: Vec<_> = (0..ROUNDS).map(|_| {
            let (mut p, mut c) = queue::padded::Queue::<u64, Dynamic<u64>>::new(cap).split();
            bench(move |v| p.push(v), move || c.pop(), count)
        }).collect();
        let (p_ops, p_ns) = avg(&r);

        let r: Vec<_> = (0..ROUNDS).map(|_| {
            let (mut p, mut c) = queue::cached::Queue::<u64, Dynamic<u64>>::new(cap).split();
            bench(move |v| p.push(v), move || c.pop(), count)
        }).collect();
        let (c_ops, c_ns) = avg(&r);

        let r: Vec<_> = (0..ROUNDS).map(|_| {
            let (mut p, mut c) = queue::masked::Queue::<u64, Dynamic<u64>>::new(cap).split();
            bench(move |v| p.push(v), move || c.pop(), count)
        }).collect();
        let (m_ops, m_ns) = avg(&r);

        let r: Vec<_> = (0..ROUNDS).map(|_| {
            let (mut p, mut c) = rtrb::RingBuffer::new(cap as usize);
            bench(move |v| p.push(v).is_ok(), move || c.pop().ok(), count)
        }).collect();
        let (t_ops, t_ns) = avg(&r);

        println!(
            "{cap:>8} | {b_ops:>9.2} M/s {b_ns:>5.1} ns | {p_ops:>9.2} M/s {p_ns:>5.1} ns | {c_ops:>9.2} M/s {c_ns:>5.1} ns | {m_ops:>9.2} M/s {m_ns:>5.1} ns | {t_ops:>9.2} M/s {t_ns:>5.1} ns",
        );
    }
    println!();

    // === 정적 벤치마크 ===
    macro_rules! bench_static {
        ($($cap:expr),*) => {
            println!("=== static (const generic) === [{} rounds avg]", ROUNDS);
            println!(
                "{:>8} | {:>12} {:>8} | {:>12} {:>8} | {:>12} {:>8} | {:>12} {:>8}",
                "cap", "basic M/s", "ns/op", "padded M/s", "ns/op",
                "cached M/s", "ns/op", "masked M/s", "ns/op",
            );
            println!("{}", "-".repeat(105));
            $(
            {
                let r: Vec<_> = (0..ROUNDS).map(|_| {
                    let (mut p, mut c) = queue::basic::Queue::<u64, Static<u64, $cap>>::new().split();
                    bench(move |v| p.push(v), move || c.pop(), count)
                }).collect();
                let (sb_ops, sb_ns) = avg(&r);

                let r: Vec<_> = (0..ROUNDS).map(|_| {
                    let (mut p, mut c) = queue::padded::Queue::<u64, Static<u64, $cap>>::new().split();
                    bench(move |v| p.push(v), move || c.pop(), count)
                }).collect();
                let (sp_ops, sp_ns) = avg(&r);

                let r: Vec<_> = (0..ROUNDS).map(|_| {
                    let (mut p, mut c) = queue::cached::Queue::<u64, Static<u64, $cap>>::new().split();
                    bench(move |v| p.push(v), move || c.pop(), count)
                }).collect();
                let (sc_ops, sc_ns) = avg(&r);

                let r: Vec<_> = (0..ROUNDS).map(|_| {
                    let (mut p, mut c) = queue::masked::Queue::<u64, Static<u64, $cap>>::new().split();
                    bench(move |v| p.push(v), move || c.pop(), count)
                }).collect();
                let (sm_ops, sm_ns) = avg(&r);

                println!(
                    "{:>8} | {:>9.2} M/s {:>5.1} ns | {:>9.2} M/s {:>5.1} ns | {:>9.2} M/s {:>5.1} ns | {:>9.2} M/s {:>5.1} ns",
                    $cap, sb_ops, sb_ns, sp_ops, sp_ns, sc_ops, sc_ns, sm_ops, sm_ns,
                );
            }
            )*
        }
    }
    bench_static!(64, 256, 1024, 4096, 65536);
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! queue_test {
        ($name:ident, $make64:expr, $make4:expr) => {
            #[test]
            fn $name() {
                // push/pop
                let (mut p, mut c) = $make64.split();
                for i in 0..32u64 { assert!(p.push(i)); }
                for i in 0..32u64 { assert_eq!(c.pop(), Some(i)); }
                assert_eq!(c.pop(), None);

                // full — capacity 4: 1슬롯은 빈칸 구분용 → 3개만 사용 가능
                let (mut p, mut c) = $make4.split();
                assert!(p.push(1)); assert!(p.push(2)); assert!(p.push(3));
                assert!(!p.push(4));
                assert_eq!(c.pop(), Some(1));
                assert!(p.push(4));

                // concurrent
                let (mut p, mut c) = $make64.split();
                let count = 1000u64;
                let pt = std::thread::spawn(move || {
                    for i in 0..count { while !p.push(i) { std::hint::spin_loop(); } }
                });
                let ct = std::thread::spawn(move || {
                    for i in 0..count {
                        loop {
                            if let Some(v) = c.pop() { assert_eq!(v, i); break; }
                            std::hint::spin_loop();
                        }
                    }
                });
                pt.join().unwrap();
                ct.join().unwrap();
            }
        };
    }

    // 동적
    queue_test!(dyn_basic,  queue::basic::Queue::<u64, Dynamic<u64>>::new(64),  queue::basic::Queue::<u64, Dynamic<u64>>::new(4));
    queue_test!(dyn_padded, queue::padded::Queue::<u64, Dynamic<u64>>::new(64), queue::padded::Queue::<u64, Dynamic<u64>>::new(4));
    queue_test!(dyn_cached, queue::cached::Queue::<u64, Dynamic<u64>>::new(64), queue::cached::Queue::<u64, Dynamic<u64>>::new(4));
    queue_test!(dyn_masked, queue::masked::Queue::<u64, Dynamic<u64>>::new(64), queue::masked::Queue::<u64, Dynamic<u64>>::new(4));

    // 정적
    queue_test!(static_basic,  queue::basic::Queue::<u64, Static<u64, 64>>::new(),  queue::basic::Queue::<u64, Static<u64, 4>>::new());
    queue_test!(static_padded, queue::padded::Queue::<u64, Static<u64, 64>>::new(), queue::padded::Queue::<u64, Static<u64, 4>>::new());
    queue_test!(static_cached, queue::cached::Queue::<u64, Static<u64, 64>>::new(), queue::cached::Queue::<u64, Static<u64, 4>>::new());
    queue_test!(static_masked, queue::masked::Queue::<u64, Static<u64, 64>>::new(), queue::masked::Queue::<u64, Static<u64, 4>>::new());
}
