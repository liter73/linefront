#[path = "../examples/golden/mod.rs"]
mod golden;

#[test]
fn golden_hash() {
    assert_eq!(golden::hash(), golden::HASH);
}

#[test]
fn threads_do_not_matter() {
    let with = |threads: usize| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
        pool.unwrap().install(golden::hash)
    };
    assert_eq!(with(1), with(4));
}
