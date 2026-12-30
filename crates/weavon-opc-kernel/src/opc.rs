//! Office packages by the Open Packaging Conventions. A path has the spelling of the
//! ZIP entry, without a leading slash.
//!
//! A package borrows its source and keeps only the changed parts in memory. An edit
//! changes the package after all its checks pass, or not at all.

use crate::{
    Error, Fuel, Result, Session, Sink, Source, charge_sort, join, string, utf8,
    xml_ns::{Element, Kind, XmlDoc, ncname},
    zip::{self, Index, cmp},
};
use alloc::{borrow::Cow, string::String, vec::Vec};
use core::cmp::Ordering;
use weavon_base::{BoundedBuf, BoundedVec, xml::XmlWriter};

mod mutation;
mod view;
pub use mutation::RemovedRelationship;
use view::{Change, View};
pub use view::{Entry, Part, PartBytes};

const TYPES: &str = "[Content_Types].xml";
const XML_EXTENSION: &str = "xml";
const CT_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const REL_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// A valid part name. Two names are equal when they differ only in the case of
/// ASCII letters or in the percent encoding of other characters.
#[derive(Debug)]
pub struct PartName(String);
impl PartName {
    /// Checks and copies a name.
    pub fn new(name: &str, fuel: &mut Fuel) -> Result<Self> {
        fuel.step(name.len())?;
        check_part(name)?;
        Ok(Self(join(&[name], fuel)?))
    }
    /// Returns the name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Resolves an internal target from the part `source`, or from the package root.
    pub fn resolve(source: Option<&str>, target: &str, fuel: &mut Fuel) -> Result<Self> {
        let source = source.unwrap_or("");
        fuel.step(source.len())?;
        fuel.step(target.len())?;
        if !source.is_empty() {
            check_part(source)?;
        }
        let path = target.split_once('#').map_or(target, |p| p.0);
        if path.is_empty() && target.starts_with('#') {
            return Self::new(source, fuel);
        }
        if path.ends_with('/')
            || path.is_empty()
            || matches!(path.rsplit('/').next(), Some("." | ".."))
        {
            return Err(Error::PartName);
        }
        let mut segments = BoundedVec::new();
        if !path.starts_with('/')
            && let Some((parent, _)) = source.rsplit_once('/')
        {
            for s in parent.split('/') {
                segments.push(s, fuel)?;
            }
        }
        for s in path.strip_prefix('/').unwrap_or(path).split('/') {
            match s {
                "" => return Err(Error::PartName),
                "." => {}
                ".." => {
                    segments.pop().ok_or(Error::PartName)?;
                }
                _ => {
                    check_part(s)?;
                    segments.push(s, fuel)?;
                }
            }
        }
        let mut buf = BoundedBuf::new();
        for s in segments.iter() {
            if !buf.is_empty() {
                buf.push(b'/', fuel)?;
            }
            for b in zip::normalized(s) {
                buf.push(b, fuel)?;
            }
        }
        let name = string(buf.into_vec())?;
        check_part(&name)?;
        Ok(Self(name))
    }
}
impl PartialEq for PartName {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for PartName {}
impl Ord for PartName {
    fn cmp(&self, other: &Self) -> Ordering {
        cmp(&self.0, &other.0)
    }
}
impl PartialOrd for PartName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub(crate) fn check_part(name: &str) -> Result<()> {
    zip::validate_name(name)?;
    if name.ends_with('/') || name.contains(['[', ']', ' ']) || name.eq_ignore_ascii_case(TYPES) {
        return Err(Error::PartName);
    }
    Ok(())
}
fn physical(name: &str) -> bool {
    name.ends_with('/')
        || name == TYPES
        || name
            .strip_prefix("[trash]/")
            .and_then(|n| n.strip_suffix(".dat"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn elements<'a, 'd>(
    doc: &'d XmlDoc<'a>,
    ns: &str,
    root: &str,
    err: Error,
) -> Result<impl Iterator<Item = &'d Element<'a>>> {
    let top = doc.node(doc.root()).and_then(|n| n.element()).ok_or(err)?;
    if !top.is(ns, root)
        || top
            .attributes
            .iter()
            .any(|a| a.expanded.namespace.is_empty())
    {
        return Err(err);
    }
    for n in doc.nodes() {
        match &n.kind {
            Kind::Element(e)
                if n.id != doc.root()
                    && (n.parent != Some(doc.root()) || e.expanded.namespace != ns) =>
            {
                return Err(err);
            }
            Kind::Text(s) | Kind::Cdata(s) if !s.trim().is_empty() => return Err(err),
            _ => {}
        }
    }
    Ok(doc.children(doc.root()).filter_map(|n| n.element()))
}
fn mime(s: &str) -> bool {
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
    };
    s.split_once('/')
        .is_some_and(|(ty, sub)| token(ty) && token(sub))
}
type Rules = Vec<(String, String)>;

/// The content types of `[Content_Types].xml`.
#[derive(Debug, Default)]
pub struct ContentTypes {
    defaults: Rules,
    overrides: Rules,
}
fn lookup<'a>(rules: &'a Rules, key: &str) -> Option<&'a str> {
    let i = rules.binary_search_by(|(k, _)| cmp(k, key)).ok()?;
    Some(&rules[i].1)
}
impl ContentTypes {
    /// Reads the XML of `[Content_Types].xml`.
    pub fn parse(bytes: &[u8], fuel: &mut Fuel) -> Result<Self> {
        let text = xml_text(bytes, fuel)?;
        let doc = XmlDoc::parse(text.as_bytes(), fuel)?;
        let mut defaults = BoundedVec::new();
        let mut overrides = BoundedVec::new();
        for e in elements(&doc, CT_NS, "Types", Error::ContentTypes)? {
            let ty = e
                .attr("", "ContentType")
                .filter(|s| mime(s))
                .ok_or(Error::ContentTypes)?;
            let (set, key) = match e.expanded.local {
                "Default" => {
                    let ext = e
                        .attr("", "Extension")
                        .filter(|s| !s.is_empty() && !s.contains(['.', '/', '\\', ' ', '#', '?']))
                        .ok_or(Error::ContentTypes)?;
                    (&mut defaults, ext)
                }
                "Override" => {
                    let path = e
                        .attr("", "PartName")
                        .and_then(|v| v.strip_prefix('/'))
                        .ok_or(Error::ContentTypes)?;
                    check_part(path)?;
                    (&mut overrides, path)
                }
                _ => return Err(Error::ContentTypes),
            };
            if e.attributes
                .iter()
                .filter(|a| a.expanded.namespace.is_empty())
                .count()
                != 2
            {
                return Err(Error::ContentTypes);
            }
            set.push((join(&[key], fuel)?, join(&[ty], fuel)?), fuel)?;
        }
        for rules in [&mut defaults, &mut overrides] {
            charge_sort(rules.len(), bytes.len(), fuel)?;
            weavon_base::sort::sort_unstable_by(rules, |a, b| cmp(&a.0, &b.0));
            if rules.windows(2).any(|p| cmp(&p[0].0, &p[1].0).is_eq()) {
                return Err(Error::ContentTypes);
            }
        }
        Ok(Self {
            defaults: defaults.into_vec(),
            overrides: overrides.into_vec(),
        })
    }
    /// Returns the type of a part from its override, or from its extension.
    pub fn content_type(&self, name: &str) -> Option<&str> {
        lookup(&self.overrides, name).or_else(|| self.default_for(name))
    }
    fn default_for(&self, name: &str) -> Option<&str> {
        lookup(&self.defaults, name.rsplit('/').next()?.rsplit_once('.')?.1)
    }
    /// Returns each extension and its type, in the order of the extensions.
    pub fn defaults(&self) -> &[(String, String)] {
        &self.defaults
    }
    /// Returns each part name with a type of its own, in the order of the names.
    pub fn overrides(&self) -> &[(String, String)] {
        &self.overrides
    }
}

/// A link from a part or from the package.
#[derive(Debug)]
pub struct Relationship {
    /// The ID, which is unique for the source.
    pub id: String,
    /// The URI of the relationship type.
    pub relationship_type: String,
    /// The target in its original spelling.
    pub target: String,
    /// The part that the target names.
    pub resolved: Target,
}
/// The target of a [`Relationship`].
#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    /// A part of the package.
    Internal(PartName),
    /// A resource outside of the package. Nothing opens it.
    External,
    /// A part that is not in the package, or the placeholder `NULL` of Word.
    /// [`Relationship::target`] has the original text.
    Missing,
}
/// The relationships of one source.
#[derive(Debug)]
pub struct Relationships {
    source: Option<PartName>,
    path: String,
    links: Vec<Relationship>,
    highest: String,
}

