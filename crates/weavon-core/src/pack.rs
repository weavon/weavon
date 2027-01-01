//! Signed packs, the signed pack index and the install of a pack, by
//! `docs/adr/0013-pack-signatures.md`.
//!
//! A pack is one `.wvpk` file: a header, a JSON manifest, the Ed25519
//! signature of the manifest, and the bytes of the files. The manifest
//! gives the offset, the size, the SHA-256 and the licence of each file.
//!
//! [`PackIndex::verify_update`] accepts an `index.json` that a root key of a
//! [`RootKeyRing`] signed. [`verify_pack`] checks a pack against the index
//! in the order of rule 5, and reads the pack through a [`ByteSource`]
//! in bounded pieces. [`install_pack`] writes a download through a
//! [`PackStore`] and gives the same result when it runs again after a stop.
//! [`PluginDescriptor`] reads `plugin.json`, the file that names the
//! formats and the modules of a pack of kind `wasm`.
//!
//! This module calls no file system. `FsPackStore` is the [`PackStore`] of a
//! folder on Unix and Windows.
//!
//! [`ByteSource`]: crate::byte_source::ByteSource

use std::fmt;

use crate::context::{Limits, is_safe_media_segment};

mod ed25519;
mod error;
mod field;
mod fields;
mod index;
mod install;
mod manifest;
mod plugin_descriptor;
mod product;
mod scan;
mod wvpk;

#[cfg(test)]
mod ed25519_tests;
#[cfg(test)]
mod index_tests;
#[cfg(test)]
mod install_tests;
#[cfg(test)]
mod plugin_descriptor_tests;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod wvpk_tests;

#[cfg(any(unix, windows))]
pub use crate::context::FsPackStore;
pub use ed25519::{PublicKey, SEED_LEN, SIGNATURE_LEN, Signature, SigningKey};
pub use error::PackError;
pub use index::{IndexPackEntry, PackIndex, RootKeyRing, SigningKeyInfo};
pub use install::{InstallOutcome, PackStore, StageOutcome, StagedPack, install_pack, stage_pack};
pub use manifest::{PERMITTED_LICENCES, PackFileEntry, PackManifest};
pub use plugin_descriptor::{PluginDescriptor, PluginFormat};
pub use product::{PackProduct, PackRuntime, ProductPolicy};
pub use wvpk::{
    PackBuilder, UnverifiedPack, VerifiedPack, unverified_plugin_descriptor, verify_pack,
};

/// Returns the SHA-384 digest of `data`.
///
/// ```
/// let digest = weavon_core::pack::sha384(b"abc");
/// assert_eq!(digest[..4], [0xcb, 0x00, 0x75, 0x3f]);
/// ```
pub fn sha384(data: &[u8]) -> [u8; 48] {
    weavon_base::hash::Sha384::digest(data).into_bytes()
}

/// Returns the SHA-512 digest of `data`.
///
/// ```
/// let digest = weavon_core::pack::sha512(b"abc");
/// assert_eq!(digest[..4], [0xdd, 0xaf, 0x35, 0xa1]);
/// ```
pub fn sha512(data: &[u8]) -> [u8; 64] {
    weavon_base::hash::Sha512::digest(data).into_bytes()
}

/// A SHA-512 digest that takes its input in pieces. A domain tag and a
/// message go in as two pieces, with no copy into one buffer.
#[derive(Clone, Default)]
pub struct Sha512Hasher {
    engine: weavon_base::hash::Sha512,
}

impl fmt::Debug for Sha512Hasher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sha512Hasher").finish_non_exhaustive()
    }
}

impl Sha512Hasher {
    /// Returns the hasher of the empty input.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `data` to the end of the input.
    pub fn update(&mut self, data: &[u8]) {
        self.engine.update(data);
    }

    /// Returns the digest of the input.
    pub fn finish(self) -> [u8; 64] {
        self.engine.finalize().into_bytes()
    }
}

/// The domain tag of a pack signature, by rule 4. The signed message is
/// the tag followed by the manifest.
pub const PACK_DOMAIN: &[u8] = b"weavon-pack-v1\0";

/// The domain tag of an index signature, by rule 7. The signed message is
/// the tag followed by `index.json`.
pub const INDEX_DOMAIN: &[u8] = b"weavon-index-v1\0";

const READ_CHUNK: usize = 1 << 16;

/// The kind of a pack, by rule 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PackKind {
    /// Data files, for example fonts or templates.
    Data,
    /// One WebAssembly module of the plugin interface `weavon-plugin-1`.
    Wasm,
    /// A program for one target, for example an OCR engine and its model.
    Executable,
}

