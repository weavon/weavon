//! ZIP archives for tests.

use weavon_archive::zip::ArchiveWriter;

/// An archive that stores `entries` with no compression.
pub fn stored_zip<D: AsRef<[u8]>>(entries: &[(&str, D)]) -> Vec<u8> {
    let mut archive = ArchiveWriter::new();
    for (name, data) in entries {
        archive.write_stored(name, data.as_ref()).unwrap();
    }
    archive.finish().unwrap()
}
