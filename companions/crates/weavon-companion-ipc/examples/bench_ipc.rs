#[path = "../tests/support/probe.rs"]
mod probe;

fn main() -> weavon_companion_ipc::Result<()> {
    let stats = probe::run()?;
    println!(
        "rounds={} body_bytes={} fuel_bytes={} fuel_steps={} errors=0 elapsed_us={} encode_us={} slice_us={} stream_us={} compare_us={} invoice_session_us={}",
        stats.rounds,
        stats.body_bytes,
        stats.fuel_bytes,
        stats.fuel_steps,
        stats.elapsed.as_micros(),
        stats.encode.as_micros(),
        stats.slice.as_micros(),
        stats.stream.as_micros(),
        stats.compare.as_micros(),
        stats.invoice.as_micros()
    );
    Ok(())
}