fn rel_source(path: &str, fuel: &mut Fuel) -> Result<Option<PartName>> {
    if path.eq_ignore_ascii_case("_rels/.rels") {
        return Ok(None);
    }
    let (dir, leaf) = path.rsplit_once('/').ok_or(Error::Relationship)?;
    let (parent, folder) = dir
        .rsplit_once('/')
        .map_or(("", dir), |(p, n)| (&dir[..=p.len()], n));
    if !folder.eq_ignore_ascii_case("_rels") || leaf.len() <= 5 || !rels(path) {
        return Err(Error::Relationship);
    }
    let name = join(&[parent, &leaf[..leaf.len() - 5]], fuel)?;
    check_part(&name)?;
    if rels(&name) {
        return Err(Error::Relationship);
    }
    Ok(Some(PartName(name)))
}
fn rels(name: &str) -> bool {
    name.as_bytes()
        .last_chunk::<5>()
        .is_some_and(|s| s.eq_ignore_ascii_case(b".rels"))
}
fn uri(s: &str) -> bool {
    s.split_once(':').is_some_and(|(scheme, id)| {
        !id.is_empty()
            && scheme
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    }) && !s.chars().any(char::is_whitespace)
}
impl Relationships {
    /// Returns the source part, or `None` for the package.
    pub fn source(&self) -> Option<&str> {
        self.source.as_ref().map(PartName::as_str)
    }
    /// Returns the path of the relationship part.
    pub fn path(&self) -> &str {
        &self.path
    }
    /// Returns the relationships in the order of their IDs.
    pub fn links(&self) -> &[Relationship] {
        &self.links
    }
    /// Returns the relationship with the ID `id`.
    pub fn get(&self, id: &str) -> Option<&Relationship> {
        self.links
            .binary_search_by(|link| link.id.as_str().cmp(id))
            .ok()
            .map(|i| &self.links[i])
    }
    /// Reads the XML of the relationship part at `path`. It does not know which parts
    /// are in the package, so no internal target is [`Target::Missing`], except `NULL`.
    pub fn parse(path: &str, bytes: &[u8], fuel: &mut Fuel) -> Result<Self> {
        let source = rel_source(path, fuel)?;
        let text = xml_text(bytes, fuel)?;
        let doc = XmlDoc::parse(text.as_bytes(), fuel)?;
        let mut links = BoundedVec::new();
        for e in elements(&doc, REL_NS, "Relationships", Error::Relationship)? {
            if e.expanded.local != "Relationship"
                || e.attributes.iter().any(|a| {
                    a.expanded.namespace.is_empty()
                        && !matches!(a.expanded.local, "Id" | "Type" | "Target" | "TargetMode")
                })
            {
                return Err(Error::Relationship);
            }
            let id = e
                .attr("", "Id")
                .filter(|s| ncname(s))
                .ok_or(Error::Relationship)?;
            let typ = e
                .attr("", "Type")
                .filter(|s| uri(s))
                .ok_or(Error::Relationship)?;
            let target = e
                .attr("", "Target")
                .filter(|v| !v.is_empty())
                .ok_or(Error::Relationship)?;
            let resolved = match e.attr("", "TargetMode") {
                None | Some("Internal") if target == "NULL" => Target::Missing,
                None | Some("Internal") => Target::Internal(PartName::resolve(
                    source.as_ref().map(PartName::as_str),
                    target,
                    fuel,
                )?),
                Some("External") => Target::External,
                _ => return Err(Error::Relationship),
            };
            links.push(
                Relationship {
                    id: join(&[id], fuel)?,
                    relationship_type: join(&[typ], fuel)?,
                    target: join(&[target], fuel)?,
                    resolved,
                },
                fuel,
            )?;
        }
        charge_sort(links.len(), bytes.len(), fuel)?;
        weavon_base::sort::sort_unstable_by(&mut links, |a, b| a.id.cmp(&b.id));
        if links.windows(2).any(|p| p[0].id == p[1].id) {
            return Err(Error::DuplicateId);
        }
        let highest = links
            .iter()
            .filter_map(|r| number(&r.id))
            .max_by_key(|s| (s.len(), *s))
            .unwrap_or("");
        Ok(Self {
            highest: join(&[highest], fuel)?,
            path: join(&[path], fuel)?,
            source,
            links: links.into_vec(),
        })
    }
}

