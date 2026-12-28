//! The parts are at the top of the archive, or in one folder such as
//! `Report.pages/` when a program zipped the document bundle.

use weavon_plugin_kit::work::{Kept, check_fuel, sort_by_name};
use weavon_plugin_kit::zip::{Archive, Limits};
use weavon_plugin_sdk::{Failure, Input};

use crate::{MAX_ENTRIES, MAX_ENTRY_BYTES};

const ZIP: Limits = Limits {
    entries: MAX_ENTRIES,
    directory_bytes: 2 << 20,
    entry_bytes: MAX_ENTRY_BYTES,
    inflated_bytes: 32 << 20,
    ratio: 100,
};
/// The measured fuel to find the folders and the part of a name, for each of its bytes.
const UNITS_PER_NAME_BYTE: u64 = 200;
/// The measured fuel to look for a part in each folder of a name that has short folders.
const UNITS_PER_FOLDER_BYTE: u64 = 650;

const MAC_METADATA: &str = "__MACOSX/";
const MARKERS: [&str; 3] = ["Index/Document.iwa", "index.xml", "index.apxl"];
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

fn folder_prefixes(name: &str) -> impl Iterator<Item = &str> {
    std::iter::once("").chain(name.match_indices('/').map(|(at, _)| &name[..=at]))
}

/// The folder that is the start of each name with a part.
fn document_root<'n>(
    names: &[(&'n str, usize)],
    is_part: impl Fn(&str) -> bool,
) -> Result<Option<&'n str>, Failure> {
    let mut roots = Vec::new();
    for &(name, _) in names {
        check_fuel(name.len() as u64 * UNITS_PER_FOLDER_BYTE)?;
        let is_normal = relative(name, "").is_some();
        let mut folders = folder_prefixes(name).filter(|_| is_normal);
        roots.extend(folders.find(|folder| is_part(&name[folder.len()..])));
    }
    let Some(root) = roots.iter().copied().min_by_key(|root| root.len()) else {
        return Ok(None);
    };
    for other in roots {
        check_fuel(other.len() as u64 * UNITS_PER_NAME_BYTE)?;
        if !other.starts_with(root) {
            return Err(Failure::Malformed);
        }
    }
    Ok(Some(root))
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub(crate) part: Part,
    pub(crate) package_path: String,
    archive_index: usize,
}

pub(crate) struct Package<'i> {
    archive: Archive<'i>,
    entries: Kept<Vec<Entry>>,
}

impl<'i> Package<'i> {
    pub(crate) fn open(input: &'i Input) -> Result<Self, Failure> {
        let archive = Archive::open(input, ZIP)?;
        let mut names: Vec<(&str, usize)> = archive
            .entries()
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.name.as_str(), index))
            .filter(|(name, _)| !name.ends_with('/') && !name.starts_with(MAC_METADATA))
            .collect();
        sort_by_name(&mut names, |(name, _)| name);
        let root = match document_root(&names, |rest| MARKERS.contains(&rest))? {
            Some(root) => root,
            None => document_root(&names, |rest| Part::of(rest).is_some())?.unwrap_or_default(),
        };
        let mut entries = Kept::new(Vec::new());
        for &(name, archive_index) in &names {
            check_fuel(name.len() as u64 * UNITS_PER_NAME_BYTE)?;
            let part = relative(name, root).and_then(|path| Some((path, Part::of(path)?)));
            entries.extend(part.map(|(path, part)| Entry {
                part,
                package_path: path.to_owned(),
                archive_index,
            }));
        }
        Ok(Package { archive, entries })
    }

    pub(crate) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub(crate) fn first(&self, part: Part) -> Option<usize> {
        self.entries.iter().position(|entry| entry.part == part)
    }

    pub(crate) fn read(&mut self, index: usize, cap: u64) -> Result<Vec<u8>, Failure> {
        let entry = self.entries.get(index).ok_or(Failure::Malformed)?;
        let data = self.archive.read(entry.archive_index, cap);
        data.map_err(|failure| match failure {
            Failure::Encrypted => Failure::Malformed,
            failure => failure,
        })
    }
}
