#[path = "../tests/support/workload.rs"]
mod workload;
fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if std::env::args().nth(1).as_deref() == Some("--emit") {
            for digest in workload::run() {
                println!("{digest}")
            }
            return;
        }
        let repeat = std::env::args()
            .nth(1)
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .max(1);
        let start = std::time::Instant::now();
        let mut hash = None;
        for _ in 0..repeat {
            hash = Some(workload::verify(&workload::run()))
        }
        println!(
            "{} batches of 230, {} us, {}",
            repeat,
            start.elapsed().as_micros(),
            hash.unwrap()
        );
    }
    #[cfg(target_arch = "wasm32")]
    std::hint::black_box(workload::verify(&workload::run()));
}
