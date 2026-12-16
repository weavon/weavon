//! The parts are at the top of the archive, or in one folder such as
//! `Report.pages/` when a program zipped the document bundle.

use weavon_archive::zip::{Archive, ArchiveError, ArchiveLimits};
use weavon_plugin_sdk::Failure;

use crate::{MAX_ENTRIES, MAX_ENTRY_BYTES, MAX_INFLATED_BYTES, MAX_INPUT_BYTES, MAX_RATIO};

const MAC_METADATA: &str = "__MACOSX/";
const PREVIEWS: [&str; 5] = [
    "preview.jpg",
    "preview-web.jpg",
    "preview-micro.jpg",
    "QuickLook/Preview.jpg",
    "QuickLook/Thumbnail.jpg",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    Document,
    Stylesheet,
    Slide,
    MasterSlide,
    Table,
    OtherIwa,
    /// `index.xml` of Pages or Numbers '09
    LegacyIndex,
    /// `index.apxl` of Keynote '09
    LegacyPresentation,
    Preview,
}

impl Part {
    fn of(name: &str) -> Option<Part> {
        match name {
            "Index/Document.iwa" => return Some(Part::Document),
            "Index/DocumentStylesheet.iwa" => return Some(Part::Stylesheet),
            "index.xml" => return Some(Part::LegacyIndex),
            "index.apxl" => return Some(Part::LegacyPresentation),
            _ if PREVIEWS.contains(&name) => return Some(Part::Preview),
            _ => {}
        }
        let stem = name.strip_prefix("Index/")?.strip_suffix(".iwa")?;
        Some(if stem == "Slide" || stem.starts_with("Slide-") {
            Part::Slide
        } else if stem.starts_with("MasterSlide") {
            Part::MasterSlide
        } else if stem.starts_with("Tables/") {
            Part::Table
        } else {
            Part::OtherIwa
        })
    }

    pub(crate) fn is_decoded(self) -> bool {
        matches!(
            self,
            Part::Document | Part::Stylesheet | Part::Slide | Part::Table
        )
    }

    pub(crate) fn is_iwa(self) -> bool {
        self.is_decoded() || matches!(self, Part::MasterSlide | Part::OtherIwa)
    }
}

fn relative<'n>(name: &'n str, root: &str) -> Option<&'n str> {
    let rest = name.strip_prefix(root)?;
    let normal = rest
        .split('/')
        .all(|part| !matches!(part, "" | "." | "..") && !part.contains('\\'));
    normal.then_some(rest)
}

fn root_of<'n>(names: &[&'n str]) -> &'n str {
    if names
        .iter()
        .any(|name| relative(name, "").and_then(Part::of).is_some())
    {
        return "";
    }
    let Some(first) = names.first() else {
        return "";
    };
    let folder = first.split_inclusive('/').next().unwrap_or_default();
    let shared = folder.ends_with('/') && names.iter().all(|name| name.starts_with(folder));
    if shared { folder } else { "" }
}

fn archive_failure(error: ArchiveError) -> Failure {
    match error {
        ArchiveError::InputTooLarge { .. }
        | ArchiveError::TooManyEntries { .. }
        | ArchiveError::EntryTooLarge { .. }
        | ArchiveError::TotalTooLarge { .. }
        | ArchiveError::CompressionRatioExceeded { .. } => Failure::Limit,
        _ => Failure::Malformed,
    }
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) part: Part,
    pub(crate) archive_name: String,
    pub(crate) package_path: String,
}

pub(crate) struct Package<'a> {
    archive: Archive<'a>,
    entries: Vec<Entry>,
}

impl<'a> Package<'a> {
    pub(crate) fn open(bytes: &'a [u8]) -> Result<Self, Failure> {
        let limits = ArchiveLimits {
            max_input: MAX_INPUT_BYTES,
            max_entries: MAX_ENTRIES,
            max_total: MAX_INFLATED_BYTES,
            max_entry: MAX_ENTRY_BYTES,
            max_ratio: Some(MAX_RATIO),
        };
        let archive = Archive::open(bytes, limits).map_err(archive_failure)?;
        let mut names: Vec<&str> = archive
            .entry_names()
            .into_iter()
            .filter(|name| !name.ends_with('/') && !name.starts_with(MAC_METADATA))
            .collect();
        names.sort_unstable();
        let root = root_of(&names);
        let entries = names
            .iter()
            .filter_map(|name| {
                let path = relative(name, root)?;
                Some(Entry {
                    part: Part::of(path)?,
                    archive_name: (*name).to_owned(),
                    package_path: path.to_owned(),
                })
            })
            .collect();
        Ok(Package { archive, entries })
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub(crate) fn first(&self, part: Part) -> Option<usize> {
        self.entries.iter().position(|entry| entry.part == part)
    }

    pub(crate) fn read(&mut self, index: usize) -> Result<Vec<u8>, Failure> {
        let entry = self.entries.get(index).ok_or(Failure::Malformed)?;
        self.archive
            .read(&entry.archive_name)
            .map_err(archive_failure)?
            .ok_or(Failure::Malformed)
    }
}
