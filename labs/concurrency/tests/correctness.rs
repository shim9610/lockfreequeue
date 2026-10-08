use concurrency_lab::{
    delivery::{Tracker, decode, encode},
    list::List,
    mpsc, spsc,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

#[derive(Debug)]
struct Tracked {
    id: usize,
    drops: Arc<Vec<AtomicUsize>>,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.drops[self.id].fetch_add(1, Ordering::Relaxed);
    }
}

fn counters(n: usize) -> Arc<Vec<AtomicUsize>> {
    Arc::new((0..n).map(|_| AtomicUsize::new(0)).collect())
}

fn exactly_once(drops: &[AtomicUsize]) {
    for (id, count) in drops.iter().enumerate() {
        assert_eq!(count.load(Ordering::Relaxed), 1, "value {id}");
    }
}

#[test]
fn list_separates_mark_unlink_retire_and_finalize() {
    let drops = counters(2);
    let stats;
    {
        let list = List::new();
        stats = list.stats();
        let guard = list.pin();
        for id in 0..2 {
            list.push_front(
                Tracked {
                    id,
                    drops: drops.clone(),
                },
                &guard,
            );
        }
        let borrowed = list.iter(&guard).next().unwrap();
        let entry = list.front_entry(&guard).unwrap();
        assert!(list.mark_front(&guard));
        assert_eq!(list.iter(&guard).map(|x| x.id).collect::<Vec<_>>(), vec![0]);
        assert_eq!(list.unlink_removed(&guard), 1);
        assert_eq!(stats.counts(), (2, 0, 0)); // Entry still owns removed node
        drop(entry);
        assert_eq!(stats.counts(), (2, 1, 0)); // zero references, still pinned
        guard.flush();
        assert_eq!(borrowed.id, 1);
        assert_eq!(stats.counts(), (2, 1, 0));
        list.clear(&guard);
        list.clear(&guard);
        assert_eq!(stats.counts(), (2, 2, 0));
    }
    assert_eq!(stats.counts(), (2, 2, 2));
    exactly_once(&drops);
}

#[test]
fn entries_can_outlive_guard_and_list_and_move_threads() {
    let drops = counters(1);
    let stats;
    let entry = {
        let list = List::new();
        stats = list.stats();
        let guard = list.pin();
        list.push_front(
            Tracked {
                id: 0,
                drops: drops.clone(),
            },
            &guard,
        );
        list.front_entry(&guard).unwrap()
    };
    let clone = entry.clone();
    drop(entry);
    assert_eq!(stats.counts(), (1, 0, 0));
    std::thread::spawn(move || {
        assert_eq!(clone.id, 0);
        drop(clone);
    })
    .join()
    .unwrap();
    assert_eq!(stats.counts(), (1, 1, 1));
    exactly_once(&drops);
}

#[test]
fn marked_interior_node_is_eventually_reclaimed_by_clear() {
    let list = List::new();
    let stats = list.stats();
    {
        let guard = list.pin();
        list.push_front(1, &guard);
        list.mark_front(&guard);
        list.push_front(2, &guard);
        assert_eq!(list.unlink_removed(&guard), 0); // live prefix stops helper
        assert_eq!(list.iter(&guard).copied().collect::<Vec<_>>(), vec![2]);
    }
    drop(list);
    assert_eq!(stats.counts(), (2, 2, 2));
}

#[test]
fn list_concurrent_push_read_mark_unlink_and_clear() {
    let per_thread = if cfg!(miri) { 8 } else { 300 };
    let drops = counters(4 * per_thread);
    let list = List::new();
    let stats = list.stats();
    std::thread::scope(|scope| {
        for producer in 0..4 {
            let list = &list;
            let drops = &drops;
            scope.spawn(move || {
                for i in 0..per_thread {
                    let guard = list.pin();
                    list.push_front(
                        Tracked {
                            id: producer * per_thread + i,
                            drops: drops.clone(),
                        },
                        &guard,
                    );
                    if let Some(entry) = list.front_entry(&guard) {
                        assert!(entry.id < drops.len());
                    }
                    for value in list.iter(&guard).take(3) {
                        assert!(value.id < drops.len());
                    }
                    if i % 2 == 0 {
                        list.mark_front(&guard);
                        list.unlink_removed(&guard);
                    }
                    if i % 7 == 0 {
                        list.clear(&guard);
                    }
                }
            });
        }
    });
    drop(list);
    assert_eq!(stats.counts(), (drops.len(), drops.len(), drops.len()));
    exactly_once(&drops);
}

#[test]
#[should_panic(expected = "pin this list's domain")]
fn rejects_a_guard_from_another_domain() {
    let list = List::new();
    let foreign = concurrency_lab::reclaim::ReadDomain::default();
    list.push_front(1, &foreign.pin());
}

