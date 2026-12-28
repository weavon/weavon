//! The text files of a bag, which are the manifests, `fetch.txt`,
//! `bagit.txt`, and `bag-info.txt`.

use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::text::{find, find_char, parse_number, split};
use weavon_plugin_kit::work::{Kept, push_text};
use weavon_plugin_sdk::{Failure, has_room, proceed};

use crate::MAX_ROWS;
use crate::digest::{Algorithm, Digest};

/// One line of a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The digest of the file.
    pub digest: Digest,
    /// The path of the file from the folder of the bag.
    pub path: String,
}

/// Reads the lines of a manifest. The digest comes first, then white space
/// and the path.
///
/// # Errors
///
/// [`Failure::Malformed`] for a line with no path or with a digest of an
/// unknown length, and
/// [`Failure::Limit`] for more than [`MAX_ROWS`] lines.
pub fn parse(text: &str) -> Result<Vec<Entry>, Failure> {
    entries(text).collect()
}

pub(super) fn entries(text: &str) -> impl Iterator<Item = Result<Entry, Failure>> {
    lines(text).enumerate().map(|(index, line)| {
        if index == MAX_ROWS {
            return Err(Failure::Limit);
        }
        entry(line).ok_or(Failure::Malformed)
    })
}

/// The lines of `text` that are not blank, while the run has the fuel to read each of them.
pub(super) fn lines(text: &str) -> impl Iterator<Item = &str> {
    const UNITS_PER_BYTE: u64 = 85;
    let lines = split(text, "\n").flat_map(|line| split(line, "\r"));
    lines.filter(|line| {
        let has_fuel = proceed(line.len() as u64 * UNITS_PER_BYTE);
        has_fuel && !line.trim().is_empty()
    })
}

/// The programs `sha256sum` and `md5sum` write `*` before the path of a file
/// that they read as binary data, and some bags have it.
fn entry(line: &str) -> Option<Entry> {
    let (digest, path) = line.split_once([' ', '\t'])?;
    let path = path.trim_start_matches([' ', '\t']);
    let path = path.strip_prefix('*').unwrap_or(path);
    Algorithm::from_len(digest.len() / 2)?;
    let digest = Digest::from_hex(digest)?;
    (!path.is_empty()).then(|| Entry {
        digest,
        path: decode_path(path.strip_prefix("./").unwrap_or(path)),
    })
}

/// The algorithm of the manifest `text`, from the length of the first digest,
/// or `None` when the first line is not a line of a manifest.
pub(crate) fn detect(text: &str) -> Option<Algorithm> {
    /// The measured fuel to read a line and the white space before it.
    const UNITS_PER_BYTE: u64 = 75;
    const UNITS_PER_SEARCHED_BYTE: u64 = 25;
    let is_end = |c: char| matches!(c, '\n' | '\r');
    let at = find_char(text, |c| !c.is_whitespace())?;
    let (before, after) = text.split_at_checked(at)?;
    let end = at + find_char(after, is_end).unwrap_or(after.len());
    if !proceed(at as u64 * UNITS_PER_SEARCHED_BYTE) {
        return None;
    }
    let start = before.rfind(is_end).map_or(0, |at| at + 1);
    if !proceed((end - start) as u64 * UNITS_PER_BYTE) {
        return None;
    }
    let entry = entry(text.get(start..end)?)?;
    Algorithm::from_len(entry.digest.0.len())
}

const ESCAPES: [(char, &str); 3] = [('%', "%25"), ('\n', "%0A"), ('\r', "%0D")];

/// Reads the three escapes of RFC 8493, section 2.1.3. A different `%` stays,
/// because old bags do not escape it.
fn decode_path(path: &str) -> String {
    let mut decoded = String::new();
    if !has_room(decoded.try_reserve_exact(path.len())) {
        return decoded;
    }
    let mut rest = path;
    while let Some(at) = find(rest, "%") {
        let (before, escape) = rest.split_at(at);
        decoded.push_str(before);
        let code = escape.get(..3).unwrap_or_default();
        let found = ESCAPES
            .iter()
            .find(|(_, known)| code.eq_ignore_ascii_case(known));
        let (c, len) = found.map_or(('%', 1), |(c, known)| (*c, known.len()));
        decoded.push(c);
        rest = escape.get(len..).unwrap_or_default();
    }
    decoded.push_str(rest);
    decoded
}

pub(crate) fn encode_path(path: &str) -> String {
    ESCAPES
        .iter()
        .fold(path.to_owned(), |path, (c, code)| path.replace(*c, code))
}

/// A file of `fetch.txt`, which the receiver of the bag must get from an
/// address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetch {
    /// The address of the file.
    pub url: String,
    /// The length in bytes, when the line has one.
    pub len: Option<u64>,
    /// The path of the file from the folder of the bag.
    pub path: String,
}

/// Reads the lines of `fetch.txt`.
///
/// # Errors
///
/// [`Failure::Malformed`] for a line that does not have an address, a length,
/// and a path, and [`Failure::Limit`] for more than [`MAX_ROWS`] lines.
pub fn parse_fetch(text: &str) -> Result<Vec<Fetch>, Failure> {
    fetches(text).collect()
}

pub(super) fn fetches(text: &str) -> impl Iterator<Item = Result<Fetch, Failure>> {
    lines(text).enumerate().map(|(index, line)| {
        if index == MAX_ROWS {
            return Err(Failure::Limit);
        }
        let (url, rest) = line.split_once([' ', '\t']).ok_or(Failure::Malformed)?;
        let rest = rest.trim_start_matches([' ', '\t']);
        let (len, path) = rest.split_once([' ', '\t']).ok_or(Failure::Malformed)?;
        Ok(Fetch {
            url: copy(url),
            len: match len {
                "-" => None,
                len => Some(parse_number(len).ok_or(Failure::Malformed)?),
            },
            path: decode_path(path.trim_start_matches([' ', '\t'])),
        })
    })
}

/// Reads the labels and the values of `bagit.txt` or `bag-info.txt`. A line
/// that starts with white space continues the value of the line before it.
///
/// # Errors
///
/// [`Failure::Malformed`] for a line with no colon and for a first line that
/// starts with white space, and [`Failure::Limit`] for more than [`MAX_ROWS`]
/// lines.
pub fn parse_tags(text: &str) -> Result<Vec<(String, String)>, Failure> {
    let mut tags: Kept<Vec<(String, String)>> = Kept::default();
    for line in lines(text) {
        if tags.len() == MAX_ROWS {
            return Err(Failure::Limit);
        }
        if line.starts_with([' ', '\t']) {
            let (_, value) = tags.last_mut().ok_or(Failure::Malformed)?;
            push_text(value, " ")?;
            push_text(value, line.trim())?;
            continue;
        }
        let (label, value) = line.split_once(':').ok_or(Failure::Malformed)?;
        tags.push((copy(label.trim()), copy(value.trim())));
    }
    Ok(Kept::into_inner(tags))
}