/// An Office package.
///
/// It has the checked directory of the source, the parsed metadata, and the changed
/// parts. It reads an unchanged part from the source each time.
#[derive(Debug, Default)]
pub struct Package<'src> {
    index: Option<Index<'src>>,
    changes: Vec<Change>,
    types: ContentTypes,
    relationships: Vec<Relationships>,
    reserved_counters: Vec<(String, String)>,
}

impl<'src> Package<'src> {
    /// Returns a package with no part and no source.
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a package and checks all of it.
    ///
    /// It decodes each entry once and checks the CRC-32. It also checks the content
    /// types, the relationships and the names in each XML part. It drops the content
    /// of each part before it reads the next one.
    pub fn open(source: impl Into<Source<'src>>, s: &mut Session<'_>) -> Result<Self> {
        metadata(Index::open(source, s)?, s)
    }

    fn view(&self) -> View<'_> {
        View {
            index: self.index.as_ref(),
            changes: &self.changes,
            staged: &[],
        }
    }

    /// Returns each entry in the order of the names, with the directories and
    /// `[Content_Types].xml`.
    pub fn entries(&self) -> impl Iterator<Item = Entry<'_>> {
        self.view().entries()
    }

    /// Returns each part in the order of the names, with the relationship parts.
    pub fn parts(&self) -> impl Iterator<Item = Part<'_>> {
        self.entries().filter_map(|entry| self.as_part(entry))
    }

    fn as_part<'a>(&'a self, entry: Entry<'a>) -> Option<Part<'a>> {
        if physical(entry.name()) {
            return None;
        }
        Some(Part {
            entry,
            content_type: self.types.content_type(entry.name())?,
        })
    }

    /// Returns the part `name`.
    pub fn part(&self, name: &str) -> Option<Part<'_>> {
        self.as_part(self.view().find(name)?)
    }

    /// Returns the content types.
    pub fn content_types(&self) -> &ContentTypes {
        &self.types
    }

    /// Returns the relationships of each source, in the order of the paths of the
    /// relationship parts.
    pub fn all_relationships(&self) -> &[Relationships] {
        &self.relationships
    }

    /// Returns the relationships of a part, or of the package for `None`.
    pub fn relationships(&self, source: Option<&str>) -> Option<&Relationships> {
        self.relationships
            .iter()
            .find(|r| same_source(r.source(), source))
    }
}
fn same_source(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => cmp(a, b).is_eq(),
        (None, None) => true,
        _ => false,
    }
}

