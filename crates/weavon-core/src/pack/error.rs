use std::fmt;
use std::io;

use super::PackKind;
use crate::diagnostics::{Diagnostic, DiagnosticEntry};
use crate::revision::Sha256Digest;

/// The reason that Weavon refuses a pack, an index or an install.
///
/// [`PackError::code`] gives the stable code of `docs/adr/0011-errors.md`.
/// A program branches on the code or on the variant, not on the message.
#[derive(Debug)]
#[non_exhaustive]
pub enum PackError {
    /// A read or a write failed.
    Io(io::Error),
    /// The file does not start with the magic bytes `WVPK`.
    BadMagic,
    /// The format version of the header is not the version of this reader.
    UnsupportedVersion(u16),
    /// The file ends before the end of the header, the manifest or the
    /// signature.
    Truncated,
    /// The manifest is larger than [`PackLimits::max_manifest_bytes`](super::PackLimits::max_manifest_bytes).
    #[non_exhaustive]
    ManifestTooLarge {
        /// The length of the manifest that the header gives.
        len: u64,
        /// The limit.
        limit: u64,
    },
    /// `index.json` is larger than [`PackLimits::max_index_bytes`](super::PackLimits::max_index_bytes).
    #[non_exhaustive]
    IndexTooLarge {
        /// The length of `index.json`.
        len: u64,
        /// The limit.
        limit: u64,
    },
    /// The manifest names more files than [`PackLimits::max_files`](super::PackLimits::max_files).
    #[non_exhaustive]
    TooManyFiles {
        /// The count of files.
        count: usize,
        /// The limit.
        limit: usize,
    },
    /// The files, or the bytes after the signature, are larger in total
    /// than [`PackLimits::max_total_bytes`](super::PackLimits::max_total_bytes),
    /// or the index gives a pack size above the largest pack that the
    /// limits permit.
    #[non_exhaustive]
    TooLarge {
        /// The total size. It is [`u64::MAX`] when the sum overflows.
        total: u64,
        /// The limit.
        limit: u64,
    },
    /// A file is larger than the limit of [`VerifiedPack::read_file`](super::VerifiedPack::read_file),
    /// or `plugin.json` is larger than [`PluginDescriptor::MAX_BYTES`](super::PluginDescriptor::MAX_BYTES).
    #[non_exhaustive]
    FileTooLarge {
        /// The path of the file.
        path: String,
        /// The size of the file.
        size: u64,
        /// The limit.
        limit: u64,
    },
    /// The signature is not a valid Ed25519 signature of the message by
    /// the key, or no root key signed the index.
    BadSignature,
    /// The index has no signing key with this `key_id`.
    UnknownKey(String),
    /// The index revokes the signing key with this `key_id`.
    RevokedKey(String),
    /// The index revokes the pack file with this SHA-256.
    RevokedPack(Sha256Digest),
    /// The index has a lower `sequence` than the last index that Weavon
    /// accepted, by rule 9.
    #[non_exhaustive]
    RollbackDetected {
        /// The `sequence` of the last accepted index.
        previous: u64,
        /// The `sequence` of the refused index.
        received: u64,
    },
    /// `index.json` does not match the schema of rule 8.
    InvalidIndex(String),
    /// The manifest does not match the schema of rule 2.
    InvalidManifest(String),
    /// `plugin.json` does not match the schema of
    /// [`PluginDescriptor`](super::PluginDescriptor), or the pack of the
    /// descriptor is not of kind `wasm`.
    InvalidDescriptor(String),
    /// A pack name is not a lowercase letter or digit followed by lowercase
    /// letters, digits, `_` and `-`.
    InvalidName(String),
    /// A file path is not a relative path of `/`-separated parts with no
    /// `.`, `..`, `\`, `:` or control character, with no part that ends
    /// with `.` or a space, and with no Windows device name such as `CON`.
    InvalidPath(String),
    /// Two files of the manifest share bytes, by rule 3.
    #[non_exhaustive]
    OverlappingFiles {
        /// The path of the file that starts first.
        first: String,
        /// The path of the file that starts inside the first.
        second: String,
    },
    /// The file with this path starts before the end of the signature or
    /// ends after the end of the pack, by rule 3.
    FileOutOfRange(String),
    /// The licence expression of a file is not an SPDX expression, or names
    /// a licence that `docs/adr/0004-seams.md` does not permit in a pack of
    /// its kind.
    #[non_exhaustive]
    LicenceRefused {
        /// The path of the file.
        path: String,
        /// The licence expression.
        licence: String,
    },
    /// The licence expression of the file with this path names `MPL-2.0`,
    /// and its notice is empty or only white space. A wasm pack holds the
    /// MPL-2.0 notice of each such file, by `docs/adr/0004-seams.md`.
    MissingNotice(String),
    /// A pack of kind `executable` has no `target`, or a pack of a
    /// different kind has one.
    InvalidTarget(PackKind),
    /// The bytes of the file with this path have a different SHA-256 than
    /// the manifest gives.
    FileHashMismatch(String),
    /// The pack file has a different SHA-256 than the index gives.
    #[non_exhaustive]
    PackHashMismatch {
        /// The SHA-256 of the index.
        expected: Sha256Digest,
        /// The SHA-256 of the pack file.
        actual: Sha256Digest,
    },
    /// The pack file has a different size than the index gives.
    #[non_exhaustive]
    SizeMismatch {
        /// The size of the index.
        expected: u64,
        /// The size of the pack file.
        actual: u64,
    },
    /// The index lists no pack with this name.
    UnknownPack(String),
    /// The pack has no file with this path.
    NoSuchFile(String),
}

