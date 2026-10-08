use concurrency_lab::list::List;

fn main() {
    let stats;
    {
        let list = List::new();
        stats = list.stats();
        let local = list.register();
        let guard = local.pin(); // always pin BEFORE loading shared pointers
        list.push_front("B", &guard);
        list.push_front("A", &guard);
        println!("linked: {:?}", list.iter(&guard).collect::<Vec<_>>());
        let entry = list.front_entry(&guard).unwrap();
        let borrowed = list.iter(&guard).next().unwrap();

        list.mark_front(&guard);
        println!(
            "marked A; visible: {:?}",
            list.iter(&guard).collect::<Vec<_>>()
        );
        list.unlink_removed(&guard);
        println!(
            "unlinked A; Entry still reads {entry_value}; counts={:?}",
            stats.counts(),
            entry_value = *entry
        );
        drop(entry);
        guard.flush();
        println!(
            "Entry released; Guard still reads {borrowed}; counts={:?}",
            stats.counts()
        );
        assert_eq!(stats.counts(), (2, 1, 0));
        list.clear(&guard);
        assert_eq!(stats.counts(), (2, 2, 0));
        println!("clear detached B too; pinned counts={:?}", stats.counts());
    } // last guard, local handle, list/collector go away
    println!("collector drained: {:?}", stats.counts());
    assert_eq!(stats.counts(), (2, 2, 2));
}
