//! The removal of review manifests from an Office package.
//!
//! `weavon redact` must call [`strip_review_manifests`]. The check
//! `weavon redact --verify` must call [`review_manifest_stripped`].

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::custom_xml::PackagePart;
use crate::wire::{MANIFEST_NAMESPACE, MANIFEST_SCHEMA};
use crate::xml::{decode_bytes, decode_entities, split_name};
use weavon_base::Fuel;
use weavon_base::xml::{XmlEvent, XmlReader};

const CONTENT_TYPES: &str = "[content_types].xml";
const ITEM_KIND: &str = "customXml";
const PROPS_KIND: &str = "customXmlProps";

/// What [`strip_review_manifests`] changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StripReport {
    /// The names of the removed parts.
    pub removed: Vec<String>,
    /// The names of the parts that lost a reference to a removed part.
    pub edited: Vec<String>,
}

/// A package part that the removal cannot read. The package is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripError {
    part: String,
}

impl StripError {
    /// Returns the name of the part.
    pub fn part(&self) -> &str {
        &self.part
    }
}

impl fmt::Display for StripError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "The package part {} is not valid XML", self.part)
    }
}

impl std::error::Error for StripError {}

struct Relationship {
    /// The last segment of the type URI. The transitional and the strict form
    /// of Office Open XML differ only before it.
    kind: String,
    target: String,
    span: Range<usize>,
}

/// Removes each review manifest from a package.
///
/// The function removes the `customXml` item, its `itemProps` part, its
/// relationships part, each relationship to them and each content type
/// override for them. A part that names the manifest schema but is damaged is
/// also removed. A second call changes nothing.
///
/// # Errors
///
/// Returns an error when a relationships part or the content types part is
/// not valid XML. Then the package does not change.
pub fn strip_review_manifests(parts: &mut Vec<PackagePart>) -> Result<StripReport, StripError> {
    let items = manifest_parts(parts)?;
    let mut removed = items.clone();
    for item in &items {
        let rels_name = rels_name(item);
        match parts.iter().find(|part| key(&part.name) == rels_name) {
            Some(rels) => removed.extend(
                relationships(rels)?
                    .into_iter()
                    .filter(|relationship| relationship.kind == PROPS_KIND)
                    .map(|relationship| relationship.target),
            ),
            None => removed.extend(numbered_props(item)),
        }
        removed.push(rels_name);
    }
    if removed.is_empty() {
        return Ok(StripReport::default());
    }
    weavon_base::sort::sort_unstable(&mut removed);
    removed.dedup();

    let mut edits = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let name = key(&part.name);
        if removed.contains(&name) {
            continue;
        }
        let spans: Vec<Range<usize>> = if name.ends_with(".rels") {
            relationships(part)?
                .into_iter()
                .filter(|relationship| removed.contains(&relationship.target))
                .map(|relationship| relationship.span)
                .collect()
        } else if name == CONTENT_TYPES {
            overrides(part)?
                .into_iter()
                .filter(|(target, _)| removed.contains(target))
                .map(|(_, span)| span)
                .collect()
        } else {
            continue;
        };
        if !spans.is_empty() {
            edits.push((index, cut(&decoded(part)?, &spans)));
        }
    }

    let mut report = StripReport::default();
    for (index, text) in edits {
        parts[index].data = text.into_bytes();
        report.edited.push(parts[index].name.clone());
    }
    parts.retain(|part| {
        let is_removed = removed.contains(&key(&part.name));
        if is_removed {
            report.removed.push(part.name.clone());
        }
        !is_removed
    });
    Ok(report)
}

/// Returns `true` when no `customXml` part of the package holds a review
/// manifest. This is the value `review_manifest_stripped` of a redaction
/// receipt.
///
/// # Errors
///
/// Returns an error when a relationships part is not valid XML.
pub fn review_manifest_stripped(parts: &[PackagePart]) -> Result<bool, StripError> {
    manifest_parts(parts).map(|found| found.is_empty())
}

/// Returns the keys of the custom XML parts that name the manifest schema. A
/// custom XML part is in `customXml/`, or a custom XML relationship names it.
fn manifest_parts(parts: &[PackagePart]) -> Result<Vec<String>, StripError> {
    let mut targets: Vec<String> = Vec::new();
    for part in parts
        .iter()
        .filter(|part| key(&part.name).ends_with(".rels"))
    {
        targets.extend(
            relationships(part)?
                .into_iter()
                .filter(|relationship| [ITEM_KIND, PROPS_KIND].contains(&&*relationship.kind))
                .map(|relationship| relationship.target),
        );
    }
    weavon_base::sort::sort_unstable(&mut targets);
    targets.dedup();
    let mut found: Vec<String> = Vec::new();
    for part in parts {
        let name = key(&part.name);
        if !name.ends_with(".rels")
            && (name.starts_with("customxml/") || targets.binary_search(&name).is_ok())
            && names_manifest(&part.data)
        {
            found.push(name);
        }
    }
    weavon_base::sort::sort_unstable(&mut found);
    found.dedup();
    Ok(found)
}

fn names_manifest(data: &[u8]) -> bool {
    let text = decode_bytes(data).unwrap_or_else(|| String::from_utf8_lossy(data));
    let has_marker =
        |text: &str| text.contains(MANIFEST_NAMESPACE) || text.contains(MANIFEST_SCHEMA);
    has_marker(&text) || decode_entities(&text).is_some_and(|text| has_marker(&text))
}

