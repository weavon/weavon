//! The files of the archive of a bag.

use std::io::Read as _;

use flate2::read::GzDecoder;
use weavon_plugin_kit::zip::{self, Archive};
use weavon_plugin_kit::{read, read_all};
use weavon_plugin_sdk::{Failure, Input};

use super::tar;

pub(super) const MAX_ITEMS: usize = 1 << 14;
const MAX_TAG_FILE_BYTES: u64 = 2 << 20;
/// The cap of a tar archive with gzip compression, before and after
/// decompression. The plugin keeps it in memory.
const MAX_TAR_IN_MEMORY_BYTES: u64 = 4 << 20;

const ZIP: zip::Limits = zip::Limits {
    entries: MAX_ITEMS,
    directory_bytes: 4 << 20,
    entry_bytes: 4 << 20,
    inflated_bytes: 64 << 20,
    ratio: 200,
};

pub(super) enum Bytes<'i> {
    Input(&'i Input),
    Memory(Vec<u8>),
}

impl Bytes<'_> {
    pub(super) fn len(&self) -> u64 {
        match self {
            Bytes::Input(input) => input.len(),
            Bytes::Memory(bytes) => bytes.len() as u64,
        }
    }

    pub(super) fn read(&self, offset: u64, len: u64) -> Result<Vec<u8>, Failure> {
        match self {
            Bytes::Input(input) => read(input, offset, len, ZIP.entry_bytes),
            Bytes::Memory(bytes) => {
                let end = offset.checked_add(len).ok_or(Failure::Malformed)?;
                let bytes = bytes.get(offset as usize..end as usize);
                bytes.map(<[u8]>::to_vec).ok_or(Failure::Malformed)
            }
        }
    }
}

pub(super) struct Item {
    /// The path in the archive, and then from the folder of the bag.
    pub(super) path: String,
    pub(super) len: u64,
    /// The index of a ZIP entry, or the offset of a file in a tar archive.
    pub(super) at: u64,
}

enum Container<'i> {
    Zip(Archive<'i>),
    Tar(Bytes<'i>),
}

/// The files of a bag, in the order of their paths.
pub(super) struct Source<'i> {
    container: Container<'i>,
    files: Vec<Item>,
}

pub(crate) fn is_gzip(head: &[u8]) -> bool {
    head.starts_with(&[0x1F, 0x8B, 8])
}

fn gunzip(input: &Input) -> Result<Vec<u8>, Failure> {
    let compressed = read_all(input, MAX_TAR_IN_MEMORY_BYTES)?;
    let mut bytes = Vec::new();
    GzDecoder::new(compressed.as_slice())
        .take(MAX_TAR_IN_MEMORY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::Malformed)?;
    if bytes.len() as u64 > MAX_TAR_IN_MEMORY_BYTES {
        return Err(Failure::Limit);
    }
    Ok(bytes)
}

/// The length of each entry of a ZIP archive after decompression, in the order
/// of the central directory. [`Archive`] checks the directory first, and it
/// does not give the lengths. An entry with a ZIP64 length gets the length
/// `0xFFFF_FFFF`.
fn zip_sizes(input: &Input) -> Result<Vec<u64>, Failure> {
    const END: &[u8; 4] = b"PK\x05\x06";
    const CENTRAL: &[u8; 4] = b"PK\x01\x02";
    const HEADER_LEN: usize = 46;
    let u16_at = |bytes: &[u8], at: usize| {
        let bytes = bytes.get(at..)?.first_chunk()?;
        Some(u16::from_le_bytes(*bytes))
    };
    let u32_at = |bytes: &[u8], at: usize| {
        let bytes = bytes.get(at..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes))
    };
    let tail_len = input.len().min(22 + 0xFFFF);
    let tail_start = input.len() - tail_len;
    let tail = read(input, tail_start, tail_len, tail_len)?;
    let end = (0..tail.len())
        .rev()
        .find(|&at| {
            let record = tail.get(at..).unwrap_or_default();
            let comment = u16_at(record, 20).map(|len| usize::from(len) + 22);
            record.starts_with(END) && comment == Some(record.len())
        })
        .ok_or(Failure::Malformed)?;
    let end = tail.get(end..).unwrap_or_default();
    let size = u32_at(end, 12).ok_or(Failure::Malformed)?;
    let offset = u32_at(end, 16).ok_or(Failure::Malformed)?;
    let directory = read(input, offset.into(), size.into(), ZIP.directory_bytes)?;
    let mut sizes = Vec::new();
    let mut rest = directory.as_slice();
    while rest.starts_with(CENTRAL) {
        let len_at = |at| u16_at(rest, at).map(usize::from);
        let lens = [len_at(28), len_at(30), len_at(32)];
        let lens: Option<usize> = lens.into_iter().sum();
        let next = lens.ok_or(Failure::Malformed)? + HEADER_LEN;
        sizes.push(u32_at(rest, 24).ok_or(Failure::Malformed)?.into());
        rest = rest.get(next..).unwrap_or_default();
    }
    Ok(sizes)
}

