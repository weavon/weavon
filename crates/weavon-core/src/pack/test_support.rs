use std::io;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::{PackBuilder, PackIndex, PackKind, PackLimits, PackName, RootKeyRing, SigningKey};
use crate::byte_source::{ByteSource, SliceSource};
use crate::revision::Sha256Digest;

pub(crate) const KEY_ID: &str = "signer-a";

pub(crate) fn root_key() -> SigningKey {
    SigningKey::from_seed([1; 32])
}

pub(crate) fn signer() -> SigningKey {
    SigningKey::from_seed([7; 32])
}

pub(crate) fn roots() -> RootKeyRing {
    RootKeyRing::new(vec![root_key().public_key()])
}

pub(crate) fn name(text: &str) -> PackName {
    PackName::new(text).unwrap()
}

pub(crate) fn data_pack(pack: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    let sources: Vec<SliceSource<&[u8]>> =
        files.iter().map(|(_, bytes)| SliceSource(*bytes)).collect();
    let mut builder = PackBuilder::new(name(pack), "1.0.0", PackKind::Data, KEY_ID);
    for ((path, _), source) in files.iter().zip(&sources) {
        builder = builder.file(*path, "MIT", "Copyright the authors", source);
    }
    let mut out = Vec::new();
    builder.write_to(&signer(), &mut out).unwrap();
    out
}

pub(crate) fn index_json(sequence: u64, packs: &[(&str, &[u8])]) -> Value {
    let packs: Vec<Value> = packs
        .iter()
        .map(|(pack, bytes)| {
            json!({
                "name": pack,
                "version": "1.0.0",
                "kind": "data",
                "url": format!("https://example.org/packs/{pack}.wvpk"),
                "size": bytes.len(),
                "sha256": Sha256Digest::of(bytes).to_string(),
            })
        })
        .collect();
    json!({
        "sequence": sequence,
        "keys": [{
            "key_id": KEY_ID,
            "public_key": signer().public_key().to_string(),
            "valid_from": "2026-12-01",
        }],
        "revoked_keys": [],
        "revoked_packs": [],
        "packs": packs,
    })
}

pub(crate) fn verified_index(index: &Value) -> PackIndex {
    let bytes = index.to_string().into_bytes();
    let signature = PackIndex::sign(&bytes, &root_key());
    PackIndex::verify_update(
        &roots(),
        None,
        &bytes,
        &signature.to_bytes(),
        &PackLimits::default(),
    )
    .unwrap()
}

pub(crate) struct CountingByteSource<S> {
    inner: S,
    bytes: AtomicU64,
    largest: AtomicUsize,
}

impl<S> CountingByteSource<S> {
    pub(crate) fn new(inner: S) -> Self {
        CountingByteSource {
            inner,
            bytes: AtomicU64::new(0),
            largest: AtomicUsize::new(0),
        }
    }

    pub(crate) fn bytes_read(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    pub(crate) fn largest_read(&self) -> usize {
        self.largest.load(Ordering::Relaxed)
    }
}

impl<S: ByteSource> ByteSource for CountingByteSource<S> {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read_at(offset, buf)?;
        self.bytes.fetch_add(count as u64, Ordering::Relaxed);
        self.largest.fetch_max(buf.len(), Ordering::Relaxed);
        Ok(count)
    }
}