/// Returns the form of a part name for a comparison. Part names have no
/// leading `/` in a ZIP entry and are not case-sensitive.
fn key(name: &str) -> String {
    name.trim_start_matches('/').to_ascii_lowercase()
}

fn split_path(name: &str) -> (&str, &str) {
    name.rsplit_once('/').unwrap_or(("", name))
}

fn rels_name(part: &str) -> String {
    match split_path(part) {
        ("", file) => format!("_rels/{file}.rels"),
        (folder, file) => format!("{folder}/_rels/{file}.rels"),
    }
}

fn numbered_props(item: &str) -> Option<String> {
    let (folder, file) = split_path(item);
    let number = file.strip_prefix("item")?;
    Some(format!("{folder}/itemprops{number}"))
}

/// Returns the text of a part. The XML declaration of a UTF-16 part names an
/// encoding that the UTF-8 output does not have, so the text has none.
fn decoded(part: &PackagePart) -> Result<String, StripError> {
    match decode_bytes(&part.data).ok_or_else(|| unreadable(part))? {
        Cow::Borrowed(text) => Ok(text.to_owned()),
        Cow::Owned(text) => Ok(match text.split_once("?>") {
            Some((declaration, rest)) if declaration.starts_with("<?xml") => rest.to_owned(),
            _ => text,
        }),
    }
}

fn unreadable(part: &PackagePart) -> StripError {
    StripError {
        part: part.name.clone(),
    }
}

fn find_tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (at, b) in text.bytes().enumerate() {
        match (quote, b) {
            (Some(open), b) if b == open => quote = None,
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(at + 1),
            _ => {}
        }
    }
    None
}

fn attr_value<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

type ElementSpan = (Vec<(String, String)>, Range<usize>);

/// Returns the attributes and the span of each empty element or start tag
/// with the local name `name`.
fn elements(part: &PackagePart, target: &str) -> Result<Vec<ElementSpan>, StripError> {
    let text = decoded(part)?;
    let base = text.as_ptr() as usize;
    let mut fuel = Fuel::new(
        text.len().saturating_mul(8).saturating_add(65_536),
        text.len().saturating_mul(32).saturating_add(65_536),
        32,
    );
    let mut reader = XmlReader::new(&text, &mut fuel);
    let mut out: Vec<ElementSpan> = Vec::new();
    let mut is_open = false;
    while let Some(event) = reader.read_event().map_err(|_| unreadable(part))? {
        match event {
            XmlEvent::Start {
                name,
                attributes,
                empty,
            } if split_name(name).1 == target => {
                let name_off = (name.as_ptr() as usize).saturating_sub(base);
                let tag_start = name_off.checked_sub(1).ok_or_else(|| unreadable(part))?;
                let tag_end = find_tag_end(&text[tag_start..])
                    .map(|len| tag_start + len)
                    .ok_or_else(|| unreadable(part))?;
                let attrs = attributes
                    .into_iter()
                    .map(|a| (a.name.to_owned(), a.value.into_owned()))
                    .collect();
                out.push((attrs, tag_start..tag_end));
                is_open = !empty;
            }
            XmlEvent::End(name) if is_open && split_name(name).1 == target => {
                let name_off = (name.as_ptr() as usize).saturating_sub(base);
                let close_end = text
                    .get(name_off..)
                    .and_then(|s| s.find('>'))
                    .map(|len| name_off + len + 1)
                    .ok_or_else(|| unreadable(part))?;
                if let Some((_, open)) = out.last_mut() {
                    open.end = close_end;
                }
                is_open = false;
            }
            _ => {}
        }
    }
    Ok(out)
}

fn relationships(part: &PackagePart) -> Result<Vec<Relationship>, StripError> {
    let name = key(&part.name);
    let (rels_folder, _) = split_path(&name);
    let folder = split_path(rels_folder).0;
    Ok(elements(part, "Relationship")?
        .into_iter()
        .filter(|(attributes, _)| {
            attr_value(attributes, "TargetMode").is_none_or(|mode| mode != "External")
        })
        .filter_map(|(attributes, span)| {
            let kind = attr_value(&attributes, "Type")?;
            let target = attr_value(&attributes, "Target")?.to_ascii_lowercase();
            Some(Relationship {
                kind: split_path(kind).1.to_owned(),
                target: resolve(folder, &target),
                span,
            })
        })
        .collect())
}

/// Resolves a relationship target against the folder of its source part.
fn resolve(folder: &str, target: &str) -> String {
    let mut segments: Vec<&str> = match target.starts_with('/') {
        true => Vec::new(),
        false => folder.split('/').collect(),
    };
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }
    segments.retain(|segment| !segment.is_empty());
    segments.join("/")
}

fn overrides(part: &PackagePart) -> Result<Vec<(String, Range<usize>)>, StripError> {
    Ok(elements(part, "Override")?
        .into_iter()
        .filter_map(|(attributes, span)| Some((key(attr_value(&attributes, "PartName")?), span)))
        .collect())
}

fn cut(text: &str, spans: &[Range<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for span in spans {
        out.push_str(&text[at..span.start]);
        at = span.end;
    }
    out.push_str(&text[at..]);
    out
}
