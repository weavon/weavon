use std::collections::HashSet;
use std::ops::Range;

use weavon_ast::json::{JsonKind, JsonTape, JsonValue};
use weavon_plugin_kit::read_failure;
use weavon_plugin_sdk::{Failure, Input, MAX_READ};

use super::cbor::{self, Value};
use super::cose::Signature;
use super::jumbf::{Kind, Superbox, kind};
use crate::digest::{Algorithm, Budget};
use crate::finding::{Findings, Level};

pub(super) const STORE: Kind = kind(b"c2pa");
pub(super) const MANIFEST: Kind = kind(b"c2ma");
const UPDATE_MANIFEST: Kind = kind(b"c2um");
const COMPRESSED_MANIFEST: Kind = kind(b"c2cm");
pub(super) const ASSERTIONS: Kind = kind(b"c2as");
pub(super) const CLAIM: Kind = kind(b"c2cl");
pub(super) const SIGNATURE: Kind = kind(b"c2cs");
const MAX_JSON_VALUES: usize = 1 << 14;

/// The manifests of a file. The last manifest is the active manifest, which
/// describes the file as it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Store<'b> {
    /// The manifests, in the order of the store.
    pub manifests: Vec<Manifest<'b>>,
}

/// A manifest, which is a claim about a file with its assertions and its
/// signature.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest<'b> {
    /// The label of the manifest, usually a URN.
    pub label: &'b str,
    /// Tells whether the manifest is an update manifest. It does not have a
    /// digest of the file.
    pub is_update: bool,
    /// Tells whether the manifest has compression. The plugin does not read
    /// its content.
    pub is_compressed: bool,
    /// The claim, or [`Value::Null`] when the manifest has no claim.
    pub claim: Value,
    /// The assertions, in the order of the store.
    pub assertions: Vec<Assertion<'b>>,
    /// The signature, or `None` when the manifest has no signature.
    pub signature: Option<Signature>,
    bytes: &'b [u8],
}

/// A statement about the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Assertion<'b> {
    /// The label, for example `c2pa.actions`.
    pub label: &'b str,
    /// The parsed content.
    pub content: Content<'b>,
    bytes: &'b [u8],
}

/// The content of an assertion.
#[derive(Debug, Clone, PartialEq)]
pub enum Content<'b> {
    /// CBOR or JSON data.
    Data(Value),
    /// A file, such as a thumbnail.
    File {
        /// The media type.
        media_type: &'b str,
        /// The length in bytes.
        len: usize,
    },
    /// Content of a different type.
    Other,
}

/// A range of bytes that the digest of the file does not cover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exclusion {
    /// The offset of the first byte.
    pub start: u64,
    /// The number of bytes.
    pub len: u64,
}

fn data(json: JsonValue<'_>) -> Value {
    match json.kind() {
        JsonKind::String(text) => Value::Text(text.to_owned()),
        JsonKind::Number(text) => text
            .parse::<i64>()
            .map(|number| Value::Int(number.into()))
            .or_else(|_| text.parse().map(Value::Float))
            .unwrap_or(Value::Null),
        JsonKind::Bool(value) => Value::Bool(value),
        JsonKind::Null => Value::Null,
        _ if json.is_array() => Value::Array(json.items().map(data).collect()),
        _ => Value::map(json.entries().map(|(key, value)| (key, data(value)))),
    }
}

