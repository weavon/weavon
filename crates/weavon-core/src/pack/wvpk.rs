use std::io::{self, Write};

use super::ed25519::{SIGNATURE_LEN, Signature, SigningKey};
use super::fields;
use super::index::{IndexPackEntry, PackIndex};
use super::manifest::{PackFileEntry, PackManifest};
use super::scan::top_level_str;
use super::{PACK_DOMAIN, PackError, PackKind, PackLimits, PackName, PluginDescriptor, READ_CHUNK};
use crate::byte_source::ByteSource;
use crate::revision::Sha256Digest;
use crate::shared::Sha256Hasher;

const MANIFEST_VALUES_PER_FILE: usize = 12;
const MANIFEST_VALUES_OUTSIDE_FILES: usize = 64;

const MAGIC: &[u8; 4] = b"WVPK";
const VERSION: u16 = 1;
const HEADER_LEN: u64 = (MAGIC.len() + size_of::<u16>() + size_of::<u32>()) as u64;
pub(super) const FRAME_LEN: u64 = HEADER_LEN + SIGNATURE_LEN as u64;

/// The bytes of a pack file that no check accepted yet.
///
/// It has no method that reads a file of the pack. Only
/// [`UnverifiedPack::verify`] and [`verify_pack`] make a [`VerifiedPack`],
/// which has these methods.
///
/// ```
/// use weavon_core::byte_source::SliceSource;
/// use weavon_core::pack::{
///     PackBuilder, PackIndex, PackKind, PackLimits, PackName, RootKeyRing, SigningKey,
///     UnverifiedPack,
/// };
///
/// let (root, signer) = (SigningKey::from_seed([1; 32]), SigningKey::from_seed([2; 32]));
/// let index = format!(
///     r#"{{"sequence": 1, "revoked_keys": [], "revoked_packs": [], "packs": [], "keys": [
///         {{"key_id": "k", "public_key": "{}", "valid_from": "2026-12-01"}}]}}"#,
///     signer.public_key()
/// );
/// let limits = PackLimits::default();
/// let index = PackIndex::verify_update(
///     &RootKeyRing::new([root.public_key()]),
///     None,
///     index.as_bytes(),
///     &PackIndex::sign(index.as_bytes(), &root).to_bytes(),
///     &limits,
/// )?;
/// let mut bytes = Vec::new();
/// PackBuilder::new(PackName::new("fonts")?, "1.0.0", PackKind::Data, "k")
///     .file("a.txt", "MIT", "", &SliceSource(b"alpha"))
///     .write_to(&signer, &mut bytes)?;
///
/// let source = SliceSource(bytes);
/// let pack = UnverifiedPack::new(&source).verify(&index, None, &limits)?;
/// assert_eq!(pack.read_file(&source, "a.txt", 5)?, b"alpha");
/// # Ok::<(), weavon_core::pack::PackError>(())
/// ```
///
/// An unverified pack gives no file:
///
/// ```compile_fail,E0599
/// use weavon_core::{byte_source::ByteSource, pack::UnverifiedPack};
///
/// fn load(pack: UnverifiedPack<'_>, source: &dyn ByteSource) {
///     let _ = pack.read_file(source, "plugin.wasm", 1 << 20);
/// }
/// ```
///
/// It does not go where a verified pack is necessary:
///
/// ```compile_fail,E0308
/// use weavon_core::pack::{UnverifiedPack, VerifiedPack};
///
/// fn run(_: &VerifiedPack) {}
///
/// fn load(pack: UnverifiedPack<'_>) {
///     run(&pack);
/// }
/// ```
///
/// No other module can make a [`VerifiedPack`] from its parts:
///
/// ```compile_fail,E0451
/// use weavon_core::pack::{PackManifest, VerifiedPack};
/// use weavon_core::revision::Sha256Digest;
///
/// fn forge(manifest: PackManifest, pack_sha256: Sha256Digest) -> VerifiedPack {
///     VerifiedPack { manifest, pack_sha256, pack_size: 0 }
/// }
/// ```
#[derive(Clone, Copy)]
pub struct UnverifiedPack<'a> {
    source: &'a dyn ByteSource,
}

