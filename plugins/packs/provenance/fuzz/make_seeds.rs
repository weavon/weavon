//! Writes the seeds of `provenance_read` from the builders of the tests.

#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

fn main() -> std::io::Result<()> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/seeds/provenance_read");
    std::fs::create_dir_all(folder)?;
    for (name, file) in fixtures::complete_files() {
        std::fs::write(format!("{folder}/{name}"), file)?;
    }
    Ok(())
}
