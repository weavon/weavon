//! A builder of a manifest store with one manifest (C2PA 2.x).

use weavon_plugin_sdk::Failure;

use super::cbor::Value;
use super::cose;
use super::jumbf::{encode, encode_content, kind};
use super::store::{ASSERTIONS, CLAIM, Exclusion, MANIFEST, SIGNATURE, STORE};
use crate::digest::{Algorithm, Digest};

/// The algorithm of a signature. ECDSA signatures have the format of RFC 9053,
/// which is the number `r` and then the number `s`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SigningAlgorithm {
    /// ECDSA with SHA-256.
    Es256,
    /// ECDSA with SHA-384.
    Es384,
    /// ECDSA with SHA-512.
    Es512,
    /// RSASSA-PSS with SHA-256.
    Ps256,
    /// RSASSA-PSS with SHA-384.
    Ps384,
    /// RSASSA-PSS with SHA-512.
    Ps512,
    /// Ed25519.
    EdDsa,
}

impl SigningAlgorithm {
    const fn code(self) -> i128 {
        match self {
            SigningAlgorithm::Es256 => -7,
            SigningAlgorithm::Es384 => -35,
            SigningAlgorithm::Es512 => -36,
            SigningAlgorithm::Ps256 => -37,
            SigningAlgorithm::Ps384 => -38,
            SigningAlgorithm::Ps512 => -39,
            SigningAlgorithm::EdDsa => -8,
        }
    }
}

/// Signs bytes and gives the value of the signature.
pub type Sign<'s> = dyn Fn(&[u8]) -> Result<Vec<u8>, Failure> + 's;

/// The certificates of a signer, and the function that signs.
pub struct Signer<'s> {
    /// The algorithm of the signature.
    pub algorithm: SigningAlgorithm,
    /// The certificates in DER, the certificate of the signer first. The root
    /// certificate is not in the list.
    pub certificates: Vec<Vec<u8>>,
    /// Signs a claim.
    pub sign: &'s Sign<'s>,
}

/// One action on a file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Action<'b> {
    /// The name, for example `c2pa.created` or `c2pa.converted`.
    pub name: &'b str,
    /// The time in the format of RFC 3339, or an empty text.
    pub time: &'b str,
    /// The address of the type of the source, or an empty text. The action
    /// `c2pa.created` must have it.
    pub source_type: &'b str,
}

/// The digest of the file that the manifest describes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataHash {
    /// The ranges that are not in the digest, such as the place of the store
    /// in the file. The list is empty for a store in a file of its own.
    pub exclusions: Vec<Exclusion>,
    /// The algorithm. C2PA permits only SHA-256, SHA-384, and SHA-512.
    pub algorithm: Algorithm,
    /// The digest of the bytes outside `exclusions`.
    pub digest: Digest,
}

/// Makes a manifest store with one manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestBuilder<'b> {
    /// The label of the manifest, `urn:c2pa:` and a UUID.
    pub label: &'b str,
    /// The title of the file, or an empty text.
    pub title: &'b str,
    /// The identifier of this version of the file, for example
    /// `xmp:iid:` and a UUID.
    pub instance: &'b str,
    /// The name and the version of the program that makes the claim.
    pub generator: (&'b str, &'b str),
    /// The actions. The first one is `c2pa.created` or `c2pa.opened`.
    pub actions: Vec<Action<'b>>,
    /// The digest of the file.
    pub data_hash: DataHash,
}

const DIGEST: Algorithm = Algorithm::Sha256;

fn is_label(label: &str) -> bool {
    let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || b":-._".contains(&byte);
    label.starts_with("urn:c2pa:") && label.bytes().all(is_allowed)
}