impl<'a> UnverifiedPack<'a> {
    /// Returns the pack file of `source`, and reads no byte.
    pub fn new(source: &'a dyn ByteSource) -> UnverifiedPack<'a> {
        UnverifiedPack { source }
    }

    /// Checks the pack as [`verify_pack`] does.
    ///
    /// # Errors
    ///
    /// The errors of [`verify_pack`].
    pub fn verify(
        self,
        index: &PackIndex,
        expected: Option<&IndexPackEntry>,
        limits: &PackLimits,
    ) -> Result<VerifiedPack, PackError> {
        verify_pack(self.source, index, expected, limits)
    }
}

/// A pack that passed each check of rule 5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPack {
    manifest: PackManifest,
    pack_sha256: Sha256Digest,
    pack_size: u64,
}

impl VerifiedPack {
    /// Returns the manifest.
    pub fn manifest(&self) -> &PackManifest {
        &self.manifest
    }

    /// Returns the SHA-256 of the pack file.
    pub fn pack_sha256(&self) -> Sha256Digest {
        self.pack_sha256
    }

    /// Returns the size of the pack file, in bytes.
    pub fn pack_size(&self) -> u64 {
        self.pack_size
    }

    /// Returns the file with the path `path`.
    pub fn file_entry(&self, path: &str) -> Option<&PackFileEntry> {
        self.manifest.file(path)
    }