/// The folder of the bag, which is the folder of the `bagit.txt` that is
/// nearest to the top.
fn base(items: &[Item]) -> Option<String> {
    let folders = items.iter().filter_map(|item| {
        let folder = item.path.strip_suffix("bagit.txt")?;
        (folder.is_empty() || folder.ends_with('/')).then_some(folder)
    });
    folders
        .min_by_key(|folder| folder.matches('/').count())
        .map(str::to_owned)
}

impl<'i> Source<'i> {
    /// Reads the names of the files of `input`.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] for an archive with no `bagit.txt`, and the
    /// failures of a damaged archive.
    pub(super) fn open(input: &'i Input, head: &[u8]) -> Result<Self, Failure> {
        let (container, mut items) = if head.starts_with(zip::LOCAL) {
            let archive = Archive::open(input, ZIP)?;
            let sizes = zip_sizes(input)?;
            let items = archive.entries().iter().zip(sizes).enumerate();
            let items = items.map(|(index, (entry, len))| Item {
                path: entry.name.clone(),
                len,
                at: index as u64,
            });
            let items = items.filter(|item| !item.path.ends_with('/')).collect();
            (Container::Zip(archive), items)
        } else {
            let bytes = if is_gzip(head) {
                Bytes::Memory(gunzip(input)?)
            } else {
                Bytes::Input(input)
            };
            let items = tar::items(&bytes)?;
            (Container::Tar(bytes), items)
        };
        for item in &mut items {
            if let Some(path) = item.path.strip_prefix("./") {
                item.path = path.to_owned();
            }
        }
        let base = base(&items).ok_or(Failure::UnknownFormat)?;
        items.retain(|item| item.path.starts_with(&base));
        for item in &mut items {
            item.path.drain(..base.len());
        }
        // The last one of two files with the same path is the file that a
        // program gets when it writes the files of the archive to a disk.
        items.sort_by(|a, b| a.path.cmp(&b.path));
        items.dedup_by(|next, kept| {
            let is_same = next.path == kept.path;
            if is_same {
                std::mem::swap(next, kept);
            }
            is_same
        });
        Ok(Source {
            container,
            files: items,
        })
    }

    pub(super) fn files(&self) -> &[Item] {
        &self.files
    }

    /// The index of the file `path` in [`Source::files`].
    pub(super) fn find(&self, path: &str) -> Option<usize> {
        let files = &self.files;
        files
            .binary_search_by(|item| item.path.as_str().cmp(path))
            .ok()
    }

    pub(super) fn read(&mut self, index: usize) -> Result<Vec<u8>, Failure> {
        let item = self.files.get(index).ok_or(Failure::Malformed)?;
        match &mut self.container {
            Container::Zip(archive) => archive.read(item.at as usize, ZIP.entry_bytes),
            Container::Tar(bytes) => bytes.read(item.at, item.len),
        }
    }

    /// Reads the UTF-8 text of the file `path`, or `None` when the bag does not
    /// have the file.
    pub(super) fn text(&mut self, path: &str) -> Result<Option<String>, Failure> {
        let Some(index) = self.find(path) else {
            return Ok(None);
        };
        if self
            .files
            .get(index)
            .is_some_and(|item| item.len > MAX_TAG_FILE_BYTES)
        {
            return Err(Failure::Limit);
        }
        let bytes = self.read(index)?;
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let text = std::str::from_utf8(bytes).map_err(|_| Failure::Malformed)?;
        Ok(Some(text.to_owned()))
    }
}