fn xml_text<'a>(bytes: &'a [u8], fuel: &mut Fuel) -> Result<Cow<'a, str>> {
    fuel.step(bytes.len())?;
    let decode: fn([u8; 2]) -> u16 = match bytes {
        [0xff, 0xfe, ..] => u16::from_le_bytes,
        [0xfe, 0xff, ..] => u16::from_be_bytes,
        _ => return Ok(Cow::Borrowed(utf8(bytes)?)),
    };
    let (pairs, tail) = bytes[2..].as_chunks::<2>();
    if !tail.is_empty() {
        return Err(Error::InvalidUtf8);
    }
    let mut out = BoundedBuf::new();
    for c in char::decode_utf16(pairs.iter().copied().map(decode)) {
        out.extend_from_slice(
            c.map_err(|_| Error::InvalidUtf8)?
                .encode_utf8(&mut [0; 4])
                .as_bytes(),
            fuel,
        )?;
    }
    let mut text = string(out.into_vec())?;
    if text.starts_with("<?xml")
        && let Some((decl, _)) = text.split_once("?>")
        && let Some(at) = decl.find("encoding")
    {
        let value = decl[at + 8..]
            .trim_start()
            .strip_prefix('=')
            .ok_or(Error::InvalidUtf8)?
            .trim_start();
        let quote = value
            .chars()
            .next()
            .filter(|q| matches!(q, '\'' | '"'))
            .ok_or(Error::InvalidUtf8)?;
        let enc = value[1..].split_once(quote).ok_or(Error::InvalidUtf8)?.0;
        let expected = if bytes[0] == 255 {
            "UTF-16LE"
        } else {
            "UTF-16BE"
        };
        if !enc.eq_ignore_ascii_case("UTF-16") && !enc.eq_ignore_ascii_case(expected) {
            return Err(Error::InvalidUtf8);
        }
        let start = decl.len() - value.len() + 1;
        text.replace_range(start..start + enc.len(), "UTF-8");
    }
    Ok(Cow::Owned(text))
}

