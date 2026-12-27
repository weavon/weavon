//! The files of the archive of a bag.

use std::collections::BTreeSet;

use weavon_plugin_kit::doc::{concat, copy};
use weavon_plugin_kit::gzip;
use weavon_plugin_kit::work::{
    Kept, Work, check_fuel, push, release, sort_by_name, sort_by_name_and,
};
use weavon_plugin_kit::zip::{self, Archive, OtherName};
use weavon_plugin_kit::{compare, read, read_all};
use weavon_plugin_sdk::{Failure, Input, fueled};

use super::tar;
use crate::digest::Budget;
use crate::finding::Findings;
use crate::page::{count, text_units};

pub(super) const MAX_ITEMS: usize = 1 << 14;
const MAX_TAG_FILE_BYTES: u64 = 2 << 20;
/// The cap of a tar archive with gzip compression, before and after
/// decompression. The plugin keeps it in memory.
const MAX_TAR_IN_MEMORY_BYTES: u64 = 4 << 20;

const USUAL_RATIO: usize = 32;

const UNITS_PER_LOCAL_HEADER: u64 = 2_500;
/// The measured fuel to check an entry, and to check a byte of its path.
const UNITS_PER_ITEM: u64 = 4_000;
/// The measured fuel to move an entry in the list and to release it.
const UNITS_PER_MOVED_ITEM: u64 = 1_500;
const UNITS_PER_COMPARED_BYTE: u64 = 20;
pub(super) const UNITS_PER_PATH_BYTE: u64 = 130;
/// The measured fuel to read a small entry of a ZIP archive. The digest of a
/// file has this fuel in its padding ([`Budget::take`]).
const UNITS_PER_READ: u64 = 20_000;
/// The measured fuel to get and to check one byte of a file.
const UNITS_PER_BYTE: u64 = 12;
/// The measured fuel of the first block of a small file, and of each byte. A
/// small file uses more fuel for this block than for its digest.
const UNITS_OF_FIRST_BLOCK: u64 = 95_000;
const UNITS_PER_SMALL_BYTE: u64 = 90;
/// The measured fuel for one byte of a text file of a bag, with its output. No text
/// file needs less.
const UNITS_PER_TEXT_BYTE_WITH_OUTPUT: u64 = 100;
/// The measured fuel to read one byte of a tag file.
const UNITS_PER_TEXT_BYTE: u64 = 25;
const UNITS_PER_TRAILING_BYTE: u64 = 16;
/// The measured fuel to get one byte of a compressed archive from the host.
const UNITS_PER_INPUT_BYTE: u64 = 2;

pub(super) const NOT_UTF8: &str = "The path is not UTF-8.";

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
    pub(super) name_problem: Option<&'static str>,
    pub(super) other_names: Vec<OtherName>,
    /// The path in a tar header, when a different record has the full path. A
    /// program that does not know the record reads this path.
    pub(super) header_path: Option<HeaderPath>,
}

pub(super) struct HeaderPath {
    pub(super) text: String,
    /// The number of bytes in the header. The text can have more bytes, because a
    /// replacement character is in the place of each part that is not UTF-8.
    pub(super) len: usize,
    pub(super) name_field_len: usize,
}

#[derive(Default)]
pub(super) struct Text {
    pub(super) text: String,
    /// Tells that the archive has the text many times smaller than its length.
    /// The lines of such a text do not count as output.
    pub(super) is_repeated: bool,
}

impl Text {
    pub(super) fn spend(&self, budget: &mut Budget, units: u64) -> Result<(), Failure> {
        if self.is_repeated {
            budget.work().spend(1, units)
        } else {
            budget.spend_output(units)
        }
    }
}

enum Container<'i> {
    Zip(Archive<'i>),
    Tar(Bytes<'i>),
}

/// The files of a bag, in the order of their paths.
pub(super) struct Source<'i> {
    container: Container<'i>,
    files: Vec<Item>,
    is_repeated: bool,
}

pub(crate) fn is_gzip(head: &[u8]) -> bool {
    head.starts_with(&[0x1F, 0x8B, 8])
}

