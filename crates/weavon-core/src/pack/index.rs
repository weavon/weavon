use weavon_ast::json::JsonValue;

use super::ed25519::{PublicKey, Signature, SigningKey};
use super::fields::{self, Object, first_repeat};
use super::{INDEX_DOMAIN, PackError, PackKind, PackLimits, PackName};
use crate::revision::Sha256Digest;

/// The root public keys that the Weavon binary trusts, by rule 6. A root
/// key signs only the index. A change of the root keys needs a new
/// release, by rule 11.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootKeyRing {
    root_keys: Vec<PublicKey>,
}

impl RootKeyRing {
    /// Returns the ring of `root_keys`.
    pub fn new(root_keys: impl Into<Vec<PublicKey>>) -> RootKeyRing {
        RootKeyRing {
            root_keys: root_keys.into(),
        }
    }

    /// Returns the root keys.
    pub fn keys(&self) -> &[PublicKey] {
        &self.root_keys
    }
}

/// A signing key of the index. It signs packs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SigningKeyInfo {
    /// The identifier that the `key_id` of a manifest names.
    pub key_id: String,
    /// The public key. `index.json` gives it as 64 lowercase hexadecimal
    /// digits, the encoding of RFC 8032 in the order of its bytes. It is a
    /// point of the curve that is not of small order.
    pub public_key: PublicKey,
    /// The date from which the key is valid, as `YYYY-MM-DD`. It is a date
    /// of the Gregorian calendar.
    pub valid_from: String,
}

/// A pack that the index lists.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IndexPackEntry {
    /// The name of the pack.
    pub name: PackName,
    /// The version of the pack.
    pub version: String,
    /// The kind of the pack.
    pub kind: PackKind,
    /// The `https://` URL of the pack file, with no white space or control
    /// character.
    pub url: String,
    /// The size of the pack file, in bytes.
    pub size: u64,
    /// The SHA-256 of the pack file.
    pub sha256: Sha256Digest,
}

/// An `index.json` that a root key signed, by rules 7 and 8.
///
/// Each field is required. A key that the schema does not name is ignored,
/// and a key that occurs two times in one object is an error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackIndex {
    /// The number that each new index makes larger, by rule 9.
    pub sequence: u64,
    /// The signing keys. No two have the same `key_id`.
    pub keys: Vec<SigningKeyInfo>,
    /// The `key_id` of each revoked signing key.
    pub revoked_keys: Vec<String>,
    /// The SHA-256 of each revoked pack file.
    pub revoked_packs: Vec<Sha256Digest>,
    /// The packs. No two have the same name.
    pub packs: Vec<IndexPackEntry>,
}

impl PackIndex {
    /// Checks `index_bytes` and its signature `signature`, the bytes of
    /// `index.json` and `index.json.sig`, then parses the index.
    ///
    /// `previous_sequence` is the `sequence` of the last index that Weavon
    /// accepted, or `None` when it has none. An index with the same
    /// `sequence` passes, so a second run of an update gives the same result.
    ///
    /// # Errors
    ///
    /// In the order of the checks: [`PackError::IndexTooLarge`] above
    /// [`PackLimits::max_index_bytes`], [`PackError::BadSignature`] when no
    /// root key of `roots` signed the bytes, [`PackError::InvalidIndex`] for
    /// a schema error, and [`PackError::RollbackDetected`] for a lower
    /// `sequence` than `previous_sequence`.
    pub fn verify_update(
        roots: &RootKeyRing,
        previous_sequence: Option<u64>,
        index_bytes: &[u8],
        signature: &[u8],
        limits: &PackLimits,
    ) -> Result<PackIndex, PackError> {
        let len = index_bytes.len() as u64;
        if len > limits.max_index_bytes {
            return Err(PackError::IndexTooLarge {
                len,
                limit: limits.max_index_bytes,
            });
        }
        let signature = Signature::from_slice(signature).ok_or(PackError::BadSignature)?;
        let signed = roots.keys().iter().any(|key| {
            key.verify_with_domain(INDEX_DOMAIN, index_bytes, &signature)
                .is_ok()
        });
        if !signed {
            return Err(PackError::BadSignature);
        }
        let index = PackIndex::parse(index_bytes).map_err(PackError::InvalidIndex)?;
        match previous_sequence {
            Some(previous) if index.sequence < previous => Err(PackError::RollbackDetected {
                previous,
                received: index.sequence,
            }),
            _ => Ok(index),
        }
    }

    /// Returns the signature of `index_bytes` by the root key `root_key`,
    /// the bytes of `index.json.sig`. The signature is deterministic.
    pub fn sign(index_bytes: &[u8], root_key: &SigningKey) -> Signature {
        root_key.sign_with_domain(INDEX_DOMAIN, index_bytes)
    }

