//! Writes the seeds of `study_read` from the builders of the tests.

#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

fn main() -> std::io::Result<()> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/seeds/study_read");
    std::fs::create_dir_all(folder)?;
    let names = ["old.apkg", "new.apkg", "quiz.omr"];
    for (name, file) in names.iter().zip(fixtures::damage::complete_files()) {
        std::fs::write(format!("{folder}/{name}"), file)?;
    }
    Ok(())
}
