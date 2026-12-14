//! A copy of a ZIP package that changes some parts and keeps the bytes of
//! each other entry.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::zip::{Archive, ArchiveError, ArchiveLimits, ArchiveWriter, RawEntry, STORED};

/// What happens to one entry of the source archive.
enum Change {
    Keep,
    Replace(Vec<u8>),
    Remove,
}

/// Changes to the parts of a ZIP package, such as DOCX, PPTX, XLSX, ODT, or
/// EPUB, that [`OpcOverlay::write`] applies to a copy.
///
/// The copy keeps the entry order. An entry with no change is a byte copy
/// of its local header, compressed data, and data descriptor
/// ([`ArchiveWriter::copy_raw`]), so its timestamps, flags, and extra fields
/// stay the same. `[Content_Types].xml` and the `.rels` parts change only
/// when a call replaces them.
pub struct OpcOverlay<'a> {
    archive: Archive<'a>,
    entries: Vec<(RawEntry<'a>, Change)>,
    index: HashMap<&'a str, usize>,
    added: Vec<(String, Vec<u8>)>,
}

/// The result of [`OpcOverlay::write`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct OverlayOutput {
    /// The ZIP bytes of the package.
    pub bytes: Vec<u8>,
    /// The replaced parts, in archive order.
    pub changed_parts: Vec<String>,
    /// The added parts, in the order of the calls.
    pub added_parts: Vec<String>,
    /// The removed parts, in archive order.
    pub removed_parts: Vec<String>,
    /// The number of entries that are byte copies of the source.
    pub kept_count: usize,
}

impl<'a> OpcOverlay<'a> {
    /// Opens the package in `bytes`. Each entry must have a valid local
    /// record ([`Archive::raw_entry`]).
    pub fn open(bytes: &'a [u8], limits: ArchiveLimits) -> Result<Self, ArchiveError> {
        let archive = Archive::open(bytes, limits)?;
        let raw = archive.raw_entries().collect::<Result<Vec<_>, _>>()?;
        let index = raw
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| Some((std::str::from_utf8(entry.name()).ok()?, idx)))
            .collect();
        let entries = raw.into_iter().map(|entry| (entry, Change::Keep)).collect();
        Ok(Self {
            archive,
            entries,
            index,
            added: Vec::new(),
        })
    }

    /// Returns the bytes of part `name`: the new bytes of a replaced or
    /// added part, or the decompressed bytes of a source part. Returns
    /// `Ok(None)` when the package has no such part. A read of a source part
    /// counts toward the limits of the archive.
    pub fn part(&mut self, name: &str) -> Result<Option<Cow<'_, [u8]>>, ArchiveError> {
        if let Some(&idx) = self.index.get(name) {
            return match self.entries.get(idx) {
                Some((_, Change::Keep)) => self
                    .archive
                    .read_index(idx)
                    .map(|bytes| Some(Cow::Owned(bytes))),
                Some((_, Change::Replace(bytes))) => Ok(Some(Cow::Borrowed(bytes))),
                Some((_, Change::Remove)) | None => Ok(None),
            };
        }
        Ok(self
            .added
            .iter()
            .find(|(added, _)| added == name)
            .map(|(_, bytes)| Cow::Borrowed(bytes.as_slice())))
    }

    /// Sets the bytes of part `name`. A source part keeps its position, its
    /// compression method, and its time. Returns an error when the package
    /// has no part `name`.
    pub fn replace(&mut self, name: impl Into<String>, bytes: Vec<u8>) -> Result<(), ArchiveError> {
        let name = name.into();
        if let Some(&idx) = self.index.get(name.as_str()) {
            if let Some((_, change @ (Change::Keep | Change::Replace(_)))) =
                self.entries.get_mut(idx)
            {
                *change = Change::Replace(bytes);
                return Ok(());
            }
        } else if let Some((_, added)) = self.added.iter_mut().find(|(added, _)| *added == name) {
            *added = bytes;
            return Ok(());
        }
        Err(part_error(&name, "the package has no part"))
    }

    /// Adds part `name` after the source entries. A part that
    /// [`OpcOverlay::remove`] removed comes back in its source position.
    /// Returns an error when the package already has a part `name`.
    ///
    /// The overlay does not change `[Content_Types].xml` or the relationship
    /// parts. Replace them when the new part needs a content type or a
    /// relationship.
    pub fn add(&mut self, name: impl Into<String>, bytes: Vec<u8>) -> Result<(), ArchiveError> {
        let name = name.into();
        let exists = match self.index.get(name.as_str()) {
            Some(&idx) => match self.entries.get_mut(idx) {
                Some((_, change @ Change::Remove)) => {
                    *change = Change::Replace(bytes);
                    return Ok(());
                }
                _ => true,
            },
            None => self.added.iter().any(|(added, _)| *added == name),
        };
        if exists {
            return Err(part_error(&name, "the package already has a part"));
        }
        self.added.push((name, bytes));
        Ok(())
    }

    /// Removes part `name`. Returns an error when the package has no part
    /// `name`.
    pub fn remove(&mut self, name: &str) -> Result<(), ArchiveError> {
        if let Some(&idx) = self.index.get(name)
            && let Some((_, change)) = self.entries.get_mut(idx)
            && !matches!(change, Change::Remove)
        {
            *change = Change::Remove;
            return Ok(());
        }
        if let Some(pos) = self.added.iter().position(|(added, _)| added == name) {
            self.added.remove(pos);
            return Ok(());
        }
        Err(part_error(name, "the package has no part"))
    }

    /// Writes the package. A replaced source part is stored when its source
    /// entry is stored, and deflated otherwise. Added parts are deflated.
    pub fn write(self) -> Result<OverlayOutput, ArchiveError> {
        let mut writer = ArchiveWriter::new();
        let mut output = OverlayOutput {
            bytes: Vec::new(),
            changed_parts: Vec::new(),
            added_parts: Vec::new(),
            removed_parts: Vec::new(),
            kept_count: 0,
        };
        for (idx, (entry, change)) in self.entries.into_iter().enumerate() {
            let name = String::from_utf8_lossy(entry.name());
            match change {
                Change::Keep => {
                    writer.copy_raw(&entry)?;
                    output.kept_count += 1;
                }
                Change::Replace(bytes) => {
                    let time = self.archive.entry_modified(idx);
                    if entry.method() == STORED {
                        writer.write_stored_with_time(&name, &bytes, time)?;
                    } else {
                        writer.write_deflated_with_time(&name, &bytes, time)?;
                    }
                    output.changed_parts.push(name.into_owned());
                }
                Change::Remove => output.removed_parts.push(name.into_owned()),
            }
        }
        for (name, bytes) in self.added {
            writer.write_deflated(&name, &bytes)?;
            output.added_parts.push(name);
        }
        output.bytes = writer.finish()?;
        Ok(output)
    }
}

fn part_error(name: &str, detail: &str) -> ArchiveError {
    ArchiveError::Write {
        detail: format!("{detail} '{name}'").into(),
    }
}

#[cfg(test)]
mod tests;