impl<'b> Content<'b> {
    fn parse(found: &Superbox<'b>) -> Result<Content<'b>, Failure> {
        if let Some(bytes) = found.content(b"cbor") {
            return cbor::parse(bytes).map(Content::Data);
        }
        if let Some(bytes) = found.content(b"json") {
            let end = bytes.iter().rposition(|&byte| byte != 0);
            let bytes = bytes
                .get(..end.map_or(0, |end| end + 1))
                .unwrap_or_default();
            let tape = JsonTape::parse_with_max_values(bytes, MAX_JSON_VALUES);
            return match tape {
                Ok(tape) => Ok(Content::Data(data(tape.root()))),
                Err(error) if error.is_too_deep() || error.is_too_many_values() => {
                    Err(Failure::Limit)
                }
                Err(_) => Err(Failure::Malformed),
            };
        }
        // The box `bfdb` has flags, and the media type up to a zero byte.
        let (Some(description), Some(file)) = (found.content(b"bfdb"), found.content(b"bidb"))
        else {
            return Ok(Content::Other);
        };
        let media_type = description.get(1..).unwrap_or_default();
        let media_type = media_type.split(|&byte| byte == 0).next();
        Ok(Content::File {
            media_type: std::str::from_utf8(media_type.unwrap_or_default()).unwrap_or_default(),
            len: file.len(),
        })
    }
}

fn is_version_of(label: &str, name: &str) -> bool {
    let rest = label.strip_prefix(name);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '_']))
}

impl Assertion<'_> {
    /// Tells whether the assertion is of the type `name`. The label can have a
    /// version, such as `.v2`, and a number, such as `__1`.
    pub fn is(&self, name: &str) -> bool {
        is_version_of(self.label, name)
    }
}

