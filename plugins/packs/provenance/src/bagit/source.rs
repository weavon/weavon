//! The files of the archive of a bag.

use std::io::Read as _;

use flate2::bufread::GzDecoder;
use weavon_plugin_kit::zip::{self, Archive};
use weavon_plugin_kit::{read, read_all};
use weavon_plugin_sdk::{Failure, Input};

use super::tar;
use crate::finding::Findings;
use crate::page::count;

pub(super) const MAX_ITEMS: usize = 1 << 14;
const MAX_TAG_FILE_BYTES: u64 = 2 << 20;
/// The cap of a tar archive with gzip compression, before and after
/// decompression. The plugin keeps it in memory.
const MAX_TAR_IN_MEMORY_BYTES: u64 = 4 << 20;
const MAX_GZIP_MEMBERS: usize = 256;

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
                let start = usize::try_from(offset).map_err(|_| Failure::Malformed)?;
                let end = usize::try_from(end).map_err(|_| Failure::Malformed)?;
                let bytes = bytes.get(start..end);
                bytes.map(<[u8]>::to_vec).ok_or(Failure::Malformed)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Folder,
    Link,
    Other,
}

pub(super) struct Item {
    /// The path in the archive, and then from the folder of the bag.
    pub(super) path: String,
    pub(super) kind: Kind,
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

/// Reads each member of a gzip file, because `tar` and `gzip` read them all.
/// Zero bytes can come after the last member.
fn gunzip(input: &Input) -> Result<Vec<u8>, Failure> {
    let compressed = read_all(input, MAX_TAR_IN_MEMORY_BYTES)?;
    let mut rest = compressed.as_slice();
    let mut bytes = Vec::new();
    for _ in 0..MAX_GZIP_MEMBERS {
        let mut member = GzDecoder::new(rest);
        let cap = MAX_TAR_IN_MEMORY_BYTES + 1 - bytes.len() as u64;
        (&mut member)
            .take(cap)
            .read_to_end(&mut bytes)
            .map_err(|_| Failure::Malformed)?;
        if bytes.len() as u64 > MAX_TAR_IN_MEMORY_BYTES {
            return Err(Failure::Limit);
        }
        rest = member.into_inner();
        if rest.iter().all(|&byte| byte == 0) {
            return Ok(bytes);
        }
    }
    Err(Failure::Limit)
}

/// The problem of a path that some programs write to a different place. A
/// folder has no slash at its end here.
pub(super) fn path_problem(path: &str) -> Option<&'static str> {
    if path.contains('\0') {
        Some("The path has a zero byte.")
    } else if path.starts_with(['/', '\\', '~'])
        || path.split(['/', '\\']).any(|part| part == "..")
        || path.as_bytes().get(1) == Some(&b':')
    {
        Some("The path goes out of the bag.")
    } else if path.contains('\\') {
        Some("The path has a backslash.")
    } else if !path.is_empty() && path.split('/').any(|part| matches!(part, "" | ".")) {
        Some("A part of the path is empty or is a dot.")
    } else {
        None
    }
}

fn folder_path(path: &str) -> &str {
    path.strip_suffix('/').unwrap_or(path)
}

/// The kind of a ZIP entry. An archive from a system that is not Unix has no
/// file type.
fn zip_kind(entry: &zip::Entry) -> Kind {
    const FILE_TYPE: u16 = 0o170_000;
    const FILE: u16 = 0o100_000;
    const FOLDER: u16 = 0o040_000;
    const LINK: u16 = 0o120_000;
    match entry.unix_mode & FILE_TYPE {
        LINK => Kind::Link,
        0 | FILE | FOLDER if entry.name.ends_with('/') => Kind::Folder,
        0 | FILE | FOLDER => Kind::File,
        _ => Kind::Other,
    }
}

/// The parts that select a file on a disk. The paths `a//b` and `./a/b` select
/// the same file.
fn parts(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|part| !matches!(*part, "" | "."))
}

/// The folder of the bag, which is the folder of the `bagit.txt` that is
/// nearest to the top.
fn base(items: &[Item]) -> Option<String> {
    let files = items.iter().filter(|item| item.kind == Kind::File);
    let folders = files.filter_map(|item| {
        let folder = item.path.strip_suffix("bagit.txt")?;
        (folder.is_empty() || folder.ends_with('/')).then_some(folder)
    });
    folders
        .min_by_key(|folder| folder.matches('/').count())
        .map(str::to_owned)
}

/// Sorts `items` by path, and adds a finding for each entry that a bag cannot
/// have. `items` has the full path of each entry of the archive.
fn check_entries(items: &mut [Item], base: &str, findings: &mut Findings) {
    // The name of the folder of the bag can start with `~`, for example `~bag/`.
    let base_problem = path_problem(folder_path(base.trim_start_matches('~')));
    items.sort_by(|a, b| parts(&a.path).cmp(parts(&b.path)));
    let mut others = 0;
    let mut previous: Option<&Item> = None;
    for item in &*items {
        let inside = item.path.strip_prefix(base);
        let path = inside.unwrap_or(&item.path);
        let is_same = |previous: &Item| {
            let is_folder = previous.kind == Kind::Folder && item.kind == Kind::Folder;
            !is_folder && parts(&previous.path).eq(parts(&item.path))
        };
        let plain = match item.kind {
            Kind::File => path,
            _ => folder_path(path),
        };
        let problems = [
            path_problem(plain).or(inside.and(base_problem)),
            match item.kind {
                Kind::File | Kind::Folder => None,
                Kind::Link => Some("A bag cannot have a link."),
                Kind::Other => Some("The entry is not a file or a folder."),
            },
            previous
                .is_some_and(is_same)
                .then_some("The archive has more than one entry with this path."),
        ];
        for problem in problems.into_iter().flatten() {
            findings.error(path, problem);
        }
        others += usize::from(inside.is_none() && item.kind == Kind::File);
        previous = Some(item);
    }
    if others > 0 {
        let files = count(others, "file that is", "files that are");
        let text = format!("The archive has {files} not in the folder of the bag.");
        findings.warning(base, text);
    }
}

impl<'i> Source<'i> {
    /// Reads the names of the files of `input`, and adds a finding for each
    /// entry that a bag cannot have.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] for an archive with no `bagit.txt`, and the
    /// failures of a damaged archive.
    pub(super) fn open(
        input: &'i Input,
        head: &[u8],
        findings: &mut Findings,
    ) -> Result<Self, Failure> {
        let (container, mut items) = if head.starts_with(zip::LOCAL) {
            let archive = Archive::open(input, ZIP)?;
            let items = archive.entries().iter().enumerate();
            let items = items.map(|(index, entry)| Item {
                path: entry.name.clone(),
                kind: zip_kind(entry),
                len: entry.size(),
                at: index as u64,
            });
            let items = items.collect();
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
            // The folder of an archive is `.` or `./`.
            if item.path == "." && item.kind == Kind::Folder {
                item.path.clear();
            } else if let Some(path) = item.path.strip_prefix("./") {
                item.path = path.to_owned();
            }
            // Some programs ignore the data of a folder, and other programs
            // read the data as the next entries.
            if item.kind == Kind::Folder && item.len > 0 {
                item.kind = Kind::Other;
            }
        }
        let base = base(&items).ok_or(Failure::UnknownFormat)?;
        check_entries(&mut items, &base, findings);
        items.retain(|item| item.kind == Kind::File && item.path.starts_with(&base));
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
            Container::Zip(archive) => {
                let index = usize::try_from(item.at).map_err(|_| Failure::Malformed)?;
                archive.read(index, ZIP.entry_bytes)
            }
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