impl PackError {
    /// Returns the stable code of the diagnostic.
    ///
    /// | Code | Variants |
    /// | --- | --- |
    /// | `E_IO` | [`PackError::Io`] |
    /// | `E_PACK_FORMAT` | the header, the manifest layout, the plugin descriptor, names, paths and targets |
    /// | `E_PACK_LIMIT` | each limit of [`PackLimits`](super::PackLimits) and of a read |
    /// | `E_PACK_SIGNATURE` | [`PackError::BadSignature`] |
    /// | `E_PACK_UNKNOWN_KEY` | [`PackError::UnknownKey`] |
    /// | `E_PACK_REVOKED` | [`PackError::RevokedKey`], [`PackError::RevokedPack`] |
    /// | `E_PACK_ROLLBACK` | [`PackError::RollbackDetected`] |
    /// | `E_PACK_INDEX` | [`PackError::InvalidIndex`] |
    /// | `E_PACK_LICENCE` | [`PackError::LicenceRefused`], [`PackError::MissingNotice`] |
    /// | `E_PACK_HASH` | a SHA-256 or a size that differs |
    /// | `E_PACK_NOT_FOUND` | [`PackError::UnknownPack`], [`PackError::NoSuchFile`] |
    pub fn code(&self) -> &'static str {
        match self {
            PackError::Io(_) => "E_IO",
            PackError::BadMagic
            | PackError::UnsupportedVersion(_)
            | PackError::Truncated
            | PackError::InvalidManifest(_)
            | PackError::InvalidDescriptor(_)
            | PackError::InvalidName(_)
            | PackError::InvalidPath(_)
            | PackError::OverlappingFiles { .. }
            | PackError::FileOutOfRange(_)
            | PackError::InvalidTarget(_) => "E_PACK_FORMAT",
            PackError::ManifestTooLarge { .. }
            | PackError::IndexTooLarge { .. }
            | PackError::TooManyFiles { .. }
            | PackError::TooLarge { .. }
            | PackError::FileTooLarge { .. } => "E_PACK_LIMIT",
            PackError::BadSignature => "E_PACK_SIGNATURE",
            PackError::UnknownKey(_) => "E_PACK_UNKNOWN_KEY",
            PackError::RevokedKey(_) | PackError::RevokedPack(_) => "E_PACK_REVOKED",
            PackError::RollbackDetected { .. } => "E_PACK_ROLLBACK",
            PackError::InvalidIndex(_) => "E_PACK_INDEX",
            PackError::LicenceRefused { .. } | PackError::MissingNotice(_) => "E_PACK_LICENCE",
            PackError::FileHashMismatch(_)
            | PackError::PackHashMismatch { .. }
            | PackError::SizeMismatch { .. } => "E_PACK_HASH",
            PackError::UnknownPack(_) | PackError::NoSuchFile(_) => "E_PACK_NOT_FOUND",
        }
    }

    /// Returns the error diagnostic of `docs/adr/0011-errors.md`. It has no
    /// `loc`, because the problem is in a pack or an index and not in the
    /// input of a conversion.
    pub fn to_diagnostic_entry(&self) -> DiagnosticEntry {
        DiagnosticEntry::from(Diagnostic::error(self.code(), self.to_string()))
    }
}

