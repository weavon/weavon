use std::collections::{HashMap, HashSet};
use std::ops::Range;

use weavon_plugin_kit::doc::{concat, copy};
use weavon_plugin_kit::json::{self, JsonKind, JsonValue};
use weavon_plugin_kit::read_failure;
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Kept, Work, add, check_fuel, collect, sort_by};
use weavon_plugin_sdk::{Failure, Input, MAX_READ, fueled};

use super::cbor::{self, Value};
use super::cose::{Signature, TimeStamp};
use super::jumbf::{Boxes, Kind, Superbox, is_padding, kind};
use crate::digest::{Algorithm, Budget};
use crate::finding::{Findings, Level};

pub(super) const STORE: Kind = kind(b"c2pa");
pub(super) const MANIFEST: Kind = kind(b"c2ma");
const UPDATE_MANIFEST: Kind = kind(b"c2um");
const COMPRESSED_MANIFEST: Kind = kind(b"c2cm");
const MANIFESTS: [Kind; 3] = [MANIFEST, UPDATE_MANIFEST, COMPRESSED_MANIFEST];
pub(super) const ASSERTIONS: Kind = kind(b"c2as");
pub(super) const CLAIM: Kind = kind(b"c2cl");
pub(super) const SIGNATURE: Kind = kind(b"c2cs");
const MAX_JSON_VALUES: usize = 1 << 14;
/// The measured fuel to copy a value of a JSON text.
const UNITS_PER_JSON_VALUE: u64 = 600;
/// The measured fuel to write a manifest and an assertion.
const UNITS_PER_MANIFEST: u64 = 18_500;
const UNITS_PER_ASSERTION: u64 = 10_000;
/// The measured fuel to find the claim, the signature, and the assertions among the
/// boxes of a manifest, for each box.
const UNITS_PER_CHILD: u64 = 100;
/// The measured fuel to check a reference of a claim, and a range that a digest
/// does not cover.
const UNITS_PER_REFERENCE: u64 = 2_500;
const UNITS_PER_RANGE: u64 = 3_000;
/// The usual fuel for the finding of a manifest and of an assertion.
const UNITS_PER_RESULT: u64 = 20_000;
/// The fuel for more findings, such as errors.
const UNITS_OF_ERRORS: u64 = 500_000;