impl<'b> Manifest<'b> {
    fn parse(found: &Superbox<'b>) -> Result<Manifest<'b>, Failure> {
        let mut manifest = Manifest {
            label: found.label,
            is_update: found.kind == UPDATE_MANIFEST,
            is_compressed: found.kind == COMPRESSED_MANIFEST,
            claim: Value::Null,
            assertions: Vec::new(),
            signature: None,
            bytes: found.bytes,
        };
        for child in &found.children {
            match child.kind {
                CLAIM => {
                    let bytes = child.content(b"cbor").ok_or(Failure::Malformed)?;
                    manifest.claim = cbor::parse(bytes)?;
                }
                SIGNATURE => {
                    let bytes = child.content(b"cbor").ok_or(Failure::Malformed)?;
                    manifest.signature = Some(Signature::parse(bytes)?);
                }
                ASSERTIONS => {
                    for child in &child.children {
                        manifest.assertions.push(Assertion {
                            label: child.label,
                            content: Content::parse(child)?,
                            bytes: child.bytes,
                        });
                    }
                }
                _ => {}
            }
        }
        Ok(manifest)
    }

    /// The text of the field `name` of the claim.
    pub fn text(&self, name: &str) -> &str {
        let value = self.claim.get(name).and_then(Value::as_text);
        value.unwrap_or_default()
    }

    /// The program that made the claim.
    pub fn generator(&self) -> String {
        let info = self.claim.get("claim_generator_info");
        let info = info.map(|info| info.items().first().unwrap_or(info));
        let part = |name| info.and_then(|info| info.get(name)?.as_text());
        match (part("name"), part("version")) {
            (Some(name), Some(version)) => format!("{name} {version}"),
            (Some(name), None) => name.to_owned(),
            _ => self.text("claim_generator").to_owned(),
        }
    }

    /// The references of the claim to its assertions.
    fn references(&self) -> impl Iterator<Item = &Value> {
        ["assertions", "created_assertions", "gathered_assertions"]
            .into_iter()
            .filter_map(|name| self.claim.get(name))
            .flat_map(Value::items)
    }

    fn algorithm<'v>(&'v self, reference: &'v Value) -> &'v str {
        let own = reference.get("alg").and_then(Value::as_text);
        own.or_else(|| self.claim.get("alg")?.as_text())
            .unwrap_or("sha256")
    }
}

/// The path in a JUMBF address, such as `/c2pa/LABEL/c2pa.assertions/NAME`.
fn path(url: &str) -> &str {
    url.strip_prefix("self#jumbf=").unwrap_or(url)
}

/// The label of the manifest and the label of the assertion of a JUMBF
/// address. A relative address has no manifest.
fn assertion_label(url: &str) -> Option<(Option<&str>, &str)> {
    let path = path(url);
    let (manifest, rest) = match path.strip_prefix("/c2pa/") {
        Some(rest) => {
            let (manifest, rest) = rest.split_once('/')?;
            (Some(manifest), rest)
        }
        None => (None, path),
    };
    Some((manifest, rest.strip_prefix("c2pa.assertions/")?))
}

enum Match {
    Yes,
    No,
    NotChecked(String),
}

fn compare(algorithm: &str, expected: &Value, bytes: &[u8], budget: &mut Budget) -> Match {
    let Some(algorithm) = Algorithm::from_name(algorithm) else {
        return Match::NotChecked(format!(
            "The plugin does not know the algorithm {algorithm}."
        ));
    };
    if !budget.take(algorithm, bytes.len() as u64) {
        return Match::NotChecked("The digest is above the limit of one run.".to_owned());
    }
    if expected.as_bytes() == Some(algorithm.digest(bytes).0.as_slice()) {
        Match::Yes
    } else {
        Match::No
    }
}

impl<'b> Store<'b> {
    /// Reads the boxes of a manifest store.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] for boxes with no manifest store,
    /// [`Failure::Malformed`] for damaged boxes or damaged data, and
    /// [`Failure::Limit`] for data that passes a cap.
    pub fn parse(boxes: &[Superbox<'b>]) -> Result<Store<'b>, Failure> {
        let store = boxes.iter().find(|found| found.kind == STORE);
        let manifests = store.ok_or(Failure::UnknownFormat)?.children.iter();
        let manifests = manifests
            .filter(|found| [MANIFEST, UPDATE_MANIFEST, COMPRESSED_MANIFEST].contains(&found.kind));
        Ok(Store {
            manifests: manifests.map(Manifest::parse).collect::<Result<_, _>>()?,
        })
    }

    /// The last manifest, or `None` for a store with no manifest.
    pub fn active(&self) -> Option<&Manifest<'b>> {
        self.manifests.last()
    }

    /// Checks the claims, the digests of the assertions and of the ingredient
    /// manifests, and the dates of the signatures. The checks do not include the value of a signature.
    pub fn check(&self, budget: &mut Budget) -> Findings {
        let mut findings = Findings::default();
        if self.manifests.is_empty() {
            findings.error("Manifest store", "The store has no manifest.");
        }
        let redacted: HashSet<&str> = self
            .manifests
            .iter()
            .filter_map(|manifest| manifest.claim.get("redacted_assertions"))
            .flat_map(Value::items)
            .filter_map(Value::as_text)
            .map(path)
            .collect();
        for manifest in &self.manifests {
            if manifest.is_compressed {
                let text = "The plugin does not read a manifest with compression.";
                findings.add(Level::NotChecked, manifest.label, text);
                continue;
            }
            self.check_assertions(manifest, &redacted, budget, &mut findings);
            self.check_ingredients(manifest, budget, &mut findings);
            check_signature(manifest, &mut findings);
        }
        findings
    }

    fn check_assertions(
        &self,
        manifest: &Manifest<'_>,
        redacted: &HashSet<&str>,
        budget: &mut Budget,
        findings: &mut Findings,
    ) {
        if manifest.claim == Value::Null {
            findings.error(manifest.label, "The manifest has no claim.");
            return;
        }
        let mut named = HashSet::new();
        for reference in manifest.references() {
            let url = reference.get("url").and_then(Value::as_text);
            let url = url.unwrap_or_default();
            let label = assertion_label(url)
                .filter(|(owner, _)| owner.is_none_or(|owner| owner == manifest.label));
            let Some((_, label)) = label else {
                findings.error(url, "The claim has an address that is not an assertion.");
                continue;
            };
            named.insert(label);
            let mut assertions = manifest.assertions.iter();
            let Some(assertion) = assertions.find(|known| known.label == label) else {
                let full = format!("/c2pa/{}/c2pa.assertions/{label}", manifest.label);
                if redacted.contains(full.as_str()) {
                    findings.warning(label, "A later manifest removed the assertion.");
                } else {
                    findings.error(label, "The manifest does not have the assertion.");
                }
                continue;
            };
            let hash = reference.get("hash").unwrap_or(&Value::Null);
            match compare(manifest.algorithm(reference), hash, assertion.bytes, budget) {
                Match::Yes => findings.add(Level::Passed, label, "The digest matches."),
                Match::No => findings.error(label, "The digest does not match the assertion."),
                Match::NotChecked(text) => findings.add(Level::NotChecked, label, text),
            }
        }
        for assertion in &manifest.assertions {
            if !named.contains(assertion.label) {
                findings.error(assertion.label, "The claim does not name the assertion.");
            }
        }
    }

    fn check_ingredients(
        &self,
        manifest: &Manifest<'_>,
        budget: &mut Budget,
        findings: &mut Findings,
    ) {
        for assertion in &manifest.assertions {
            let Content::Data(data) = &assertion.content else {
                continue;
            };
            let reference = data.get("c2pa_manifest").or(data.get("activeManifest"));
            let Some(reference) = reference.filter(|_| assertion.is("c2pa.ingredient")) else {
                continue;
            };
            let url = reference.get("url").and_then(Value::as_text);
            let label = path(url.unwrap_or_default());
            let label = label.strip_prefix("/c2pa/").unwrap_or(label);
            let mut manifests = self.manifests.iter();
            let Some(source) = manifests.find(|known| known.label == label) else {
                let text = format!("The store does not have the manifest {label}.");
                findings.error(assertion.label, text);
                continue;
            };
            let hash = reference.get("hash").unwrap_or(&Value::Null);
            let algorithm = manifest.algorithm(reference);
            match compare(algorithm, hash, source.bytes, budget) {
                Match::Yes => {
                    findings.add(
                        Level::Passed,
                        assertion.label,
                        "The digest of the ingredient manifest matches.",
                    );
                }
                Match::No => findings.error(
                    assertion.label,
                    "The digest does not match the ingredient manifest.",
                ),
                Match::NotChecked(text) => {
                    findings.add(Level::NotChecked, assertion.label, text);
                }
            }
        }
    }

    /// Checks the digest of the file in the active manifest. `asset` is `None`
    /// for a store in a file of its own, and `store_len` is the length of the
    /// store in bytes.
    ///
    /// # Errors
    ///
    /// [`Failure::Input`] when the host refuses a read.
    pub fn check_asset(
        &self,
        asset: Option<&Input>,
        store_len: usize,
        budget: &mut Budget,
        findings: &mut Findings,
    ) -> Result<(), Failure> {
        const NAME: &str = "c2pa.hash.";
        let Some(active) = self.active().filter(|active| !active.is_compressed) else {
            return Ok(());
        };
        let digests = active.assertions.iter().filter_map(|assertion| {
            let Content::Data(data) = &assertion.content else {
                return None;
            };
            let is_digest = assertion.label.starts_with(NAME);
            is_digest.then_some((assertion, data))
        });
        let mut has_digest = false;
        for (assertion, data) in digests {
            has_digest = true;
            let (level, text) = match asset {
                None => (
                    Level::NotChecked,
                    "The manifest store is not in a file, so there is no file to check.",
                ),
                Some(asset) if assertion.is("c2pa.hash.data") => {
                    let excluded = exclusions(data);
                    check_exclusions(excluded.as_deref(), store_len, findings);
                    let covered = covered(asset.len(), &excluded.unwrap_or_default());
                    match Algorithm::from_name(active.algorithm(data)) {
                        Some(algorithm) => check_data(asset, data, &covered, algorithm, budget)?,
                        None => (
                            Level::NotChecked,
                            "The plugin does not know the algorithm of the digest.",
                        ),
                    }
                }
                Some(_) => (
                    Level::NotChecked,
                    "The plugin does not check this type of file digest.",
                ),
            };
            findings.add(level, assertion.label, text);
        }
        if active.is_update {
            let text = "The active manifest is an update manifest. The digest of the file is in an earlier manifest, and the plugin did not check it.";
            findings.add(Level::NotChecked, active.label, text);
        } else if !has_digest {
            findings.error(active.label, "The manifest has no digest of the file.");
        }
        Ok(())
    }
}

/// The bytes other than the store that a digest can exclude with no warning. A
/// JPEG file has headers in the store, and a PDF file has an object around it.
const MAX_UNCOVERED_BYTES: u64 = 4_096;

/// A person can change an excluded part of the file, and the digest still
/// matches. The check compares only the lengths.
fn check_exclusions(excluded: Option<&[Exclusion]>, store_len: usize, findings: &mut Findings) {
    let Some(excluded) = excluded else {
        findings.error("c2pa.hash.data", "The exclusions are not valid.");
        return;
    };
    let other = excluded_len(excluded).saturating_sub(store_len as u64);
    if other > MAX_UNCOVERED_BYTES {
        let text =
            format!("The digest does not cover {other} bytes that are not the manifest store.");
        findings.warning("c2pa.hash.data", text);
    }
}

fn excluded_len(excluded: &[Exclusion]) -> u64 {
    let lens = excluded.iter().map(|range| range.len);
    lens.fold(0, u64::saturating_add)
}

/// The ranges of a file of `len` bytes that are not in `excluded`.
fn covered(len: u64, excluded: &[Exclusion]) -> Vec<Range<u64>> {
    let mut covered = Vec::new();
    let mut offset = 0;
    for range in excluded {
        if range.start > offset {
            covered.push(offset..range.start.min(len));
        }
        offset = offset.max(range.start.saturating_add(range.len)).min(len);
    }
    covered.push(offset..len);
    covered
}

fn check_data(
    asset: &Input,
    data: &Value,
    covered: &[Range<u64>],
    algorithm: Algorithm,
    budget: &mut Budget,
) -> Result<(Level, &'static str), Failure> {
    let len = covered.iter().map(|range| range.end - range.start).sum();
    if !budget.take(algorithm, len) {
        let text =
            "The file is above the limit of one run, so the plugin did not check its digest.";
        return Ok((Level::NotChecked, text));
    }
    let mut hasher = algorithm.hasher();
    let mut buffer = vec![0; MAX_READ];
    for range in covered {
        let mut offset = range.start;
        while offset < range.end {
            let len = (range.end - offset).min(MAX_READ as u64) as usize;
            let part = buffer.get_mut(..len).unwrap_or_default();
            asset.read_exact_at(offset, part).map_err(read_failure)?;
            hasher.update(part);
            offset += len as u64;
        }
    }
    let is_match = data.get("hash").and_then(Value::as_bytes) == Some(&hasher.finish().0);
    Ok(if is_match {
        (Level::Passed, "The digest matches the file.")
    } else {
        (Level::Error, "The digest does not match the file.")
    })
}

fn exclusions(data: &Value) -> Option<Vec<Exclusion>> {
    let Some(list) = data.get("exclusions") else {
        return Some(Vec::new());
    };
    let list = list.items().iter().map(|range| {
        Some(Exclusion {
            start: range.get("start")?.as_u64()?,
            len: range.get("length")?.as_u64()?,
        })
    });
    let mut list: Vec<Exclusion> = list.collect::<Option<_>>()?;
    list.sort_unstable_by_key(|range| range.start);
    Some(list)
}

fn check_signature(manifest: &Manifest<'_>, findings: &mut Findings) {
    let item = manifest.label;
    let Some(signature) = &manifest.signature else {
        findings.error(item, "The manifest has no signature.");
        return;
    };
    if signature.algorithm.is_none() {
        findings.error(item, "C2PA does not permit the algorithm of the signature.");
    }
    let Some(signer) = signature.certificates.first() else {
        findings.error(item, "The signature has no certificate.");
        return;
    };
    if let Some(time) = &signature.time
        && (*time < signer.not_before || *time > signer.not_after)
    {
        findings.error(
            item,
            "The certificate was not valid at the time of the time stamp.",
        );
    }
    findings.add(
        Level::NotChecked,
        item,
        "The plugin shows the signature and does not verify its value or the trust in the signer.",
    );
}