impl fmt::Display for PackError {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::cold_text::Quoted;
        match self {
            PackError::Io(error) => {
                fmt_say!(f, "A pack read or write failed ({}).", display: error)
            }
            PackError::BadMagic => fmt_cold!(f, "The file is not a Weavon pack."),
            PackError::UnsupportedVersion(version) => fmt_say!(
                f,
                "The pack has the format version {}, and Weavon reads only version 1.",
                display: version
            ),
            PackError::Truncated => {
                fmt_cold!(
                    f,
                    "The pack ends before the end of its manifest or signature."
                )
            }
            PackError::ManifestTooLarge { len, limit } => fmt_say!(
                f,
                "The manifest has {} bytes, more than the limit of {} bytes.",
                display: len,
                limit
            ),
            PackError::IndexTooLarge { len, limit } => fmt_say!(
                f,
                "The index has {} bytes, more than the limit of {} bytes.",
                display: len,
                limit
            ),
            PackError::TooManyFiles { count, limit } => fmt_say!(
                f,
                "The pack has {} files, more than the limit of {} files.",
                display: count,
                limit
            ),
            PackError::TooLarge { total, limit } => fmt_say!(
                f,
                "The pack has {} bytes of files, more than the limit of {} bytes.",
                display: total,
                limit
            ),
            PackError::FileTooLarge { path, size, limit } => fmt_say!(
                f,
                "The file {} has {} bytes, more than the read limit of {} bytes.",
                display: path,
                size,
                limit
            ),
            PackError::BadSignature => fmt_cold!(f, "The signature is not valid."),
            PackError::UnknownKey(key_id) => {
                fmt_say!(f, "The index has no signing key {}.", key_id.as_str())
            }
            PackError::RevokedKey(key_id) => {
                fmt_say!(f, "The index revokes the signing key {}.", key_id.as_str())
            }
            PackError::RevokedPack(sha256) => fmt_say!(
                f,
                "The index revokes the pack with the SHA-256 {}.",
                display: sha256
            ),
            PackError::RollbackDetected { previous, received } => fmt_say!(
                f,
                "The index has the sequence {}, lower than the sequence {} of the last accepted index.",
                display: received,
                previous
            ),
            PackError::InvalidIndex(reason) => {
                fmt_say!(f, "The index is not valid. {}", reason.as_str())
            }
            PackError::InvalidManifest(reason) => {
                fmt_say!(f, "The manifest is not valid. {}", reason.as_str())
            }
            PackError::InvalidDescriptor(reason) => {
                fmt_say!(f, "The plugin descriptor is not valid. {}", reason.as_str())
            }
            PackError::InvalidName(name) => {
                fmt_say!(f, "The pack name {} is not valid.", display: Quoted(name))
            }
            PackError::InvalidPath(path) => fmt_say!(
                f,
                "The file path {} is not a safe relative path.",
                display: Quoted(path)
            ),
            PackError::OverlappingFiles { first, second } => fmt_say!(
                f,
                "The files {} and {} share bytes.",
                first.as_str(),
                second.as_str()
            ),
            PackError::FileOutOfRange(path) => fmt_say!(
                f,
                "The file {} is not between the signature and the end of the pack.",
                path.as_str()
            ),
            PackError::LicenceRefused { path, licence } => fmt_say!(
                f,
                "The file {} has the licence {}, which a pack of this kind cannot hold.",
                display: path,
                Quoted(licence)
            ),
            PackError::MissingNotice(path) => fmt_say!(
                f,
                "The file {} names the licence MPL-2.0 and needs its notice.",
                path.as_str()
            ),
            PackError::InvalidTarget(PackKind::Executable) => {
                fmt_cold!(f, "An executable pack needs a target.")
            }
            PackError::InvalidTarget(kind) => {
                fmt_say!(f, "A pack of kind {} cannot have a target.", kind.as_str())
            }
            PackError::FileHashMismatch(path) => fmt_say!(
                f,
                "The file {} has a different SHA-256 than the manifest.",
                path.as_str()
            ),
            PackError::PackHashMismatch { expected, actual } => fmt_say!(
                f,
                "The pack has the SHA-256 {}, and the index gives {}.",
                display: actual,
                expected
            ),
            PackError::SizeMismatch { expected, actual } => fmt_say!(
                f,
                "The pack has {} bytes, and the index gives {} bytes.",
                display: actual,
                expected
            ),
            PackError::UnknownPack(name) => {
                fmt_say!(f, "The index has no pack {}.", name.as_str())
            }
            PackError::NoSuchFile(path) => {
                fmt_say!(f, "The pack has no file {}.", path.as_str())
            }
        }
    }
}

impl std::error::Error for PackError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PackError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for PackError {
    fn from(error: io::Error) -> Self {
        PackError::Io(error)
    }
}