/// The manifests of a file. The last manifest is the active manifest, which
/// describes the file as it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Store<'b> {
    /// The manifests, in the order of the store.
    pub manifests: Vec<Manifest<'b>>,
    /// A file can have an earlier store in a different place, but not in the same
    /// place.
    stores: usize,
    others: Vec<Other<'b>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Other<'b> {
    Superbox(&'b str),
    /// The ID or the digest in the description of a superbox.
    Description(&'b str),
    Salt(&'b str),
    Content {
        parent: &'b str,
        kind: [u8; 4],
    },
}

impl<'b> Other<'b> {
    fn find(found: &Superbox<'b>, others: &mut Vec<Other<'b>>) {
        let children: Option<&[Kind]> = match found.kind {
            STORE => Some(&MANIFESTS),
            MANIFEST | UPDATE_MANIFEST => Some(&[CLAIM, SIGNATURE, ASSERTIONS]),
            CLAIM | SIGNATURE => Some(&[]),
            // The claim must name each assertion.
            ASSERTIONS => None,
            _ => return,
        };
        if found.has_id_or_digest {
            add(others, Other::Description(found.name()));
        }
        if found.has_salt {
            add(others, Other::Salt(found.name()));
        }
        let mut has_message = matches!(found.kind, CLAIM | SIGNATURE);
        for (kind, bytes) in fueled(&found.content) {
            if has_message && kind == b"cbor" {
                has_message = false;
            } else if !is_free(kind, bytes) {
                let parent = found.name();
                let content = Other::Content {
                    parent,
                    kind: *kind,
                };
                add(others, content);
            }
        }
        let Some(children) = children else {
            return;
        };
        for child in fueled(&found.children) {
            if children.contains(&child.kind) {
                Other::find(child, others);
            } else {
                add(others, Other::Superbox(child.name()));
            }
        }
    }
}

/// A box `free` has no meaning, and it only fills up space.
fn is_free(kind: &[u8; 4], bytes: &[u8]) -> bool {
    kind == b"free" && is_padding(bytes)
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

/// The file of a manifest store.
#[derive(Debug, Clone, Copy)]
pub struct Asset<'a> {
    /// The file.
    pub file: &'a Input,
    /// The ranges of the file that hold the store and the headers around it.
    pub places: &'a [Range<u64>],
}

/// The result of the check of an assertion against its claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// The claim names the assertion, and the digest matches.
    Match,
    /// The assertion is not a part of the claim. The digest does not match, the
    /// claim does not name the label exactly one time, or two assertions have
    /// the label.
    Failed,
    /// The plugin did not compare the digest.
    NotChecked,
}

/// The results of the checks of a [`Store`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// The results.
    pub findings: Findings,
    /// Tells whether the plugin did not compare a digest.
    pub has_unchecked_digest: bool,
    /// The result for each assertion, in the order of [`Store::manifests`] and
    /// of [`Manifest::assertions`].
    pub assertions: Vec<Vec<Check>>,
}

impl Report {
    pub(super) fn unchecked_digest(&mut self, item: &str, text: impl AsRef<str>) {
        self.has_unchecked_digest = true;
        self.findings.add(Level::NotChecked, item, text);
    }
}

fn data(json: JsonValue<'_>, work: &Work) -> Result<Value, Failure> {
    work.spend(1, UNITS_PER_JSON_VALUE)?;
    Ok(match json.kind() {
        JsonKind::String(text) => Value::Text(copy(text)),
        JsonKind::Number(text) => parse_number::<i64>(text)
            .map(|number| Value::Int(number.into()))
            .or_else(|| parse_number(text).map(Value::Float))
            .unwrap_or(Value::Null),
        JsonKind::Bool(value) => Value::Bool(value),
        JsonKind::Null => Value::Null,
        JsonKind::Array => {
            let items = json.items().map(|item| data(item, work));
            Value::Array(items.collect::<Result<_, _>>()?)
        }
        JsonKind::Object => {
            let entries = json.entries().map(|(key, value)| {
                let key = Value::Text(copy(key));
                Ok((key, data(value, work)?))
            });
            Value::Map(entries.collect::<Result<_, _>>()?)
        }
    })
}

impl<'b> Content<'b> {
    fn parse(found: &Superbox<'b>, work: &Work) -> Result<Content<'b>, Failure> {
        if let Some(bytes) = found.content(b"cbor") {
            return cbor::parse_with(bytes, work).map(Content::Data);
        }
        if let Some(bytes) = found.content(b"json") {
            let end = bytes.iter().rposition(|&byte| byte != 0);
            let bytes = bytes
                .get(..end.map_or(0, |end| end + 1))
                .unwrap_or_default();
            return json::read(bytes, MAX_JSON_VALUES, |root| {
                data(root, work).map(Content::Data)
            });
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
    fn parse(found: &Superbox<'b>, work: &Work) -> Result<Manifest<'b>, Failure> {
        // After a failure the run ends, so it uses no fuel to release the manifest.
        let mut manifest = Kept::new(Manifest {
            label: found.label,
            is_update: found.kind == UPDATE_MANIFEST,
            is_compressed: found.kind == COMPRESSED_MANIFEST,
            claim: Value::Null,
            assertions: Vec::new(),
            signature: None,
            bytes: found.bytes,
        });
        check_fuel(found.children.len() as u64 * UNITS_PER_CHILD)?;
        for kind in [CLAIM, SIGNATURE, ASSERTIONS] {
            // C2PA permits one box of each of these kinds.
            if found
                .children
                .iter()
                .filter(|child| child.kind == kind)
                .count()
                > 1
            {
                return Err(Failure::Malformed);
            }
        }
        for child in &found.children {
            match child.kind {
                CLAIM => {
                    let bytes = child.content(b"cbor").ok_or(Failure::Malformed)?;
                    manifest.claim = cbor::parse_with(bytes, work)?;
                }
                SIGNATURE => {
                    let bytes = child.content(b"cbor").ok_or(Failure::Malformed)?;
                    manifest.signature = Some(Signature::parse(bytes, work)?);
                }
                ASSERTIONS => {
                    manifest.assertions = collect(child.children.iter().map(|child| {
                        Ok(Assertion {
                            label: child.label,
                            content: Content::parse(child, work)?,
                            bytes: child.bytes,
                        })
                    }))?;
                }
                _ => {}
            }
        }
        Ok(Kept::into_inner(manifest))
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
            (Some(name), Some(version)) => concat(&[name, " ", version]),
            (Some(name), None) => copy(name),
            _ => copy(self.text("claim_generator")),
        }
    }

    /// The references of the claim to its assertions.
    fn references(&self) -> impl Iterator<Item = &Value> {
        ["assertions", "created_assertions", "gathered_assertions"]
            .into_iter()
            .filter_map(|name| self.claim.get(name))
            .flat_map(Value::items)
    }

    /// The addresses of the assertions that the claim removes from earlier
    /// manifests, or `None` when they are not a list.
    fn removed(&self) -> Option<&[Value]> {
        match self.claim.get("redacted_assertions") {
            None => Some(&[]),
            Some(Value::Array(list)) => Some(list),
            Some(_) => None,
        }
    }

    fn algorithm<'v>(&'v self, reference: &'v Value) -> &'v str {
        let own = reference.get("alg").and_then(Value::as_text);
        own.or_else(|| self.claim.get("alg")?.as_text())
            .unwrap_or("sha256")
    }
}

pub(super) fn text_of_stores(stores: usize) -> String {
    format!("The file has {stores} manifest stores. The plugin reads the last one.")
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
        return Match::NotChecked(concat(&[
            "The plugin does not know the algorithm ",
            algorithm,
            ".",
        ]));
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
    /// Reads the last manifest store in `boxes`.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] for boxes with no manifest store,
    /// [`Failure::Malformed`] for damaged boxes or damaged data, and
    /// [`Failure::Limit`] for data that passes a cap or that does not fit in
    /// `budget`.
    pub fn parse(boxes: &Boxes<'b>, budget: &Budget) -> Result<Store<'b>, Failure> {
        let superboxes = boxes.superboxes.iter();
        let (stores, unknown): (Vec<_>, Vec<_>) = superboxes.partition(|one| one.kind == STORE);
        let store = stores.last().ok_or(Failure::UnknownFormat)?;
        let manifests = store.children.iter();
        let manifests = manifests.filter(|found| MANIFESTS.contains(&found.kind));
        let content = boxes.content.iter();
        let content = content.filter(|(kind, bytes)| !is_free(kind, bytes));
        let content = content.map(|(kind, _)| Other::Content {
            parent: "Manifest store",
            kind: *kind,
        });
        let unknown = unknown.iter().map(|found| Other::Superbox(found.name()));
        let mut others = collect(content.chain(unknown).map(Ok))?;
        for store in &stores {
            Other::find(store, &mut others);
        }
        Ok(Store {
            manifests: collect(manifests.map(|found| Manifest::parse(found, budget.work())))?,
            stores: stores.len(),
            others,
        })
    }

    /// The last manifest, or `None` for a store with no manifest.
    pub fn active(&self) -> Option<&Manifest<'b>> {
        self.manifests.last()
    }

    /// Checks the claims, the digests of the assertions and of the ingredient
    /// manifests, and the dates of the signatures. It also finds the parts of the
    /// store that no check covers. In the active manifest, it also checks the
    /// digest of the file. It does not check the value of a signature.
    ///
    /// `asset` is `None` for a store in a file of its own.
    ///
    /// # Errors
    ///
    /// [`Failure::Input`] when the host refuses a read, and [`Failure::Limit`]
    /// for a store that does not fit in `budget`.
    pub fn check(&self, asset: Option<Asset<'_>>, budget: &mut Budget) -> Result<Report, Failure> {
        let mut report = Report::default();
        let assertions = self.manifests.iter().map(|one| one.assertions.len());
        let (manifests, assertions) = (
            self.manifests.len() as u64,
            assertions.sum::<usize>() as u64,
        );
        budget.need(manifests * UNITS_PER_MANIFEST + assertions * UNITS_PER_ASSERTION)?;
        let references = self.manifests.iter().map(|one| {
            let removed = one.removed().unwrap_or_default();
            one.references().count() + removed.len()
        });
        budget.need(references.sum::<usize>() as u64 * UNITS_PER_REFERENCE)?;
        let results = (manifests + assertions) * UNITS_PER_RESULT + UNITS_OF_ERRORS;
        budget.reserve(results);
        let assertions = self.manifests.iter().flat_map(|one| &one.assertions);
        budget.keep_for_short(assertions.map(|assertion| assertion.bytes.len() as u64));
        if self.manifests.is_empty() {
            let text = "The store has no manifest.";
            report.findings.error("Manifest store", text);
        }
        if self.stores > 1 {
            let text = text_of_stores(self.stores);
            report.findings.error("Manifest store", text);
        }
        for other in &self.others {
            match other {
                Other::Superbox(label) => {
                    report.unchecked_digest(label, "The plugin does not check this box.");
                }
                Other::Description(label) => {
                    let text = "The plugin does not check the ID and the digest in the description of this box.";
                    report.unchecked_digest(label, text);
                }
                Other::Salt(label) => {
                    let text = "No digest covers the salt of this box.";
                    report.findings.error(*label, text);
                }
                Other::Content { parent, kind } => {
                    let kind = String::from_utf8_lossy(kind);
                    let text = format!("C2PA does not permit the content {kind} in this box.");
                    report.findings.error(*parent, text);
                }
            }
        }
        let mut numbers = HashMap::new();
        for (number, manifest) in self.manifests.iter().enumerate() {
            if numbers.insert(manifest.label, number).is_some() {
                let text = "The store has more than one manifest with this label.";
                report.findings.error(manifest.label, text);
            }
        }
        let removed = self.removed(&numbers, &mut report.findings);
        for (number, manifest) in self.manifests.iter().enumerate() {
            if manifest.is_compressed {
                let text = "The plugin does not read a manifest with compression.";
                report.unchecked_digest(manifest.label, text);
                let checks = vec![Check::NotChecked; manifest.assertions.len()];
                report.assertions.push(checks);
                continue;
            }
            let is_removed = |label: &str| removed.contains(&(number, label));
            let checks = check_assertions(manifest, is_removed, budget, &mut report);
            report.assertions.push(checks);
            self.check_ingredients(manifest, &numbers, budget, &mut report);
            check_signature(manifest, &mut report.findings);
        }
        if let Some(active) = self.active().filter(|active| !active.is_compressed) {
            check_asset(active, asset, budget, &mut report)?;
        }
        budget.need(report.findings.units().saturating_sub(results))?;
        Ok(report)
    }

    fn removed(
        &self,
        numbers: &HashMap<&str, usize>,
        findings: &mut Findings,
    ) -> HashSet<(usize, &str)> {
        const NEEDED: [&str; 2] = ["c2pa.actions", "c2pa.hash"];
        let mut removed = HashSet::new();
        for (remover, manifest) in self.manifests.iter().enumerate() {
            let Some(list) = manifest.removed() else {
                let text = "The field redacted_assertions is not a list.";
                findings.error(manifest.label, text);
                continue;
            };
            for address in list {
                let address = address.as_text().unwrap_or_default();
                let target = assertion_label(address).and_then(|(owner, label)| {
                    let owner = *numbers.get(owner?)?;
                    let is_needed = NEEDED.iter().any(|name| is_version_of(label, name));
                    (owner < remover && !is_needed).then_some((owner, label))
                });
                match target {
                    Some(target) => {
                        removed.insert(target);
                    }
                    None => findings.error(address, "The claim cannot remove this assertion."),
                }
            }
        }
        removed
    }

    fn check_ingredients(
        &self,
        manifest: &Manifest<'_>,
        numbers: &HashMap<&str, usize>,
        budget: &mut Budget,
        report: &mut Report,
    ) {
        for assertion in &manifest.assertions {
            let Content::Data(data) = &assertion.content else {
                continue;
            };
            if !assertion.is("c2pa.ingredient") {
                continue;
            }
            let Some(reference) = ingredient_manifest(data) else {
                continue;
            };
            let url = reference.get("url").and_then(Value::as_text);
            let label = path(url.unwrap_or_default());
            let label = label.strip_prefix("/c2pa/").unwrap_or(label);
            let source = numbers.get(label);
            let Some(source) = source.and_then(|number| self.manifests.get(*number)) else {
                let text = concat(&["The store does not have the manifest ", label, "."]);
                report.findings.error(assertion.label, text);
                continue;
            };
            let hash = reference.get("hash").unwrap_or(&Value::Null);
            let algorithm = manifest.algorithm(reference);
            match compare(algorithm, hash, source.bytes, budget) {
                Match::Yes => report.findings.add(
                    Level::Passed,
                    assertion.label,
                    "The digest of the ingredient manifest matches.",
                ),
                Match::No => report.findings.error(
                    assertion.label,
                    "The digest does not match the ingredient manifest.",
                ),
                Match::NotChecked(text) => report.unchecked_digest(assertion.label, text),
            }
        }
    }
}

/// The reference of an ingredient to its manifest. A newer ingredient has the
/// field `activeManifest`, and an older one has `c2pa_manifest`.
pub(super) fn ingredient_manifest(ingredient: &Value) -> Option<&Value> {
    let manifest = ingredient.get("activeManifest");
    manifest.or_else(|| ingredient.get("c2pa_manifest"))
}

fn check_assertions(
    manifest: &Manifest<'_>,
    is_removed: impl Fn(&str) -> bool,
    budget: &mut Budget,
    report: &mut Report,
) -> Vec<Check> {
    if manifest.claim == Value::Null {
        let text = "The manifest has no claim.";
        report.findings.error(manifest.label, text);
        return vec![Check::Failed; manifest.assertions.len()];
    }
    let mut checks = vec![None; manifest.assertions.len()];
    let mut numbers = HashMap::new();
    for (number, assertion) in manifest.assertions.iter().enumerate() {
        if let Some(earlier) = numbers.insert(assertion.label, number) {
            checks[earlier] = Some(Check::Failed);
            checks[number] = Some(Check::Failed);
            let text = "The manifest has more than one assertion with this label.";
            report.findings.error(assertion.label, text);
        }
    }
    let mut named = HashSet::new();
    for reference in manifest.references() {
        let url = reference.get("url").and_then(Value::as_text);
        let url = url.unwrap_or_default();
        let label = assertion_label(url)
            .filter(|(owner, _)| owner.is_none_or(|owner| owner == manifest.label));
        let Some((_, label)) = label else {
            let text = "The claim has an address that is not an assertion.";
            report.findings.error(url, text);
            continue;
        };
        let number = numbers.get(label).copied();
        if !named.insert(label) {
            let text = "The claim names the assertion more than one time.";
            report.findings.error(label, text);
            if let Some(number) = number {
                checks[number] = Some(Check::Failed);
            }
            continue;
        }
        let Some(number) = number else {
            if is_removed(label) {
                let text = "A later manifest removed the assertion.";
                report.findings.warning(label, text);
            } else {
                let text = "The manifest does not have the assertion.";
                report.findings.error(label, text);
            }
            continue;
        };
        if checks[number].is_some() {
            continue;
        }
        let hash = reference.get("hash").unwrap_or(&Value::Null);
        let bytes = manifest.assertions[number].bytes;
        let algorithm = manifest.algorithm(reference);
        checks[number] = Some(match compare(algorithm, hash, bytes, budget) {
            Match::Yes => {
                let findings = &mut report.findings;
                findings.add(Level::Passed, label, "The digest matches.");
                Check::Match
            }
            Match::No => {
                let text = "The digest does not match the assertion.";
                report.findings.error(label, text);
                Check::Failed
            }
            Match::NotChecked(text) => {
                report.unchecked_digest(label, text);
                Check::NotChecked
            }
        });
    }
    let checks = checks.into_iter().zip(&manifest.assertions);
    let checks = checks.map(|(check, assertion)| {
        check.unwrap_or_else(|| {
            let text = "The claim does not name the assertion.";
            report.findings.error(assertion.label, text);
            Check::Failed
        })
    });
    checks.collect()
}

fn check_asset(
    active: &Manifest<'_>,
    asset: Option<Asset<'_>>,
    budget: &mut Budget,
    report: &mut Report,
) -> Result<(), Failure> {
    let digests = active.assertions.iter().filter_map(|assertion| {
        let Content::Data(data) = &assertion.content else {
            return None;
        };
        let is_digest = assertion.label.starts_with("c2pa.hash.");
        is_digest.then_some((assertion, data))
    });
    let mut has_digest = false;
    for (assertion, data) in digests {
        has_digest = true;
        let Some(asset) = asset else {
            let text = "The manifest store is not in a file, so there is no file to check.";
            report.unchecked_digest(assertion.label, text);
            continue;
        };
        if !assertion.is("c2pa.hash.data") {
            let text = "The plugin does not check this type of file digest.";
            report.unchecked_digest(assertion.label, text);
            continue;
        }
        let algorithm = active.algorithm(data);
        check_data(asset, assertion.label, data, algorithm, budget, report)?;
    }
    if active.is_update {
        let text = "The active manifest is an update manifest. The digest of the file is in an earlier manifest, and the plugin did not check it.";
        report.unchecked_digest(active.label, text);
    } else if !has_digest {
        let text = "The manifest has no digest of the file.";
        report.findings.error(active.label, text);
    }
    Ok(())
}

fn merge(ranges: impl IntoIterator<Item = Range<u64>>, len: u64) -> Vec<Range<u64>> {
    const UNITS_PER_COMPARISON: u64 = 12;
    let ranges = ranges.into_iter();
    let ranges = ranges.map(|range| range.start.min(len)..range.end.min(len));
    let mut ranges: Vec<_> = ranges.filter(|range| !range.is_empty()).collect();
    sort_by(&mut ranges, UNITS_PER_COMPARISON, |a, b| {
        a.start.cmp(&b.start)
    });
    ranges.dedup_by(|next, last| {
        let is_joined = next.start <= last.end;
        if is_joined {
            last.end = last.end.max(next.end);
        }
        is_joined
    });
    ranges
}

fn total(ranges: &[Range<u64>]) -> u64 {
    ranges.iter().map(|range| range.end - range.start).sum()
}

/// Compares the digest `data` with the file. A person can change a byte that
/// the digest does not cover. So the digest must cover each byte that is not in
/// `places`.
fn check_data(
    Asset { file, places }: Asset<'_>,
    label: &str,
    data: &Value,
    algorithm: &str,
    budget: &mut Budget,
    report: &mut Report,
) -> Result<(), Failure> {
    let Some(excluded) = exclusions(data) else {
        report
            .findings
            .error(label, "The exclusions are not valid.");
        return Ok(());
    };
    budget.need(excluded.len() as u64 * UNITS_PER_RANGE)?;
    let excluded = merge(excluded, file.len());
    let all = excluded.iter().chain(places).cloned();
    let other = total(&merge(all, file.len())) - total(&merge(places.iter().cloned(), file.len()));
    if other > 0 {
        let bytes = if other == 1 { "byte" } else { "bytes" };
        let text =
            format!("The digest does not cover {other} {bytes} that are not the manifest store.");
        report.findings.error(label, text);
    }
    let Some(algorithm) = Algorithm::from_name(algorithm) else {
        let text = "The plugin does not know the algorithm of the digest.";
        report.unchecked_digest(label, text);
        return Ok(());
    };
    if !budget.take(algorithm, file.len() - total(&excluded)) {
        let text =
            "The file is above the limit of one run, so the plugin did not check its digest.";
        report.unchecked_digest(label, text);
        return Ok(());
    }
    let mut hasher = algorithm.hasher();
    let mut buffer = vec![0; MAX_READ];
    let mut offset = 0;
    let end = file.len()..file.len();
    for excluded in excluded.iter().chain([&end]) {
        while offset < excluded.start {
            let len = (excluded.start - offset).min(MAX_READ as u64);
            let part = buffer.get_mut(..len as usize).unwrap_or_default();
            file.read_exact_at(offset, part).map_err(read_failure)?;
            hasher.update(part);
            offset += len;
        }
        offset = excluded.end;
    }
    if data.get("hash").and_then(Value::as_bytes) == Some(&hasher.finish().0) {
        let text = "The digest matches the file.";
        report.findings.add(Level::Passed, label, text);
    } else {
        let text = "The digest does not match the file.";
        report.findings.error(label, text);
    }
    Ok(())
}

fn exclusions(data: &Value) -> Option<Vec<Range<u64>>> {
    let list = match data.get("exclusions") {
        None => &[],
        Some(Value::Array(list)) => list.as_slice(),
        Some(_) => return None,
    };
    let list = list.iter().map(|range| {
        let start = range.get("start")?.as_u64()?;
        let len = range.get("length")?.as_u64()?;
        Some(start..start.saturating_add(len))
    });
    list.collect()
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
    if signature.has_other_data {
        let text = "The signature message has data that C2PA does not permit.";
        findings.error(item, text);
    }
    let Some(signer) = signature.certificates.first() else {
        findings.error(item, "The signature has no certificate.");
        return;
    };
    if signature.time == TimeStamp::Several {
        let text = "The signature has more than one time stamp, so its time is not known.";
        findings.error(item, text);
    }
    if let TimeStamp::At(time) = &signature.time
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
