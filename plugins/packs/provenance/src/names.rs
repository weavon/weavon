//! The names in a file, which can be long and can be the same in many records.

use std::collections::{BTreeMap, HashMap};

use weavon_plugin_kit::work::{can_find_name, can_hold};
use weavon_plugin_sdk::{Failure, has_room, proceed};

/// Tells whether the run has the fuel and the memory to compare, to hash, and to copy
/// `texts`. Without them, this ends the run as [`proceed`] does.
pub(crate) fn can_compare(texts: &[&str]) -> bool {
    const UNITS_PER_BYTE: u64 = 200;
    const LARGE_BYTES: usize = 512 << 10;
    let bytes: usize = texts.iter().map(|text| text.len()).sum();
    proceed(bytes as u64 * UNITS_PER_BYTE) && (bytes < LARGE_BYTES || can_hold(2 * bytes))
}

/// Asks the host for the fuel and the memory of `texts`, as [`can_compare`] does.
///
/// # Errors
///
/// [`Failure::Limit`] when the fuel or the memory is not sufficient.
pub(crate) fn check_texts(texts: &[&str]) -> Result<(), Failure> {
    can_compare(texts).then_some(()).ok_or(Failure::Limit)
}

/// An empty table with the room for `len` names. A table that grows computes the hash of
/// each of its names again, and it cannot ask the host for this fuel. Without the memory,
/// this gives `None` and ends the run as [`proceed`] does.
pub(crate) fn table<'n, T>(len: usize) -> Option<HashMap<&'n str, T>> {
    let mut names = HashMap::new();
    has_room(names.try_reserve(len)).then_some(names)
}

/// Each different name of `names` in the order of the names, with the number of times that
/// it is there.
pub(crate) fn totals<'n>(names: impl IntoIterator<Item = &'n str>) -> Vec<(&'n str, usize)> {
    let mut totals = BTreeMap::new();
    for name in names {
        if !can_find_name(name.len()) {
            break;
        }
        *totals.entry(name).or_default() += 1;
    }
    totals.into_iter().collect()
}
