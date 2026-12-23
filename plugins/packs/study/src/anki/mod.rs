//! Anki packages. A package is a ZIP archive with the collection, which is
//! a `SQLite` database, and with the media files.

mod collection;
pub(crate) mod field;
mod fuel;
mod page;

use weavon_plugin_kit::work::Work;
use weavon_plugin_kit::zip::{Archive, Limits, RATIO_MIN_BYTES};
use weavon_plugin_sdk::{Failure, Input, Output};

use crate::sqlite::Database;
use crate::{MAX_COLLECTION_BYTES, MAX_ENTRIES, zstd};

use collection::Collection;

/// The name of the collection in a package. A new package also has a
/// `collection.anki2` for old programs, with one note that tells the reader
/// to update the program. So the newest name comes first.
const COLLECTIONS: [(&str, bool); 3] = [
    ("collection.anki21b", true),
    ("collection.anki21", false),
    ("collection.anki2", false),
];

const LIMITS: Limits = Limits {
    entries: MAX_ENTRIES,
    directory_bytes: 32 << 20,
    entry_bytes: MAX_COLLECTION_BYTES as u64,
    inflated_bytes: MAX_COLLECTION_BYTES as u64,
    ratio: 1_000,
};

/// The fuel for the steps of a package that can give no output, and for the texts
/// of a collection that is not usual. Each step takes its measured fuel or more,
/// so this budget can be near the limit of a restricted run.
const UNITS: u64 = 22_000_000;

pub(crate) fn write(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let names = COLLECTIONS.map(|(name, _)| name);
    let mut archive = Archive::open_files(input, LIMITS, &names, &Work::new(UNITS))?;
    let mut names = COLLECTIONS.into_iter();
    let (entry, is_zstd) = names
        .find_map(|(name, is_zstd)| Some((archive.find(name)?, is_zstd)))
        .ok_or(Failure::UnknownFormat)?;
    let work = archive.work().clone();
    let mut bytes = archive.read(entry, LIMITS.entry_bytes)?;
    drop(archive);
    if is_zstd {
        let cap = input.len().saturating_mul(LIMITS.ratio);
        let cap = cap.clamp(RATIO_MIN_BYTES, LIMITS.entry_bytes);
        bytes = zstd::decompress(&bytes, cap as usize, &work)?;
    }
    let collection = Collection::read(&Database::open(&bytes, &work)?, &work)?;
    drop(bytes);
    page::write(collection, &work, output)
}