fn is_repeated(len: usize, stored: usize) -> bool {
    len > stored.saturating_mul(USUAL_RATIO)
}

/// Reads each member of a gzip file, because `tar` and `gzip` read them all.
/// Zero bytes can come after the last member.
fn gunzip(input: &Input, work: &Work) -> Result<Vec<u8>, Failure> {
    let compressed = read_all(input, MAX_TAR_IN_MEMORY_BYTES)?;
    work.spend(compressed.len(), UNITS_PER_INPUT_BYTE)?;
    let mut rest = compressed.as_slice();
    let mut bytes = Vec::new();
    loop {
        let len = gzip::decompress(rest, &mut bytes, MAX_TAR_IN_MEMORY_BYTES as usize, work)?;
        rest = rest.get(len..).unwrap_or_default();
        if rest.first().is_none_or(|&byte| byte == 0) {
            work.spend(rest.len(), UNITS_PER_TRAILING_BYTE)?;
            let is_end = rest.iter().all(|&byte| byte == 0);
            return is_end.then_some(bytes).ok_or(Failure::Malformed);
        }
    }
}

fn goes_out(path: &str) -> bool {
    path.starts_with(['/', '\\', '~'])
        || path.split(['/', '\\']).any(|part| part == "..")
        || path.as_bytes().get(1) == Some(&b':')
}

pub(super) fn path_problem(path: &str) -> Option<&'static str> {
    if path.contains('\0') {
        Some("The path has a zero byte.")
    } else if goes_out(path) {
        Some("The path goes out of the bag.")
    } else if path.contains('\\') {
        Some("The path has a backslash.")
    } else if !path.is_empty() && path.split('/').any(|part| matches!(part, "" | ".")) {
        Some("A part of the path is empty or is a dot.")
    } else {
        None
    }
}

/// The path of a folder with no slash at its end. The root folder keeps its slash.
fn folder_path(path: &str) -> &str {
    let folder = path.strip_suffix('/').filter(|folder| !folder.is_empty());
    folder.unwrap_or(path)
}

/// An archive from a system that is not Unix has no file type.
fn zip_kind(entry: &zip::Entry) -> Kind {
    const FILE_TYPE: u16 = 0o170_000;
    const FILE: u16 = 0o100_000;
    const FOLDER: u16 = 0o040_000;
    const LINK: u16 = 0o120_000;
    match (entry.unix_mode & FILE_TYPE, entry.name.ends_with('/')) {
        (LINK, _) => Kind::Link,
        (0 | FOLDER, true) => Kind::Folder,
        (0 | FILE, false) if !entry.is_dos_folder => Kind::File,
        // Some programs use the attributes, and other programs use the slash.
        _ => Kind::Other,
    }
}

/// The parts of `path` that select a file on a disk, each with a slash after
/// it. The paths `a//b`, `./a/b`, and `a/b/` select the same file.
fn place(path: &str) -> String {
    let mut place = String::with_capacity(path.len() + 1);
    for part in path.split('/').filter(|part| !matches!(*part, "" | ".")) {
        place.push_str(part);
        place.push('/');
    }
    place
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

/// `path` from the folder of the bag, or the full path when nothing is left.
fn shown<'p>(path: &'p str, base: &str) -> &'p str {
    let inside = path.strip_prefix(base).filter(|path| !path.is_empty());
    match inside.unwrap_or(path) {
        "" => "(no path)",
        path => path,
    }
}

fn other_program(path: &str, base: &str) -> String {
    let path = shown(path, base);
    concat(&[
        "A different program can read the path ",
        path,
        " for this entry.",
    ])
}

fn check_names(item: &Item, name: &str, base: &str, findings: &mut Findings) {
    if let Some(problem) = item.name_problem {
        findings.error(name, problem);
        return;
    }
    let others = &item.other_names;
    let is_different = |other: &&OtherName| matches!(other, OtherName::Different(_));
    if let Some(other) = others.iter().find(is_different) {
        findings.error(name, other_program(other.as_str(), base));
        return;
    }
    for other in others {
        if let OtherName::Utf8(path) = other {
            findings.warning(name, other_program(path, base));
        }
    }
}