    /// Returns the public key of the signing key `key_id`, by rule 10.
    ///
    /// # Errors
    ///
    /// [`PackError::RevokedKey`] when `revoked_keys` holds `key_id`, and
    /// [`PackError::UnknownKey`] when `keys` has no such key.
    pub fn resolve_signing_key(&self, key_id: &str) -> Result<PublicKey, PackError> {
        if self.revoked_keys.iter().any(|revoked| revoked == key_id) {
            return Err(PackError::RevokedKey(key_id.to_owned()));
        }
        self.keys
            .iter()
            .find(|key| key.key_id == key_id)
            .map(|key| key.public_key)
            .ok_or_else(|| PackError::UnknownKey(key_id.to_owned()))
    }

    /// Checks that `revoked_packs` does not hold `pack_sha256`, by rule 10.
    ///
    /// # Errors
    ///
    /// [`PackError::RevokedPack`] when it holds it.
    pub fn check_pack_revocation(&self, pack_sha256: &Sha256Digest) -> Result<(), PackError> {
        if self.revoked_packs.contains(pack_sha256) {
            Err(PackError::RevokedPack(*pack_sha256))
        } else {
            Ok(())
        }
    }

    /// Returns the pack with the name `name`.
    pub fn pack(&self, name: &PackName) -> Option<&IndexPackEntry> {
        self.packs.iter().find(|pack| &pack.name == name)
    }

    fn parse(bytes: &[u8]) -> Result<PackIndex, String> {
        let tape = fields::parse(bytes, bytes.len().max(1))?;
        let object = Object::new(tape.root(), "The index")?;
        let mut keys = Vec::new();
        for item in object.array("keys")? {
            keys.push(parse_key(item)?);
        }
        if let Some(key_id) = first_repeat(keys.iter().map(|key| key.key_id.as_str()).collect()) {
            return Err(format!("The key_id {key_id:?} occurs two times."));
        }
        let mut packs = Vec::new();
        for item in object.array("packs")? {
            packs.push(parse_pack(item)?);
        }
        if let Some(name) = first_repeat(packs.iter().map(|pack| pack.name.as_str()).collect()) {
            return Err(format!("The pack name {name:?} occurs two times."));
        }
        let mut revoked_keys = Vec::new();
        for item in object.array("revoked_keys")? {
            let key_id = item
                .as_str()
                .ok_or("Each item of revoked_keys must be a string.")?;
            revoked_keys.push(key_id.to_owned());
        }
        let mut revoked_packs = Vec::new();
        for item in object.array("revoked_packs")? {
            let digest = item
                .as_str()
                .and_then(|text| text.parse().ok())
                .ok_or("Each item of revoked_packs must be 64 lowercase hexadecimal digits.")?;
            revoked_packs.push(digest);
        }
        Ok(PackIndex {
            sequence: object.u64("sequence")?,
            keys,
            revoked_keys,
            revoked_packs,
            packs,
        })
    }
}

fn parse_key(value: JsonValue<'_>) -> Result<SigningKeyInfo, String> {
    let object = Object::new(value, "A key of the index")?;
    let public_key = object.str("public_key")?;
    let valid_from = object.str("valid_from")?;
    if !is_date(valid_from) {
        return Err(format!(
            "The valid_from {valid_from:?} is not a date YYYY-MM-DD."
        ));
    }
    let key = PublicKey::from_hex(public_key).ok_or_else(|| {
        format!("The public_key {public_key:?} is not 64 lowercase hexadecimal digits.")
    })?;
    if !key.is_valid() {
        return Err(format!(
            "The public_key {public_key:?} is not a point of the curve, or is a point of small order."
        ));
    }
    Ok(SigningKeyInfo {
        key_id: object.non_empty_str("key_id")?.to_owned(),
        public_key: key,
        valid_from: valid_from.to_owned(),
    })
}

fn parse_pack(value: JsonValue<'_>) -> Result<IndexPackEntry, String> {
    let object = Object::new(value, "A pack of the index")?;
    let kind = object.str("kind")?;
    let url = object.str("url")?;
    if !is_https_url(url) {
        return Err(format!(
            "The url {url:?} is not an https:// URL with no white space or control character."
        ));
    }
    Ok(IndexPackEntry {
        name: PackName::new(object.str("name")?).map_err(|error| error.to_string())?,
        version: object.non_empty_str("version")?.to_owned(),
        kind: PackKind::parse(kind)
            .ok_or_else(|| format!("The kind {kind:?} is not data, wasm or executable."))?,
        url: url.to_owned(),
        size: object.u64("size")?,
        sha256: object.sha256("sha256")?,
    })
}

fn is_https_url(url: &str) -> bool {
    url.strip_prefix("https://")
        .is_some_and(|rest| !rest.is_empty())
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn is_date(text: &str) -> bool {
    let shape = text.len() == 10
        && text.bytes().enumerate().all(|(at, byte)| match at {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shape {
        return false;
    }
    let number = |range: std::ops::Range<usize>| {
        text.get(range)
            .and_then(|part| part.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last_day = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    (1..=last_day).contains(&day)
}
