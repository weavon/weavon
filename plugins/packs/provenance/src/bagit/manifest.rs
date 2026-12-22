//! The text files of a bag, which are the manifests, `fetch.txt`,
//! `bagit.txt`, and `bag-info.txt`.

use weavon_plugin_sdk::Failure;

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

/// The lines of a manifest, with the failures of [`parse`].
pub(super) fn entries(text: &str) -> impl Iterator<Item = Result<Entry, Failure>> {
    lines(text).enumerate().map(|(index, line)| {
        if index == MAX_ROWS {
            return Err(Failure::Limit);
        }
        entry(line).ok_or(Failure::Malformed)
    })
}

pub(super) fn lines(text: &str) -> impl Iterator<Item = &str> {
    let lines = text.split(['\n', '\r']);
    lines.filter(|line| !line.trim().is_empty())
}

/// The programs `sha256sum` and `md5sum` write `*` before the path of a file
/// that they read as binary data, and some bags have it.
fn entry(line: &str) -> Option<Entry> {
    let (digest, path) = line.split_once([' ', '\t'])?;
    let path = path.trim_start_matches([' ', '\t']);
    let path = path.strip_prefix('*').unwrap_or(path);
    let digest = Digest::from_hex(digest)?;
    Algorithm::from_len(digest.0.len())?;
    (!path.is_empty()).then(|| Entry {
        digest,
        path: decode_path(path.strip_prefix("./").unwrap_or(path)),
    })
}

/// The algorithm of the manifest `text`, from the length of the first digest,
/// or `None` when the first line is not a line of a manifest.
pub(crate) fn detect(text: &str) -> Option<Algorithm> {
    let entry = entry(lines(text).next()?)?;
    Algorithm::from_len(entry.digest.0.len())
}

const ESCAPES: [(char, &str); 3] = [('%', "%25"), ('\n', "%0A"), ('\r', "%0D")];

/// Reads the three escapes of RFC 8493, section 2.1.3. A different `%` stays,
/// because old bags do not escape it.
fn decode_path(path: &str) -> String {
    let mut decoded = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(at) = rest.find('%') {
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

/// The lines of `fetch.txt`, with the failures of [`parse_fetch`].
pub(super) fn fetches(text: &str) -> impl Iterator<Item = Result<Fetch, Failure>> {
    lines(text).enumerate().map(|(index, line)| {
        if index == MAX_ROWS {
            return Err(Failure::Limit);
        }
        let (url, rest) = line.split_once([' ', '\t']).ok_or(Failure::Malformed)?;
        let rest = rest.trim_start_matches([' ', '\t']);
        let (len, path) = rest.split_once([' ', '\t']).ok_or(Failure::Malformed)?;
        Ok(Fetch {
            url: url.to_owned(),
            len: match len {
                "-" => None,
                len => Some(len.parse().map_err(|_| Failure::Malformed)?),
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
    let mut tags: Vec<(String, String)> = Vec::new();
    for line in lines(text) {
        if tags.len() == MAX_ROWS {
            return Err(Failure::Limit);
        }
        if line.starts_with([' ', '\t']) {
            let (_, value) = tags.last_mut().ok_or(Failure::Malformed)?;
            value.push(' ');
            value.push_str(line.trim());
            continue;
        }
        let (label, value) = line.split_once(':').ok_or(Failure::Malformed)?;
        tags.push((label.trim().to_owned(), value.trim().to_owned()));
    }
    Ok(tags)
}
