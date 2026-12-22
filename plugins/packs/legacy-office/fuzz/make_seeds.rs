//! Writes the seeds of `legacy_office_read` from the builders of the tests.

#[path = "../tests/fixtures/mod.rs"]
mod fixtures;

fn main() -> std::io::Result<()> {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/seeds/legacy_office_read");
    std::fs::create_dir_all(folder)?;
    let names = ["workbook.xls", "presentation.ppt", "document.doc"];
    for (name, file) in names.iter().zip(fixtures::damage::complete_files()) {
        std::fs::write(format!("{folder}/{name}"), file)?;
    }
    Ok(())
}