fn xml_directory(name: &str) -> Option<&str> {
    let (dir, leaf) = name.split_once('/')?;
    leaf.rsplit_once('.')?
        .1
        .eq_ignore_ascii_case(XML_EXTENSION)
        .then_some(dir)
}

pub(crate) fn is_xml(name: &str, ty: &str) -> bool {
    ty.as_bytes()
        .last_chunk::<4>()
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b"+xml"))
        || ty.eq_ignore_ascii_case("application/xml")
        || ty.eq_ignore_ascii_case("text/xml")
        || xml_directory(name).is_some_and(|dir| {
            ["word", "xl", "ppt"]
                .iter()
                .any(|root| dir.eq_ignore_ascii_case(root))
        })
}

fn checked_type<'a>(
    view: View<'_>,
    types: &'a ContentTypes,
    name: &str,
    fuel: &mut Fuel,
) -> Result<&'a str> {
    fuel.step(name.len())?;
    check_part(name)?;
    for (slash, _) in name.match_indices('/') {
        charge_sort(view.len(), slash, fuel)?;
        if view.find(&name[..slash]).is_some() {
            return Err(Error::PartName);
        }
    }
    let ty = types.content_type(name).ok_or(Error::ContentTypes)?;
    if rels(name) != ty.eq_ignore_ascii_case(REL_TYPE) {
        return Err(Error::ContentTypes);
    }
    Ok(ty)
}