/// Tells whether `short` is `path` with some characters removed. A program that
/// writes a path in a tar header removes its end, its middle, or each letter
/// that is not ASCII, or puts a question mark in the place of the letter. A
/// part of a letter is the replacement character.
fn is_short_form(short: &str, path: &str) -> bool {
    let mut letters = path.chars();
    short
        .chars()
        .all(|short| letters.any(|letter| stands_for(short, letter)))
}

fn stands_for(short: char, letter: char) -> bool {
    letter == short || (!letter.is_ascii() && matches!(short, '?' | '\u{FFFD}'))
}

/// The reason why two correct entries can have the same path in their headers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cut {
    TooLong,
    NotAscii,
}

/// The length of the name in a tar header.
const NAME_LEN: usize = 100;

fn is_cut_at_name_end(header: &HeaderPath, path: &str) -> bool {
    /// A program can remove these parts from the end of a full name.
    const REMOVED: [&str; 3] = ["", "/", "/."];
    let short = header.text.strip_prefix("./").unwrap_or(&header.text);
    let mut rest = path.chars();
    let mut next_is = |short| rest.next().is_some_and(|letter| stands_for(short, letter));
    if !short.chars().all(&mut next_is) {
        return false;
    }
    let rest = rest.as_str();
    REMOVED.iter().any(|removed| {
        let next = rest
            .strip_prefix(removed)
            .and_then(|rest| rest.chars().next());
        next.is_some_and(|next| header.name_field_len + removed.len() + next.len_utf8() > NAME_LEN)
    })
}

fn cut(header: &HeaderPath, path: &str, is_short: bool) -> Option<Cut> {
    /// A program can remove the slash at the end of the name.
    const MIN_LEN: usize = NAME_LEN - 1;
    /// The folder of the paths that 7-Zip writes for long paths.
    const SEVEN_ZIP: &str = "@PathCut/";
    let text = header.text.as_str();
    let inside = text.strip_prefix("./").unwrap_or(text);
    let full_len = path.len() + text.len() - inside.len();
    if header.len >= MIN_LEN && full_len > header.len.max(NAME_LEN) {
        let is_part = is_short || text.starts_with(SEVEN_ZIP);
        return is_part.then_some(Cut::TooLong);
    }
    let is_kept = |byte: &u8| byte.is_ascii() && *byte != b'?';
    let kept = folder_path(inside).bytes().filter(is_kept);
    let is_same = kept.eq(folder_path(path).bytes().filter(is_kept));
    (is_same && !path.is_ascii()).then_some(Cut::NotAscii)
}

/// Asks the host for the fuel to compare the parts of `path` a few times.
fn check_path(path: &str) -> Result<(), Failure> {
    const UNITS: u64 = 5_000;
    const UNITS_PER_BYTE: u64 = 400;
    check_fuel(UNITS + path.len() as u64 * UNITS_PER_BYTE)
}

/// A path that selects a file on a disk, with the entry that has it.
struct Placed<'i> {
    place: String,
    item: &'i Item,
    reading: Reading<'i>,
}

/// The programs that read a path.
enum Reading<'i> {
    /// Usual programs read [`Item::path`].
    Usual,
    /// A program with a different encoding reads this path.
    Encoding(&'i str),
    /// A program that reads only the header of a tar entry reads this path.
    Header(Header<'i>),
}

struct Header<'i> {
    path: &'i str,
    /// See [`is_short_form`].
    is_short: bool,
    is_cut_at_name_end: bool,
    cut: Option<Cut>,
    is_folder_of_full_path: bool,
}

