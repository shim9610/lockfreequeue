use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct Value {
    id: usize,
    drops: Arc<Vec<AtomicUsize>>,
}

impl Drop for Value {
    fn drop(&mut self) {
        assert_eq!(self.drops[self.id].fetch_add(1, Ordering::Relaxed), 0);
    }
}

fn main() {
    let clear = std::env::args().any(|arg| arg == "--clear");
    let cleanup = std::env::args().any(|arg| arg == "--cleanup");
    let keys = [0_u64, 0, 0, 0, 0, 0, 1, 0, 1];
    let drops = Arc::new(
        (0..keys.len())
            .map(|_| AtomicUsize::new(0))
            .collect::<Vec<_>>(),
    );
    let map = crossbeam_skiplist::SkipMap::new();

    for (id, key) in keys.into_iter().enumerate() {
        drop(map.insert(
            key,
            Value {
                id,
                drops: drops.clone(),
            },
        ));
    }

    let _: Vec<_> = map.iter().map(|entry| *entry.key()).collect();

    if clear {
        map.clear();
    }
    if cleanup {
        drop(map.lower_bound(std::ops::Bound::<&u64>::Unbounded));
    }
    drop(map);

    for _ in 0..65_536 {
        let guard = crossbeam_epoch::pin();
        guard.flush();
    }

    let missing: Vec<_> = drops
        .iter()
        .enumerate()
        .filter_map(|(id, count)| (count.load(Ordering::Relaxed) == 0).then_some(id))
        .collect();
    println!("clear={clear} cleanup={cleanup} missing={missing:?}");
    assert!(missing.is_empty());
}
