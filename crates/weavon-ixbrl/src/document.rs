use std::collections::HashSet;

use crate::error::{Error, ErrorKind};
use crate::sha256;

/// One file, with the name that locators use for it.
#[derive(Debug, Clone, Copy)]
pub struct Document<'a> {
    name: &'a str,
    bytes: &'a [u8],
}

impl<'a> Document<'a> {
    /// Names the bytes of a file.
    ///
    /// # Errors
    ///
    /// `name` is empty, or it holds `#` or a control character. A locator
    /// cannot hold such a name.
    pub fn new(name: &'a str, bytes: &'a [u8]) -> Result<Self, Error> {
        if name.is_empty() || name.contains(|c: char| c == '#' || c.is_ascii_control()) {
            return Err(Error {
                document: name.to_owned(),
                line: None,
                kind: ErrorKind::DocumentName,
            });
        }
        Ok(Document { name, bytes })
    }

    /// The name of the file.
    #[must_use]
    pub fn name(&self) -> &'a str {
        self.name
    }

    pub(crate) fn revision(&self) -> Revision {
        Revision {
            source_id: self.name.to_owned(),
            digest: sha256::hex(self.bytes),
        }
    }

    /// The text of the file with no byte order mark.
    pub(crate) fn text(&self) -> Result<&'a str, Error> {
        let bytes = self
            .bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(self.bytes);
        std::str::from_utf8(bytes)
            .ok()
            .filter(|text| is_utf8_label(encoding_label(text), text.is_ascii()))
            .ok_or_else(|| Error {
                document: self.name.to_owned(),
                line: None,
                kind: ErrorKind::Encoding,
            })
    }
}

/// The version of a file that the facts come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    /// The name of the file.
    pub source_id: String,
    /// The SHA-256 of the bytes of the file, in lowercase hexadecimal.
    pub digest: String,
}

pub(crate) fn check_names(documents: &[Document<'_>]) -> Result<(), Error> {
    let mut names = HashSet::new();
    match documents.iter().find(|item| !names.insert(item.name)) {
        Some(repeated) => Err(Error {
            document: repeated.name.to_owned(),
            line: None,
            kind: ErrorKind::RepeatedDocument,
        }),
        None => Ok(()),
    }
}

fn encoding_label(text: &str) -> Option<&str> {
    let (declaration, _) = text.strip_prefix("<?xml")?.split_once("?>")?;
    let (_, value) = declaration.split_once("encoding")?;
    let value = value.trim_start().strip_prefix('=')?.trim_start();
    let quote = value.chars().next()?;
    value[quote.len_utf8()..].split(quote).next()
}

/// ASCII text has the same bytes in UTF-8 and in each of these encodings.
fn is_utf8_label(label: Option<&str>, is_ascii: bool) -> bool {
    let Some(label) = label.map(str::to_ascii_lowercase) else {
        return true;
    };
    label == "utf-8"
        || (is_ascii
            && ["ascii", "us-ascii", "utf8", "iso-8859-", "windows-125"]
                .iter()
                .any(|known| label.starts_with(known)))
}