/// The places of the entries, in an order that puts a folder before its files,
/// and a path of a header after each other path with its place.
fn places(items: &[Item]) -> Result<Kept<Vec<Placed<'_>>>, Failure> {
    let mut places = Kept::new(Vec::new());
    for item in items {
        check_path(&item.path)?;
        let full = place(&item.path);
        for name in &item.other_names {
            if let OtherName::Utf8(path) | OtherName::Cp437(path) = name {
                check_path(path)?;
                let placed = Placed {
                    place: place(path),
                    item,
                    reading: Reading::Encoding(path),
                };
                push(&mut places, placed)?;
            }
        }
        if let Some(path) = &item.header_path {
            check_path(&path.text)?;
            check_path(&item.path)?;
            let place = place(&path.text);
            let is_short = is_short_form(&place, &full);
            let is_cut_at_name_end = is_cut_at_name_end(path, &item.path);
            let header = Header {
                path: &path.text,
                is_short,
                is_cut_at_name_end,
                cut: if is_cut_at_name_end {
                    Some(Cut::TooLong)
                } else {
                    cut(path, &item.path, is_short)
                },
                is_folder_of_full_path: full.starts_with(&place),
            };
            let placed = Placed {
                place,
                item,
                reading: Reading::Header(header),
            };
            push(&mut places, placed)?;
        }
        let placed = Placed {
            place: full,
            item,
            reading: Reading::Usual,
        };
        push(&mut places, placed)?;
    }
    let is_header = |placed: &Placed| matches!(placed.reading, Reading::Header(_));
    sort_by_name_and(&mut places, |placed| &placed.place, is_header);
    Ok(places)
}

/// The problem of two entries that select one file on a disk. `previous` is
/// before `next` in the order of [`places`].
fn clash(previous: &Placed, next: &Placed) -> Option<&'static str> {
    let is_folder = |placed: &Placed| placed.item.kind == Kind::Folder;
    let are_folders = is_folder(previous) && is_folder(next);
    if previous.place == next.place && !are_folders {
        Some("The archive has more than one entry with this path.")
    } else if !is_folder(previous)
        && !previous.place.is_empty()
        && next.place.starts_with(&previous.place)
    {
        Some("A file has the path of a folder of this entry.")
    } else {
        None
    }
}

/// The offsets of the tar entries whose header path clashes with a different entry
/// in a program that reads only the headers.
fn clashing_headers(places: &[Placed]) -> Result<BTreeSet<u64>, Failure> {
    const UNITS_PER_PLACE: u64 = 600;
    const UNITS_PER_BYTE: u64 = 30;
    let bytes: usize = fueled(places).map(|placed| placed.place.len()).sum();
    check_fuel(places.len() as u64 * UNITS_PER_PLACE + bytes as u64 * UNITS_PER_BYTE)?;
    let in_header = places.iter().filter(|placed| match placed.reading {
        Reading::Usual => placed.item.header_path.is_none(),
        Reading::Encoding(_) => false,
        Reading::Header(_) => true,
    });
    let in_header = Kept::new(in_header.collect::<Vec<&Placed>>());
    let is_folder = |placed: &Placed| placed.item.kind == Kind::Folder;
    let is_too_long = |placed: &Placed| match &placed.reading {
        Reading::Header(header) => header.cut == Some(Cut::TooLong),
        _ => false,
    };
    // The header of a file can end at its folder, because the name of the file does
    // not fit. The other files of the folder are then correct.
    let is_own_folder = |placed: &Placed| match &placed.reading {
        Reading::Header(header) => is_too_long(placed) && header.is_folder_of_full_path,
        _ => false,
    };
    let mut clashing = BTreeSet::new();
    let mut file: Option<&str> = None;
    let mut groups = in_header.chunk_by(|a, b| a.place == b.place).peekable();
    while let Some(group) = groups.next() {
        let place = group.first().map_or("", |placed| &placed.place);
        let next = groups.peek().and_then(|group| group.first());
        let has_inside =
            !place.is_empty() && next.is_some_and(|next| next.place.starts_with(place));
        let is_in_file = file.is_some_and(|file| place.starts_with(file));
        let has_file = group.iter().any(|placed| !is_folder(placed));
        let has_folder = group.iter().any(|placed| is_folder(placed));
        let has_file_that_fits = group.iter().any(|one| !is_folder(one) && !is_too_long(one));
        let has_folder_that_fits = group.iter().any(|one| is_folder(one) && !is_too_long(one));
        for placed in group {
            let Reading::Header(header) = &placed.reading else {
                continue;
            };
            let is_clashing = match (is_folder(placed), header.cut) {
                (true, Some(Cut::TooLong)) => has_file_that_fits,
                (true, _) => has_file,
                (false, Some(Cut::TooLong)) => {
                    !header.is_folder_of_full_path && (has_inside || has_folder_that_fits)
                }
                (false, Some(Cut::NotAscii)) => has_inside || has_folder,
                (false, None) => has_inside || group.len() > 1,
            };
            if is_in_file || is_clashing {
                clashing.insert(placed.item.at);
            }
        }
        let is_file = |placed: &&Placed| !is_folder(placed) && !is_own_folder(placed);
        if !is_in_file && !place.is_empty() && group.iter().any(is_file) {
            file = Some(place);
        }
    }
    Ok(clashing)
}