#[test]
fn mpsc_full_empty_reuse_and_returned_ownership() {
    let drops = counters(9);
    {
        let (p, mut c) = mpsc::channel::<Tracked, 4>();
        for id in 0..4 {
            p.try_push(Tracked {
                id,
                drops: drops.clone(),
            })
            .unwrap();
        }
        let returned = p
            .try_push(Tracked {
                id: 4,
                drops: drops.clone(),
            })
            .unwrap_err();
        assert_eq!(returned.id, 4);
        for id in 0..4 {
            assert_eq!(c.try_pop().unwrap().id, id);
        }
        assert!(matches!(c.try_pop(), Err(mpsc::PopError::Empty)));
        p.try_push(returned).unwrap();
        for id in 5..8 {
            p.try_push(Tracked {
                id,
                drops: drops.clone(),
            })
            .unwrap();
        }
        assert_eq!(c.try_pop().unwrap().id, 4);
        p.try_push(Tracked {
            id: 8,
            drops: drops.clone(),
        })
        .unwrap();
        // Destroy a partly full queue: remaining values must also be dropped.
    }
    exactly_once(&drops);
}

#[test]
fn mpsc_consumer_can_be_dropped_before_producers() {
    let drops = counters(1);
    let (p, c) = mpsc::channel::<Tracked, 2>();
    let other = p.clone();
    drop(c);
    p.try_push(Tracked {
        id: 0,
        drops: drops.clone(),
    })
    .unwrap();
    drop(p);
    assert_eq!(drops[0].load(Ordering::Relaxed), 0);
    drop(other);
    exactly_once(&drops);
}

fn concurrent_mpsc<const N: usize>() {
    let per_thread = if cfg!(miri) { 12 } else { 2_000 };
    let (p, mut c) = mpsc::channel::<u64, N>();
    let barrier = Barrier::new(5);
    let mut tracker = Tracker::new(4, per_thread);
    let mut expected = [0; 4];
    std::thread::scope(|scope| {
        for producer in 0..4 {
            let p = p.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                for i in 0..per_thread {
                    let mut value = encode(producer, i as u64);
                    loop {
                        match p.try_push(value) {
                            Ok(()) => break,
                            Err(v) => {
                                value = v;
                                std::hint::spin_loop();
                            }
                        }
                    }
                }
            });
        }
        barrier.wait();
        for _ in 0..4 * per_thread {
            let value = loop {
                if let Ok(value) = c.try_pop() {
                    break value;
                }
                std::hint::spin_loop();
            };
            tracker.record(value);
            let (producer, counter) = decode(value);
            assert_eq!(counter, expected[producer], "per-producer FIFO");
            expected[producer] += 1;
        }
    });
    assert!(tracker.is_complete());
    assert_eq!(c.try_pop(), Err(mpsc::PopError::Empty));
}

#[test]
fn mpsc_many_producers_tiny_ring() {
    concurrent_mpsc::<2>();
}

#[test]
fn mpsc_many_producers_larger_ring() {
    concurrent_mpsc::<64>();
}

#[test]
fn spsc_full_empty_reuse_and_drop() {
    let drops = counters(5);
    {
        let (mut p, mut c) = spsc::channel::<Tracked, 4>();
        for id in 0..3 {
            p.try_push(Tracked {
                id,
                drops: drops.clone(),
            })
            .unwrap();
        }
        let returned = p
            .try_push(Tracked {
                id: 3,
                drops: drops.clone(),
            })
            .unwrap_err();
        assert_eq!(c.try_pop().unwrap().id, 0);
        p.try_push(returned).unwrap();
        assert_eq!(c.try_pop().unwrap().id, 1);
        p.try_push(Tracked {
            id: 4,
            drops: drops.clone(),
        })
        .unwrap();
    }
    exactly_once(&drops);
}

#[test]
fn spsc_concurrent_fifo() {
    let count = if cfg!(miri) { 32 } else { 10_000 };
    let (mut p, mut c) = spsc::channel::<usize, 4>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for i in 0..count {
                while p.try_push(i).is_err() {
                    std::hint::spin_loop();
                }
            }
        });
        for i in 0..count {
            let value = loop {
                if let Some(value) = c.try_pop() {
                    break value;
                }
                std::hint::spin_loop();
            };
            assert_eq!(value, i);
        }
    });
    assert_eq!(c.try_pop(), None);
}

#[test]
fn queues_support_zero_sized_values() {
    let (p, mut c) = mpsc::channel::<(), 2>();
    p.try_push(()).unwrap();
    p.try_push(()).unwrap();
    assert!(p.try_push(()).is_err());
    assert_eq!(c.try_pop(), Ok(()));
    assert_eq!(c.try_pop(), Ok(()));
    let (mut p, mut c) = spsc::channel::<(), 2>();
    p.try_push(()).unwrap();
    assert!(p.try_push(()).is_err());
    assert_eq!(c.try_pop(), Some(()));
    assert_eq!(c.try_pop(), None);
}

#[test]
fn another_threads_guard_delays_destruction_after_clear() {
    let list = List::new();
    let drops = counters(1);
    list.push_front(
        Tracked {
            id: 0,
            drops: drops.clone(),
        },
        &list.pin(),
    );
    let loaded = Barrier::new(2);
    let cleared = Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let guard = list.pin();
            let borrowed = list.iter(&guard).next().unwrap();
            loaded.wait();
            cleared.wait();
            assert_eq!(drops[0].load(Ordering::Relaxed), 0);
            assert_eq!(borrowed.id, 0);
        });
        loaded.wait();
        {
            let guard = list.pin();
            list.clear(&guard);
            guard.flush();
        }
        assert_eq!(drops[0].load(Ordering::Relaxed), 0);
        cleared.wait();
    });
    exactly_once(&drops);
}