    /// Reads the file `path` from `source`, the pack file that this pack
    /// came from, and checks its SHA-256 again. So a change of the file
    /// after the check is an error and not wrong data.
    ///
    /// # Errors
    ///
    /// [`PackError::NoSuchFile`], [`PackError::FileTooLarge`] above
    /// `max_bytes`, [`PackError::SizeMismatch`] when `source` has a
    /// different size than the pack, [`PackError::FileHashMismatch`], or a
    /// read error.
    pub fn read_file(
        &self,
        source: &dyn ByteSource,
        path: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, PackError> {
        let entry = self
            .file_entry(path)
            .ok_or_else(|| PackError::NoSuchFile(path.to_owned()))?;
        let size = usize::try_from(entry.size)
            .ok()
            .filter(|&size| size <= max_bytes)
            .ok_or_else(|| PackError::FileTooLarge {
                path: path.to_owned(),
                size: entry.size,
                limit: max_bytes as u64,
            })?;
        self.check_size(source)?;
        let mut bytes = vec![0u8; size];
        source.read_exact_at(entry.offset, &mut bytes)?;
        if Sha256Digest::of(&bytes) == entry.sha256 {
            Ok(bytes)
        } else {
            Err(PackError::FileHashMismatch(path.to_owned()))
        }
    }

    /// Copies the file `path` from `source` to `out` in pieces of a fixed
    /// size, with the checks of [`VerifiedPack::read_file`]. The SHA-256
    /// check comes after the last write, so a caller must discard `out`
    /// after an error.
    ///
    /// # Errors
    ///
    /// The errors of [`VerifiedPack::read_file`] except
    /// [`PackError::FileTooLarge`], or a write error.
    pub fn copy_file(
        &self,
        source: &dyn ByteSource,
        path: &str,
        out: &mut dyn Write,
    ) -> Result<(), PackError> {
        let entry = self
            .file_entry(path)
            .ok_or_else(|| PackError::NoSuchFile(path.to_owned()))?;
        self.check_size(source)?;
        let mut buffer = vec![0u8; READ_CHUNK];
        if hash_range(source, entry.offset, entry.size, &mut buffer, Some(out))? == entry.sha256 {
            Ok(())
        } else {
            Err(PackError::FileHashMismatch(path.to_owned()))
        }
    }

    fn check_size(&self, source: &dyn ByteSource) -> Result<(), PackError> {
        if source.len() == self.pack_size {
            Ok(())
        } else {
            Err(PackError::SizeMismatch {
                expected: self.pack_size,
                actual: source.len(),
            })
        }
    }
}

/// Checks the pack of `source` by rule 5, and refuses it at the first
/// failure. `expected` is the entry of the pack in `index`, when the
/// caller knows it.
///
/// 1. The magic bytes, the version, and the manifest length against
///    [`PackLimits::max_manifest_bytes`], before any allocation for the
///    manifest.
/// 2. The signature of the manifest by the signing key of its `key_id`,
///    after the check of `revoked_keys`. Before this check, a scan reads the
///    `key_id` and keeps no other JSON value in memory.
/// 3. The SHA-256 of the pack file against `revoked_packs`, and the size
///    and the SHA-256 of `expected`.
/// 4. The schema of the manifest, with at most 12 JSON values for each
///    file that [`PackLimits::max_files`] permits and 64 more. The name,
///    the version and the kind of `expected`. The count and the total size
///    of the files, and their paths, licences and target. Each byte after
///    the signature belongs to exactly one file.
/// 5. The SHA-256 of each file.
///
/// The check reads `source` in pieces of a fixed size and never holds the
/// whole pack in memory.
///
/// # Errors
///
/// The [`PackError`] of the first failed check.
pub fn verify_pack(
    source: &dyn ByteSource,
    index: &PackIndex,
    expected: Option<&IndexPackEntry>,
    limits: &PackLimits,
) -> Result<VerifiedPack, PackError> {
    let pack_size = source.len();
    let manifest_len = read_manifest_len(source, limits)?;
    let payload_start = FRAME_LEN + manifest_len;
    let payload_len = pack_size
        .checked_sub(payload_start)
        .ok_or(PackError::Truncated)?;
    if payload_len > limits.max_total_bytes {
        return Err(PackError::TooLarge {
            total: payload_len,
            limit: limits.max_total_bytes,
        });
    }

    let too_large = || PackError::ManifestTooLarge {
        len: manifest_len,
        limit: limits.max_manifest_bytes,
    };
    let manifest_end = usize::try_from(manifest_len).map_err(|_| too_large())?;
    let signed_len = manifest_end
        .checked_add(SIGNATURE_LEN)
        .ok_or_else(too_large)?;
    let mut signed = vec![0u8; signed_len];
    source.read_exact_at(HEADER_LEN, &mut signed)?;
    let (manifest_bytes, signature) = signed.split_at(manifest_end);
    let key_id = top_level_str(manifest_bytes, "key_id").map_err(PackError::InvalidManifest)?;
    let signature = Signature::from_slice(signature).ok_or(PackError::Truncated)?;
    index.resolve_signing_key(&key_id)?.verify_with_domain(
        PACK_DOMAIN,
        manifest_bytes,
        &signature,
    )?;

    let mut buffer = vec![0u8; READ_CHUNK];
    let pack_sha256 = hash_range(source, 0, pack_size, &mut buffer, None)?;
    index.check_pack_revocation(&pack_sha256)?;
    if let Some(entry) = expected {
        if entry.size != pack_size {
            return Err(PackError::SizeMismatch {
                expected: entry.size,
                actual: pack_size,
            });
        }
        if entry.sha256 != pack_sha256 {
            return Err(PackError::PackHashMismatch {
                expected: entry.sha256,
                actual: pack_sha256,
            });
        }
    }

    let manifest = parse_manifest(manifest_bytes, limits)?;
    if manifest.key_id != key_id {
        return Err(PackError::InvalidManifest(
            cold!("The parse of the manifest gives a different key_id than its scan.").to_owned(),
        ));
    }
    if let Some(entry) = expected
        && (manifest.name != entry.name
            || manifest.version != entry.version
            || manifest.kind != entry.kind)
    {
        return Err(PackError::InvalidManifest(say!(
            "The manifest is the {} pack {} {}, and the index gives the {} pack {} {}.",
            display: manifest.kind.as_str(),
            manifest.name,
            manifest.version,
            entry.kind.as_str(),
            entry.name,
            entry.version
        )));
    }
    check_totals(&manifest, limits)?;
    manifest.check_metadata()?;
    manifest.check_files_cover_payload_once(payload_start, pack_size)?;

    for file in &manifest.files {
        if hash_range(source, file.offset, file.size, &mut buffer, None)? != file.sha256 {
            return Err(PackError::FileHashMismatch(file.path.clone()));
        }
        if let Some(policy) = &manifest.policy {
            policy.product.check_bytes(source, file, &mut buffer)?;
        }
    }
    Ok(VerifiedPack {
        manifest,
        pack_sha256,
        pack_size,
    })
}

/// Reads the `plugin.json` of a pack that [`verify_pack`] refused, with no
/// check of a signature or a SHA-256.
///
/// The author of the file can be an attacker. Use the result only to tell
/// which formats the pack claims to read, and never to run a module.
///
/// # Errors
///
/// The pack has no manifest or no `plugin.json` that Weavon can read in
/// `limits`.
pub fn unverified_plugin_descriptor(
    source: &dyn ByteSource,
    limits: &PackLimits,
) -> Result<PluginDescriptor, PackError> {
    let manifest_len = read_manifest_len(source, limits)?;
    if source.len() < FRAME_LEN + manifest_len {
        return Err(PackError::Truncated);
    }
    let mut manifest = vec![0u8; usize::try_from(manifest_len).map_err(io::Error::other)?];
    source.read_exact_at(HEADER_LEN, &mut manifest)?;
    let manifest = parse_manifest(&manifest, limits)?;
    let entry = manifest
        .file(PluginDescriptor::PATH)
        .ok_or_else(|| PackError::NoSuchFile(PluginDescriptor::PATH.to_owned()))?;
    let limit = PluginDescriptor::MAX_BYTES as u64;
    let mut bytes = vec![0u8; entry.size.min(limit + 1) as usize];
    source.read_exact_at(entry.offset, &mut bytes)?;
    PluginDescriptor::parse(&bytes)
}

#[inline(never)]
fn parse_manifest(bytes: &[u8], limits: &PackLimits) -> Result<PackManifest, PackError> {
    let max_values = limits
        .max_files
        .saturating_mul(MANIFEST_VALUES_PER_FILE)
        .saturating_add(MANIFEST_VALUES_OUTSIDE_FILES);
    let tape = fields::parse(bytes, max_values).map_err(PackError::InvalidManifest)?;
    PackManifest::parse(tape.root())
}

#[inline(never)]
fn read_manifest_len(source: &dyn ByteSource, limits: &PackLimits) -> Result<u64, PackError> {
    if source.len() < HEADER_LEN {
        return Err(PackError::Truncated);
    }
    let mut header = [0u8; HEADER_LEN as usize];
    source.read_exact_at(0, &mut header)?;
    let (magic, rest) = header.split_at(MAGIC.len());
    if magic != MAGIC {
        return Err(PackError::BadMagic);
    }
    let (version, length) = rest.split_at(2);
    let version = u16::from_le_bytes([version[0], version[1]]);
    if version != VERSION {
        return Err(PackError::UnsupportedVersion(version));
    }
    let manifest_len = u64::from(u32::from_le_bytes([
        length[0], length[1], length[2], length[3],
    ]));
    if manifest_len > limits.max_manifest_bytes {
        return Err(PackError::ManifestTooLarge {
            len: manifest_len,
            limit: limits.max_manifest_bytes,
        });
    }
    Ok(manifest_len)
}

fn check_totals(manifest: &PackManifest, limits: &PackLimits) -> Result<(), PackError> {
    let count = manifest.files.len();
    if count > limits.max_files {
        return Err(PackError::TooManyFiles {
            count,
            limit: limits.max_files,
        });
    }
    let total = manifest
        .files
        .iter()
        .try_fold(0u64, |total, file| total.checked_add(file.size))
        .unwrap_or(u64::MAX);
    if total > limits.max_total_bytes {
        return Err(PackError::TooLarge {
            total,
            limit: limits.max_total_bytes,
        });
    }
    Ok(())
}

#[inline(never)]
fn hash_range(
    source: &dyn ByteSource,
    start: u64,
    len: u64,
    buffer: &mut [u8],
    mut copy_to: Option<&mut dyn Write>,
) -> Result<Sha256Digest, PackError> {
    let mut hasher = Sha256Hasher::new();
    let mut offset = start;
    let mut left = len;
    while left > 0 {
        let take = usize::try_from(left).map_or(buffer.len(), |left| left.min(buffer.len()));
        let piece = &mut buffer[..take];
        source.read_exact_at(offset, piece)?;
        hasher.update(piece);
        if let Some(out) = copy_to.as_deref_mut() {
            out.write_all(piece)?;
        }
        offset += take as u64;
        left -= take as u64;
    }
    Ok(Sha256Digest::from_bytes(hasher.finish()))
}

/// Writes a pack file of rule 1.
///
/// The builder checks the manifest, computes the offset and the SHA-256 of
/// each file, writes the manifest as canonical JSON, and signs it. The same
/// input gives the same bytes. The builder reads each file two times, once
/// for the SHA-256 and once for the copy, and holds no whole file in memory.
/// The copy computes the SHA-256 again, so a file that changes between the
/// two reads fails the build.
pub struct PackBuilder<'a> {
    name: PackName,
    version: String,
    kind: PackKind,
    key_id: String,
    target: Option<String>,
    policy: Option<super::ProductPolicy>,
    files: Vec<BuilderFile<'a>>,
}