/// Adds an error for a header path that a bag cannot have, that selects a different
/// file, or that clashes with a different header. Adds a warning for a path that is
/// not a short form of the full path. `previous` is before `placed` in the order of
/// [`places`].
fn check_header_path(
    placed: &Placed,
    header: &Header,
    is_clashing: bool,
    previous: Option<&Placed>,
    base: &str,
    findings: &mut Findings,
) {
    let item = placed.item;
    let is_other_file = previous.is_some_and(|previous| {
        previous.place == placed.place
            && previous.item.kind != Kind::Folder
            && !std::ptr::eq(previous.item, item)
    });
    let path = header.path.strip_prefix("./").unwrap_or(header.path);
    let inside = path.strip_prefix(base).unwrap_or(path);
    let is_wrong = if header.is_cut_at_name_end {
        // The last part of the start of a path can be empty or a dot.
        let folder = inside.rsplit_once('/').map_or("", |(folder, _)| folder);
        goes_out(inside) || path_problem(folder).is_some()
    } else {
        let plain = match item.kind {
            Kind::File => inside,
            _ => folder_path(inside),
        };
        placed.place.is_empty() || path_problem(plain).is_some()
    };
    let name = shown(&item.path, base);
    if is_other_file || is_clashing || is_wrong {
        findings.error(name, other_program(header.path, base));
    } else if !header.is_short {
        findings.warning(name, other_program(header.path, base));
    }
}