fn metadata<'src>(index: Index<'src>, s: &mut Session<'_>) -> Result<Package<'src>> {
    let view = View {
        index: Some(&index),
        changes: &[],
        staged: &[],
    };
    let mut content = BoundedBuf::new();
    let manifest = index
        .member(TYPES)
        .filter(|m| m.name() == TYPES)
        .ok_or(Error::ContentTypes)?;
    let types = ContentTypes::parse(manifest.read_into(&mut content, s)?, &mut s.fuel)?;
    let mut relationships = BoundedVec::new();
    let mut references = BoundedVec::new();
    for member in index.sorted() {
        let name = member.name();
        if name == TYPES {
            continue;
        }
        let kind = if physical(name) {
            None
        } else {
            Some(checked_type(view, &types, name, &mut s.fuel)?)
        };
        let is_xml = kind.is_some_and(|ty| is_xml(name, ty));
        if !is_xml && !rels(name) || kind.is_none() {
            member.verify(s)?;
            continue;
        }
        let bytes = member.read_into(&mut content, s)?;
        let fuel = &mut s.fuel;
        if rels(name) {
            relationships.push(Relationships::parse(name, bytes, fuel)?, fuel)?;
        } else if let Some(digits) = input_xml(name, highest_reference(bytes, fuel))?.flatten() {
            references.push((name, digits), fuel)?;
        }
    }
    let fuel = &mut s.fuel;
    for set in relationships.iter_mut() {
        check_links(view, set, fuel)?;
    }
    let mut reserved = BoundedVec::new();
    for (name, digits) in references.into_vec() {
        let path = mutation::rel_path(Some(name), fuel)?;
        charge_sort(relationships.len(), path.len(), fuel)?;
        if let Ok(i) = relationships.binary_search_by(|set| cmp(set.path(), &path)) {
            let highest = &mut relationships[i].highest;
            if (digits.len(), &digits) > (highest.len(), &*highest) {
                *highest = digits;
            }
        } else {
            reserved.push((path, digits), fuel)?;
        }
    }
    Ok(Package {
        types,
        relationships: relationships.into_vec(),
        reserved_counters: reserved.into_vec(),
        changes: Vec::new(),
        index: Some(index),
    })
}

fn highest_reference(bytes: &[u8], fuel: &mut Fuel) -> Result<Option<String>> {
    let text = xml_text(bytes, fuel)?;
    let mut highest = Cow::Borrowed("");
    crate::xml_ns::visit_tags(&text, fuel, |tag| {
        for attr in tag.attributes {
            if let Some(digits) = number(&attr.value)
                && number(&highest).is_none_or(|old| (digits.len(), digits) > (old.len(), old))
            {
                highest = attr.value;
            }
        }
        Ok(())
    })?;
    number(&highest)
        .map(|digits| join(&[digits], fuel))
        .transpose()
}

pub(crate) fn input_xml<T>(name: &str, parsed: Result<T>) -> Result<Option<T>> {
    if let Err(Error::Xml(_) | Error::InvalidUtf8 | Error::Namespace | Error::DuplicateAttribute) =
        parsed
        && let Some(dir) = xml_directory(name)
        && (dir.eq_ignore_ascii_case("customXml") || dir.eq_ignore_ascii_case("docProps"))
    {
        return Ok(None);
    }
    parsed.map(Some)
}

fn number(id: &str) -> Option<&str> {
    let digits = id.strip_prefix("rId")?.trim_start_matches('0');
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

fn check_links(view: View<'_>, set: &mut Relationships, fuel: &mut Fuel) -> Result<()> {
    let mut present = |s: &str| -> Result<bool> {
        charge_sort(view.len(), s.len(), fuel)?;
        let Some(entry) = view.find(s) else {
            return Ok(false);
        };
        if physical(entry.name()) || rels(s) {
            return Err(Error::Relationship);
        }
        Ok(true)
    };
    if let Some(source) = set.source()
        && !present(source)?
    {
        return Err(Error::Dangling);
    }
    for link in &mut set.links {
        if let Target::Internal(name) = &link.resolved
            && !present(name.as_str())?
        {
            link.resolved = Target::Missing;
        }
    }
    Ok(())
}
