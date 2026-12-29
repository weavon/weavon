//! The identifiers of a manifest. Each type checks its text one time, when it is made.

use std::fmt;
use std::num::NonZeroU32;
use std::str::FromStr;

use crate::crypto::Sha256Digest;

/// A text or a number that a manifest type does not accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidValue {
    expected: &'static str,
}

impl InvalidValue {
    pub(crate) const fn new(expected: &'static str) -> Self {
        InvalidValue { expected }
    }

    /// Returns a description of the values that the type accepts.
    pub const fn expected(&self) -> &'static str {
        self.expected
    }
}

impl fmt::Display for InvalidValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "The value must be {}", self.expected)
    }
}

impl std::error::Error for InvalidValue {}

fn is_profile(text: &str) -> bool {
    text.len() <= 64
        && text.starts_with(|c: char| c.is_ascii_alphanumeric())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

macro_rules! token {
    ($(#[$doc:meta])* $name:ident, $valid:expr, $expected:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// Returns the text.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl FromStr for $name {
            type Err = InvalidValue;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                if ($valid)(text) {
                    Ok($name(text.to_owned()))
                } else {
                    Err(InvalidValue::new($expected))
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

token!(
    /// The opaque identifier of one send.
    ReviewId,
    |s: &str| s.strip_prefix("rev_").is_some_and(|id| {
        (16..=32).contains(&id.len()) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }),
    "rev_ followed by 16 to 32 lowercase hexadecimal digits"
);

token!(
    /// The opaque identifier of one block of a send.
    BlockId,
    |s: &str| s.strip_prefix("blk_").is_some_and(|id| {
        (1..=8).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
    }),
    "blk_ followed by 1 to 8 decimal digits"
);

token!(
    /// The identifier of a filing destination, for example `uspto-docx`.
    FilingProfileId,
    is_profile,
    "1 to 64 ASCII letters, digits, '_' or '-', with a letter or a digit first"
);

impl ReviewId {
    /// Returns the path of the local sidecar, relative to the project root.
    pub fn sidecar_path(&self) -> String {
        format!(".weavon/reviews/{self}.json")
    }
}

impl BlockId {
    /// Returns the identifier of the block at `index`, counted from 0. It
    /// holds only the position, so it tells nothing about the text.
    pub(crate) fn at_index(index: usize) -> Result<Self, InvalidValue> {
        format!("blk_{:04}", index.saturating_add(1)).parse()
    }
}

/// The path of the key file of one send, relative to the project root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HmacKeyRef(ReviewId);

impl HmacKeyRef {
    /// Returns the reference to the key of the review `review_id`.
    pub fn new(review_id: ReviewId) -> Self {
        HmacKeyRef(review_id)
    }
}

impl FromStr for HmacKeyRef {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.strip_prefix(".weavon/keys/")
            .and_then(|name| name.strip_suffix(".key"))
            .and_then(|id| id.parse().ok())
            .map(HmacKeyRef)
            .ok_or(InvalidValue::new(".weavon/keys/REVIEW_ID.key"))
    }
}

impl fmt::Display for HmacKeyRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, ".weavon/keys/{}.key", self.0)
    }
}

/// The Weavon version that wrote a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WeavonVersion(String);

impl WeavonVersion {
    /// Returns the text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for WeavonVersion {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (core, suffix) = match text.find(['+', '-']) {
            Some(at) => (&text[..at], Some(&text[at + 1..])),
            None => (text, None),
        };
        let numbers: Vec<&str> = core.split('.').collect();
        let core_is_valid = numbers.len() == 3
            && numbers
                .iter()
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let suffix_is_valid = suffix.is_none_or(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        });
        if core_is_valid && suffix_is_valid {
            Ok(WeavonVersion(text.to_owned()))
        } else {
            Err(InvalidValue::new("a version such as 0.4.0 or 0.4.0-rc.1"))
        }
    }
}

impl fmt::Display for WeavonVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The `w14:paraId` of a Word paragraph, from 1 to `0x7FFF_FFFF`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParaId(NonZeroU32);

impl ParaId {
    const MAX: u32 = 0x7FFF_FFFF;

    /// Returns the identifier with the value `value`.
    ///
    /// # Errors
    ///
    /// Returns an error when the value is 0 or above `0x7FFF_FFFF`.
    pub fn new(value: u32) -> Result<Self, InvalidValue> {
        NonZeroU32::new(value)
            .filter(|value| value.get() <= Self::MAX)
            .map(ParaId)
            .ok_or(InvalidValue::new("an integer from 1 to 2147483647"))
    }