/// Adds a finding for each entry that a bag cannot have. `items` has the full
/// path of each entry of the archive.
fn check_entries(items: &[Item], base: &str, findings: &mut Findings) -> Result<(), Failure> {
    const UNITS_PER_RELEASED_PLACE: u64 = 500;
    let base_problem = path_problem(folder_path(base));
    let places = places(items)?;
    let header_clashes = clashing_headers(&places)?;
    let mut others = 0;
    let mut previous: Option<&Placed> = None;
    for placed in places.iter() {
        let item = placed.item;
        check_path(&placed.place)?;
        check_path(&item.path)?;
        if let Reading::Header(header) = &placed.reading {
            let is_clashing = header_clashes.contains(&item.at);
            check_header_path(placed, header, is_clashing, previous, base, findings);
            continue;
        }
        let clashing = previous.replace(placed);
        let problem = clashing.and_then(|previous| clash(previous, placed));
        if let Reading::Encoding(path) = placed.reading {
            if problem.is_some() {
                let name = shown(&item.path, base);
                findings.error(name, other_program(path, base));
            }
            continue;
        }
        let inside = item.path.strip_prefix(base);
        let path = inside.unwrap_or(&item.path);
        let plain = match item.kind {
            Kind::File => path,
            _ => folder_path(path),
        };
        let name = if path.is_empty() { "(no path)" } else { path };
        check_names(item, name, base, findings);
        let problems = [
            path_problem(plain).or(inside.and(base_problem)),
            match item.kind {
                Kind::File if path.is_empty() => Some("The path of the file is empty."),
                Kind::File | Kind::Folder => None,
                Kind::Link => Some("A bag cannot have a link."),
                Kind::Other => Some("The entry is not a file or a folder."),
            },
            problem,
        ];
        for problem in problems.into_iter().flatten() {
            findings.error(name, problem);
        }
        others += usize::from(inside.is_none() && item.kind == Kind::File);
    }
    if others > 0 {
        let files = count(others, "file that is", "files that are");
        let text = format!("The archive has {files} not in the folder of the bag.");
        findings.warning(base, text);
    }
    let count = places.len() as u64;
    release(places, count * UNITS_PER_RELEASED_PLACE);
    Ok(())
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
        budget: &mut Budget,
        findings: &mut Findings,
    ) -> Result<Self, Failure> {
        let work = budget.work().clone();
        let mut is_tar_repeated = false;
        let (container, items, units_per_header) = if head.starts_with(zip::LOCAL) {
            let left = work.left();
            let archive = Archive::open_with(input, ZIP, &work)?;
            let entries = archive.entries();
            work.spend(entries.len(), UNITS_PER_LOCAL_HEADER)?;
            let mut items = Kept::new(Vec::new());
            for (index, entry) in entries.iter().enumerate() {
                let (name_problem, other_names) = match archive.other_names(index) {
                    Ok(names) if entry.has_correct_name() => (None, names),
                    Ok(names) => (Some(NOT_UTF8), names),
                    Err(Failure::Malformed) => {
                        (Some("The entry has a damaged header."), Vec::new())
                    }
                    Err(failure) => return Err(failure),
                };
                for name in &other_names {
                    work.spend(name.as_str().len(), UNITS_PER_PATH_BYTE)?;
                }
                let item = Item {
                    path: entry.name.clone(),
                    kind: zip_kind(entry),
                    len: entry.size(),
                    at: index as u64,
                    name_problem,
                    other_names,
                    header_path: None,
                };
                push(&mut items, item)?;
            }
            let units = (left - work.left()) / items.len().max(1) as u64;
            (Container::Zip(archive), Kept::into_inner(items), units)
        } else {
            let bytes = if is_gzip(head) {
                let bytes = gunzip(input, &work)?;
                is_tar_repeated = is_repeated(bytes.len(), input.len() as usize);
                Bytes::Memory(bytes)
            } else {
                Bytes::Input(input)
            };
            let items = tar::items(&bytes, &work)?;
            (Container::Tar(bytes), items, tar::UNITS_PER_HEADER)
        };
        // After a failure the run ends, so it uses no fuel to release the entries.
        let container = Kept::new(container);
        let mut items = Kept::new(items);
        for item in fueled(items.iter_mut()) {
            // The folder of an archive is `.` or `./`.
            if item.path == "." && item.kind == Kind::Folder {
                item.path.clear();
            } else if let Some(path) = item.path.strip_prefix("./") {
                item.path = copy(path);
            }
            // Some programs ignore the data of a folder, and other programs
            // read the data as the next entries.
            if item.kind == Kind::Folder && item.len > 0 {
                item.kind = Kind::Other;
            }
        }
        let base = base(&items).ok_or(Failure::UnknownFormat)?;
        let is_file = |item: &Item| item.kind == Kind::File && item.path.starts_with(&base);
        let mut checks = 0;
        for item in items.iter() {
            let path = item.path.len() as u64 * UNITS_PER_PATH_BYTE;
            let units = UNITS_PER_ITEM + path + text_units(&item.path);
            checks += units;
            if is_file(item) && !is_tar_repeated {
                budget.gave_output(units_per_header);
                budget.spend_output(units)?;
            } else {
                work.spend(1, units)?;
            }
        }
        check_fuel(checks)?;
        check_entries(&items, &base, findings)?;
        let bytes: usize = items.iter().map(|item| item.path.len()).sum();
        let moves = items.len() as u64 * UNITS_PER_MOVED_ITEM;
        let compares = moves + bytes as u64 * UNITS_PER_COMPARED_BYTE;
        check_fuel(compares)?;
        items.retain(is_file);
        for item in items.iter_mut() {
            item.path.drain(..base.len());
        }
        // The last one of two files with the same path is the file that a
        // program gets when it writes the files of the archive to a disk.
        sort_by_name(&mut items, |item| &item.path);
        check_fuel(compares)?;
        items.dedup_by(|next, kept| {
            let is_same = next.path == kept.path;
            if is_same {
                std::mem::swap(next, kept);
            }
            is_same
        });
        Ok(Source {
            container: Kept::into_inner(container),
            files: Kept::into_inner(items),
            is_repeated: is_tar_repeated,
        })
    }

    pub(super) fn is_repeated(&self) -> bool {
        self.is_repeated
    }

    pub(super) fn files(&self) -> &[Item] {
        &self.files
    }

    /// The index of the file `path` in [`Source::files`].
    pub(super) fn find(&self, path: &str) -> Option<usize> {
        let files = &self.files;
        files
            .binary_search_by(|item| compare(item.path.as_bytes(), path.as_bytes()))
            .ok()
    }

    /// The measured fuel to get the file `index` from the archive.
    pub(super) fn read_units(&self, index: usize) -> u64 {
        const SMALL_BYTES: u64 = 4 << 10;
        // The fuel to decompress one byte, in addition to the fuel of the first block.
        const UNITS_PER_INFLATED_BYTE: u64 = 8;
        let len = self.files.get(index).map_or(0, |item| item.len);
        let units = UNITS_PER_READ + len * UNITS_PER_BYTE;
        match &self.container {
            Container::Zip(_) => {
                let small = len.min(SMALL_BYTES) * UNITS_PER_SMALL_BYTE;
                units + UNITS_OF_FIRST_BLOCK + small + len * UNITS_PER_INFLATED_BYTE
            }
            Container::Tar(_) => units,
        }
    }

    pub(super) fn read(&mut self, index: usize) -> Result<Vec<u8>, Failure> {
        let item = self.files.get(index).ok_or(Failure::Malformed)?;
        match &mut self.container {
            Container::Zip(archive) => {
                let index = usize::try_from(item.at).map_err(|_| Failure::Malformed)?;
                let is_compact = archive
                    .entries()
                    .get(index)
                    .is_some_and(zip::Entry::is_compact);
                let left = archive.work().left();
                let bytes = archive.read(index, ZIP.entry_bytes)?;
                // The caller takes the fuel of the bytes.
                let blocks = left - archive.work().left();
                let len = bytes.len() as u64;
                let mut usual = UNITS_PER_READ + len * UNITS_PER_BYTE;
                if is_compact {
                    usual += UNITS_OF_FIRST_BLOCK + len * UNITS_PER_SMALL_BYTE;
                }
                archive.work().give_back(blocks.min(usual));
                Ok(bytes)
            }
            Container::Tar(bytes) => bytes.read(item.at, item.len),
        }
    }

    /// Reads the UTF-8 text of the file `path`, or `None` when the bag does not
    /// have the file.
    pub(super) fn text(
        &mut self,
        path: &str,
        budget: &mut Budget,
    ) -> Result<Option<Text>, Failure> {
        let Some((index, item)) = self
            .find(path)
            .and_then(|index| Some((index, self.files.get(index)?)))
        else {
            return Ok(None);
        };
        if item.len > MAX_TAG_FILE_BYTES {
            return Err(Failure::Limit);
        }
        let is_repeated = match &self.container {
            Container::Zip(archive) => {
                let entry = archive.entries().get(item.at as usize);
                let stored = entry.map_or(0, zip::Entry::compressed_size);
                is_repeated(item.len as usize, stored as usize)
            }
            Container::Tar(_) => self.is_repeated,
        };
        let len = item.len;
        let mut text = Text {
            text: String::new(),
            is_repeated,
        };
        check_fuel(len * UNITS_PER_TEXT_BYTE_WITH_OUTPUT)?;
        budget.work().spend(1, UNITS_PER_READ)?;
        text.spend(budget, len * UNITS_PER_TEXT_BYTE)?;
        let bytes = self.read(index)?;
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let bytes = std::str::from_utf8(bytes).map_err(|_| Failure::Malformed)?;
        bytes.clone_into(&mut text.text);
        Ok(Some(text))
    }
}