impl PackKind {
    /// Returns the text of the kind in a manifest and in the index.
    pub fn as_str(self) -> &'static str {
        match self {
            PackKind::Data => "data",
            PackKind::Wasm => "wasm",
            PackKind::Executable => "executable",
        }
    }

    fn parse(text: &str) -> Option<PackKind> {
        [PackKind::Data, PackKind::Wasm, PackKind::Executable]
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }
}

/// The name of a pack. A pack store keeps the pack in the file `NAME.wvpk`.
///
/// A name starts with a lowercase ASCII letter or digit, and has only
/// lowercase ASCII letters, digits, `_` and `-`. It is not a Windows device
/// name, for example `con` or `lpt1`. So a name can never name a different
/// folder or a device.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackName(String);

impl PackName {
    /// The largest length of a name, in bytes.
    pub const MAX_LEN: usize = 64;

    /// Returns the name `name`.
    ///
    /// # Errors
    ///
    /// [`PackError::InvalidName`] when `name` breaks a rule of [`PackName`].
    pub fn new(name: &str) -> Result<PackName, PackError> {
        let mut bytes = name.bytes();
        let valid = name.len() <= Self::MAX_LEN
            && bytes
                .next()
                .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
            && bytes.all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
            })
            && is_safe_media_segment(name);
        if valid {
            Ok(PackName(name.to_owned()))
        } else {
            Err(PackError::InvalidName(name.to_owned()))
        }
    }

    /// Returns the text of the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PackName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The limits of a pack check, by rule 5.
///
/// [`PackLimits::new`] takes the archive limits of [`Limits`], so
/// `--sandbox` lowers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackLimits {
    /// The largest manifest, in bytes. Weavon checks it before it
    /// allocates memory for the manifest.
    pub max_manifest_bytes: u64,
    /// The largest `index.json`, in bytes.
    pub max_index_bytes: u64,
    /// The largest number of files in one pack.
    pub max_files: usize,
    /// The largest total size of the files of one pack, in bytes.
    pub max_total_bytes: u64,
}

impl PackLimits {
    /// The largest manifest and the largest index, in bytes, when the
    /// input limit is higher.
    pub const MAX_JSON_BYTES: u64 = 16 << 20;

    /// Returns the limits that follow `limits`. The JSON limits are the
    /// smaller of [`PackLimits::MAX_JSON_BYTES`] and
    /// [`Limits::max_input_size`]. The file limits are
    /// [`Limits::max_archive_entries`] and [`Limits::max_archive_size`].
    pub fn new(limits: &Limits) -> PackLimits {
        let max_json = Self::MAX_JSON_BYTES.min(limits.max_input_size);
        PackLimits {
            max_manifest_bytes: max_json,
            max_index_bytes: max_json,
            max_files: limits.max_archive_entries,
            max_total_bytes: limits.max_archive_size,
        }
    }
}

impl Default for PackLimits {
    fn default() -> Self {
        PackLimits::new(&Limits::default())
    }
}

#[cfg(test)]
mod tests {
    use super::{Sha512Hasher, sha384, sha512};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn sha512_gives_the_fips_180_4_example_digests() {
        assert_eq!(
            hex(&sha512(b"")),
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
             47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );
        assert_eq!(
            hex(&sha512(b"abc")),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(
            hex(&sha512(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
                  hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            )),
            "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018\
             501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909"
        );
        assert_eq!(
            hex(&sha512(&vec![b'a'; 1_000_000])),
            "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973eb\
             de0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b"
        );
    }

    #[test]
    fn sha384_gives_the_fips_180_4_example_digests() {
        assert_eq!(
            hex(&sha384(b"")),
            "38b060a751ac96384cd9327eb1b1e36a21fdb71114be0743\
             4c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b"
        );
        assert_eq!(
            hex(&sha384(b"abc")),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded163\
             1a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(
            hex(&sha384(
                b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
                  hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"
            )),
            "09330c33f71147e83d192fc782cd1b4753111b173b3b05d2\
             2fa08086e3b0f712fcc7c71a557e2db966c3e9fa91746039"
        );
    }

    #[test]
    fn sha512_hasher_gives_the_same_digest_at_each_split() {
        let data: Vec<u8> = (0..400u32).map(|n| (n * 13 % 251) as u8).collect();
        for len in [0, 1, 111, 112, 113, 127, 128, 129, 239, 256, 400] {
            let whole = sha512(&data[..len]);
            for split in 0..=len {
                let mut hasher = Sha512Hasher::new();
                let (left, right) = data[..len].split_at(split);
                hasher.update(left);
                hasher.update(b"");
                hasher.update(right);
                assert_eq!(hasher.finish(), whole, "len {len} split {split}");
            }
        }
    }
}
