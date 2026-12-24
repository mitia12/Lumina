#[allow(dead_code)]
#[path = "../src/catalog.rs"]
mod catalog;

#[test]
#[ignore = "manual performance check with LUMINA_BENCH_FILES"]
fn current_folder() {
    use std::{sync::atomic::AtomicU64, time::Instant};
    let root = std::env::var_os("LUMINA_BENCH_FILES").expect("folder");
    let path = std::path::Path::new(&root);
    let mut samples = Vec::new();
    let mut data = Vec::new();
    for i in 0..12 {
        let start = Instant::now();
        data = catalog::scan(path, false, 0, &AtomicU64::new(0)).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.;
        if i > 0 {
            samples.push((ms * 100.).round() / 100.);
        }
    }
    let entries: Vec<serde_json::Value> = serde_json::from_slice(&data).unwrap();
    println!(
        "files={} bytes={} samples={samples:?}",
        entries.len(),
        data.len()
    );
    samples.sort_by(f64::total_cmp);
    println!("median={}ms", samples[5]);
}