impl ManifestBuilder<'_> {
    fn check(&self, signer: &Signer<'_>) -> Result<(), Failure> {
        let first = self.actions.first().map(|action| action.name);
        let is_strong = matches!(
            self.data_hash.algorithm,
            Algorithm::Sha256 | Algorithm::Sha384 | Algorithm::Sha512
        );
        let mut created = self.actions.iter();
        let has_no_source =
            created.any(|action| action.name == "c2pa.created" && action.source_type.is_empty());
        let is_ok = is_label(self.label)
            && !has_no_source
            && matches!(first, Some("c2pa.created" | "c2pa.opened"))
            && is_strong
            && self.data_hash.digest.0.len() == self.data_hash.algorithm.digest_len()
            && !signer.certificates.is_empty();
        is_ok.then_some(()).ok_or(Failure::Malformed)
    }

    fn actions(&self) -> Value {
        let (name, version) = self.generator;
        let actions = self.actions.iter().map(|action| {
            let agent = Value::map([("name", name.into()), ("version", version.into())]);
            let mut entries = vec![("action", action.name.into()), ("softwareAgent", agent)];
            for (key, text) in [
                ("when", action.time),
                ("digitalSourceType", action.source_type),
            ] {
                if text.is_empty() {
                    continue;
                }
                let value = match key {
                    // CBOR marks a date and time with the tag 0.
                    "when" => Value::Tag(0, Box::new(text.into())),
                    _ => text.into(),
                };
                entries.push((key, value));
            }
            Value::map(entries)
        });
        Value::map([("actions", Value::Array(actions.collect()))])
    }

    fn hash(&self) -> Value {
        let hash = &self.data_hash;
        let exclusions = hash.exclusions.iter().map(|range| {
            Value::map([
                ("start", Value::Int(range.start.into())),
                ("length", Value::Int(range.len.into())),
            ])
        });
        let mut entries = vec![
            ("alg", hash.algorithm.token().into()),
            ("hash", Value::Bytes(hash.digest.0.clone())),
            ("name", "file".into()),
            ("pad", Value::Bytes(Vec::new())),
        ];
        if !hash.exclusions.is_empty() {
            entries.insert(0, ("exclusions", Value::Array(exclusions.collect())));
        }
        Value::map(entries)
    }

    /// Makes the manifest store and signs its claim.
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] for a label, a first action, or a digest that
    /// C2PA does not permit, for an action `c2pa.created` with no source type,
    /// and for a signer with no certificate. [`Failure::Limit`] for a store
    /// whose length does not fit in 32 bits. The function also gives the errors
    /// of [`Signer::sign`].
    pub fn build(&self, signer: &Signer<'_>) -> Result<Vec<u8>, Failure> {
        self.check(signer)?;
        let mut assertions = Vec::new();
        let mut references = Vec::new();
        for (label, data) in [
            ("c2pa.actions.v2", self.actions()),
            ("c2pa.hash.data", self.hash()),
        ] {
            let content = data_box(kind(b"cbor"), label, &data.to_bytes())?;
            references.push(Value::map([
                (
                    "url",
                    Value::Text(format!("self#jumbf=c2pa.assertions/{label}")),
                ),
                ("hash", Value::Bytes(DIGEST.digest(&content).0)),
            ]));
            assertions.push(encode(b"jumb", &[&content])?);
        }
        let (name, version) = self.generator;
        let mut claim = vec![
            ("instanceID", self.instance.into()),
            (
                "claim_generator_info",
                Value::map([("name", name.into()), ("version", version.into())]),
            ),
            (
                "signature",
                Value::Text(format!("self#jumbf=/c2pa/{}/c2pa.signature", self.label)),
            ),
            ("created_assertions", Value::Array(references)),
            ("alg", DIGEST.token().into()),
        ];
        if !self.title.is_empty() {
            claim.push(("dc:title", self.title.into()));
        }
        let claim = Value::map(claim).to_bytes();
        let protected = cose::protected(signer.algorithm.code(), &signer.certificates);
        let signature = (signer.sign)(&cose::to_be_signed(&protected, &claim))?;
        let signature = cose::message(protected, signature);

        let assertions: Vec<&[u8]> = assertions.iter().map(Vec::as_slice).collect();
        let assertions = encode_content(&ASSERTIONS, "c2pa.assertions", &assertions)?;
        let claim = data_box(CLAIM, "c2pa.claim.v2", &claim)?;
        let signature = data_box(SIGNATURE, "c2pa.signature", &signature)?;
        let manifest = encode_content(
            &MANIFEST,
            self.label,
            &[
                &encode(b"jumb", &[&assertions])?,
                &encode(b"jumb", &[&claim])?,
                &encode(b"jumb", &[&signature])?,
            ],
        )?;
        let store = encode_content(&STORE, "c2pa", &[&encode(b"jumb", &[&manifest])?])?;
        encode(b"jumb", &[&store])
    }
}

/// The content of a superbox with one box of CBOR data.
fn data_box(kind: [u8; 16], label: &str, data: &[u8]) -> Result<Vec<u8>, Failure> {
    encode_content(&kind, label, &[&encode(b"cbor", &[data])?])
}