    /// Returns the value.
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// The locator `PATH#PART` of a block, as ADR 0002 defines it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Locator(String);

impl Locator {
    /// Returns the text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Locator {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let is_valid = text.split_once('#').is_some_and(|(path, part)| {
            !path.is_empty() && !text.bytes().any(|b| b.is_ascii_control()) && is_locator_part(part)
        });
        if is_valid {
            Ok(Locator(text.to_owned()))
        } else {
            Err(InvalidValue::new("a locator such as report.docx#b12"))
        }
    }
}

impl fmt::Display for Locator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn is_locator_part(part: &str) -> bool {
    if is_numbered(part, 'p') || is_numbered(part, 'b') {
        return true;
    }
    if let Some(numbers) = part.strip_prefix('h') {
        return numbers.split('.').all(is_positive_number);
    }
    let Some((first, second)) = part.split_once('/') else {
        return false;
    };
    if is_numbered(first, 'p') && is_numbered(second, 'b') {
        return true;
    }
    !first.is_empty()
        && !first.contains(['\\', '?', '*', '[', ']', ':', '#'])
        && is_cell_range(second)
}

fn is_numbered(text: &str, prefix: char) -> bool {
    text.strip_prefix(prefix).is_some_and(is_positive_number)
}

pub(crate) fn is_positive_number(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit())
}

fn is_cell_range(text: &str) -> bool {
    match text.split_once(':') {
        None => cell(text).is_some(),
        Some((start, end)) => match (cell(start), cell(end)) {
            (Some(start), Some(end)) => start.0 <= end.0 && start.1 <= end.1,
            _ => false,
        },
    }
}

/// Returns the column and the row of an Excel cell from `A1` to `XFD1048576`.
fn cell(text: &str) -> Option<(u32, u32)> {
    let digits = text.find(|c: char| c.is_ascii_digit())?;
    let (letters, row) = text.split_at(digits);
    if letters.is_empty() || letters.len() > 3 || !is_positive_number(row) {
        return None;
    }
    let column = letters.bytes().try_fold(0u32, |column, b| {
        b.is_ascii_uppercase()
            .then(|| column * 26 + u32::from(b - b'A') + 1)
    })?;
    let row: u32 = row.parse().ok()?;
    (column <= 16_384 && row <= 1_048_576).then_some((column, row))
}

/// The object identifier of a Git object, with SHA-1 or SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GitOid(String);

impl FromStr for GitOid {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let is_hex = text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if is_hex && matches!(text.len(), 40 | 64) {
            Ok(GitOid(text.to_owned()))
        } else {
            Err(InvalidValue::new("40 or 64 lowercase hexadecimal digits"))
        }
    }
}

impl fmt::Display for GitOid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The path of a local source snapshot, relative to the project root.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SnapshotPath {
    source_digest: Sha256Digest,
    extension: Option<String>,
}

impl SnapshotPath {
    /// Returns the digest of the source in the snapshot.
    pub const fn source_digest(&self) -> Sha256Digest {
        self.source_digest
    }
}

impl FromStr for SnapshotPath {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let parse = || {
            let name = text.strip_prefix(".weavon/snapshots/")?;
            let (digest, extension) = match name.split_once('.') {
                Some((digest, extension)) => (digest, Some(extension)),
                None => (name, None),
            };
            let extension_is_valid = extension.is_none_or(|extension| {
                (1..=12).contains(&extension.len())
                    && extension
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            });
            extension_is_valid.then_some(SnapshotPath {
                source_digest: digest.parse().ok()?,
                extension: extension.map(str::to_owned),
            })
        };
        parse().ok_or(InvalidValue::new(".weavon/snapshots/SHA256.EXTENSION"))
    }
}

impl fmt::Display for SnapshotPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, ".weavon/snapshots/{}", self.source_digest)?;
        self.extension
            .iter()
            .try_for_each(|extension| write!(f, ".{extension}"))
    }
}

/// Returns `true` when `text` looks like a local file system path: a rooted
/// path, a Windows drive, a home directory, a UNC share or a parent directory.
pub(crate) fn is_local_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    let has_drive = matches!(bytes, [letter, b':', ..] if letter.is_ascii_alphabetic());
    has_drive || text.starts_with(['/', '~', '\\']) || text.contains("..")
}