struct BuilderFile<'a> {
    path: String,
    licence: String,
    notice: String,
    source: &'a dyn ByteSource,
}

impl<'a> PackBuilder<'a> {
    /// Returns a builder of a pack with no file. `key_id` names the
    /// signing key in the index.
    pub fn new(
        name: PackName,
        version: impl Into<String>,
        kind: PackKind,
        key_id: impl Into<String>,
    ) -> PackBuilder<'a> {
        PackBuilder {
            name,
            version: version.into(),
            kind,
            key_id: key_id.into(),
            target: None,
            policy: None,
            files: Vec::new(),
        }
    }

    /// Sets the Rust target triple of an executable pack.
    #[must_use]
    pub fn target(mut self, target: impl Into<String>) -> PackBuilder<'a> {
        self.target = Some(target.into());
        self
    }

    /// Sign the product and host release range with the manifest.
    #[must_use]
    pub fn product(mut self, policy: super::ProductPolicy) -> Self {
        self.policy = Some(policy);
        self
    }

    /// Adds the file `path` with the bytes of `source`. The files go into
    /// the pack in the order of the calls.
    #[must_use]
    pub fn file(
        mut self,
        path: impl Into<String>,
        licence: impl Into<String>,
        notice: impl Into<String>,
        source: &'a dyn ByteSource,
    ) -> PackBuilder<'a> {
        self.files.push(BuilderFile {
            path: path.into(),
            licence: licence.into(),
            notice: notice.into(),
            source,
        });
        self
    }

    /// Signs the manifest with `key` and writes the pack to `out`. Returns
    /// the size of the pack.
    ///
    /// # Errors
    ///
    /// [`PackError::ManifestTooLarge`] for a manifest that the header cannot
    /// give, [`PackError::FileHashMismatch`] for a file that changes during
    /// the build, a read or write error, or the error of [`verify_pack`] for
    /// a rule of the manifest that the input breaks. The builder checks the
    /// version, the `key_id`, the target, the paths and the licences before
    /// it reads a file.
    pub fn write_to(&self, key: &SigningKey, out: &mut dyn Write) -> Result<u64, PackError> {
        let mut manifest = PackManifest {
            name: self.name.clone(),
            version: self.version.clone(),
            kind: self.kind,
            key_id: self.key_id.clone(),
            target: self.target.clone(),
            policy: self.policy.clone(),
            files: self
                .files
                .iter()
                .map(|file| {
                    PackFileEntry::unplaced(
                        file.path.clone(),
                        file.licence.clone(),
                        file.notice.clone(),
                    )
                })
                .collect(),
        };
        manifest.check_metadata()?;
        let mut buffer = vec![0u8; READ_CHUNK];
        for (entry, file) in manifest.files.iter_mut().zip(&self.files) {
            entry.size = file.source.len();
            entry.sha256 = hash_range(file.source, 0, entry.size, &mut buffer, None)?;
        }
        let (json, payload_start) = place_files(&mut manifest)?;
        let pack_size = manifest
            .files
            .last()
            .map_or(payload_start, |file| file.offset.saturating_add(file.size));
        manifest.check_files_cover_payload_once(payload_start, pack_size)?;

        let signature = key.sign_with_domain(PACK_DOMAIN, json.as_bytes());
        let manifest_len = json.len() as u32;
        out.write_all(MAGIC)?;
        out.write_all(&VERSION.to_le_bytes())?;
        out.write_all(&manifest_len.to_le_bytes())?;
        out.write_all(json.as_bytes())?;
        out.write_all(&signature.to_bytes())?;
        for (entry, file) in manifest.files.iter().zip(&self.files) {
            if hash_range(file.source, 0, entry.size, &mut buffer, Some(&mut *out))? != entry.sha256
            {
                return Err(PackError::FileHashMismatch(entry.path.clone()));
            }
        }
        Ok(pack_size)
    }
}

fn place_files(manifest: &mut PackManifest) -> Result<(String, u64), PackError> {
    let mut assumed_len = 0u64;
    loop {
        let payload_start = FRAME_LEN + assumed_len;
        let mut offset = payload_start;
        for file in &mut manifest.files {
            file.offset = offset;
            offset = offset.saturating_add(file.size);
        }
        let json = manifest.to_json();
        let actual_len = json.len() as u64;
        if actual_len > u64::from(u32::MAX) {
            return Err(PackError::ManifestTooLarge {
                len: actual_len,
                limit: u64::from(u32::MAX),
            });
        }
        if actual_len == assumed_len {
            return Ok((json, payload_start));
        }
        assumed_len = actual_len;
    }
}
