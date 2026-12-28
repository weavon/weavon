//! OFD documents (GB/T 33190-2016), the fixed-layout format of electronic
//! invoices and of official documents in China.

mod elements;
mod layout;
mod page;
mod tags;

use std::collections::BTreeMap;

use weavon_archive::xml::XmlElement;
use weavon_ast::{Meta, MetaValue, OrderedMap};
use weavon_plugin_kit::compare;
use weavon_plugin_kit::doc::{DocumentWriter, concat, copy, join, meta_text};
use weavon_plugin_kit::text::replace;
use weavon_plugin_kit::work::{Work, append, can_find_name, check_fuel, push, sort_by_name};
use weavon_plugin_kit::xml::{self, attr, child, children};
use weavon_plugin_kit::zip::{Archive, Entry, Limits};
use weavon_plugin_sdk::{Failure, Input, Output, fueled, proceed};

use crate::{
    Budget, Kept, MAX_ENTRIES, MAX_INPUT_BYTES, MAX_PAGES, MAX_STREAM_BYTES, MAX_TOTAL_BYTES,
};
use elements::Elements;
use page::{Drawing, Page};

const ROOT: &str = "OFD.xml";
const MAX_WARNINGS: usize = 64;
/// The measured fuel to scan one byte of white space. A byte of an XML file with
/// text uses approximately 130. This value is lower, so a file with text that
/// fits the default fuel also fits the budget.
const UNITS_PER_BYTE: u64 = 32;
/// The measured fuel to make a tree of one byte of small elements.
const UNITS_PER_TREE_BYTE: u64 = 250;
/// The measured fuel to put one entry of the archive in the index, and one byte
/// of its name.
const UNITS_PER_ENTRY: u64 = 1_800;
const UNITS_PER_NAME_BYTE: u64 = 30;
/// The measured fuel to find a file and to read it, without its bytes.
const UNITS_PER_FILE: u64 = 15_000;
/// The measured fuel to join one byte of a path and to find the path.
const UNITS_PER_PATH_BYTE: u64 = 260;
/// The measured fuel to write the warning of a path with no entry, and to
/// compare one byte of the path with a different warning.
const UNITS_PER_WARNING: u64 = 19_000;
const UNITS_PER_COMPARED_BYTE: u64 = 5;
/// The measured fuel to write one byte of a warning.
const UNITS_PER_WARNING_BYTE: u64 = 60;

const LIMITS: Limits = Limits {
    entries: MAX_ENTRIES,
    directory_bytes: 4 << 20,
    entry_bytes: MAX_STREAM_BYTES,
    inflated_bytes: MAX_TOTAL_BYTES,
    ratio: 1_000,
};

struct Package<'i> {
    archive: Archive<'i>,
    /// The names of the entries in lower case, in their order, with the index
    /// of each entry.
    names: Vec<(String, usize)>,
    warnings: Vec<String>,
}

impl<'i> Package<'i> {
    fn open(input: &'i Input) -> Result<Self, Failure> {
        let work = Work::of(input);
        let archive = Archive::open_with(input, LIMITS, &work)?;
        let entries = archive.entries();
        work.spend(entries.len(), UNITS_PER_ENTRY)?;
        let name_bytes = entries.iter().map(|entry| entry.name.len());
        work.spend(name_bytes.sum(), UNITS_PER_NAME_BYTE)?;
        let names = entries.iter().enumerate();
        let mut names: Vec<_> = names
            .map(|(index, entry)| (entry.name.to_ascii_lowercase(), index))
            .collect();
        sort_by_name(&mut names, |(name, _)| name);
        Ok(Package {
            archive,
            names,
            warnings: Vec::new(),
        })
    }

    /// The first entry with the name `path`, with no regard to ASCII case.
    fn find(&self, path: &str) -> Option<usize> {
        const UNITS_PER_BYTE: u64 = 30;
        if !proceed(path.len() as u64 * UNITS_PER_BYTE) {
            return None;
        }
        let mut path = copy(path);
        path.make_ascii_lowercase();
        let is_before =
            |name: &(String, usize)| compare(name.0.as_bytes(), path.as_bytes()).is_lt();
        let at = self.names.partition_point(is_before);
        let (name, index) = self.names.get(at)?;
        (*name == path).then_some(*index)
    }

    /// The path of the file `target` that the file `base` names. A path that
    /// starts with a slash starts at the root of the package.
    fn resolve(&self, base: &str, target: &str) -> Result<String, Failure> {
        let bytes = base.len() + target.len();
        self.work().spend(bytes, UNITS_PER_PATH_BYTE)?;
        let target = replace(target.trim(), "\\", "/");
        let folder = base.rsplit_once('/').map_or("", |(folder, _)| folder);
        let base = if target.starts_with('/') { "" } else { folder };
        let mut parts: Vec<&str> = Vec::new();
        for part in base.split('/').chain(target.split('/')) {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                _ => push(&mut parts, part)?,
            }
        }
        Ok(join(&parts, "/"))
    }

    fn work(&self) -> &Work {
        self.archive.work()
    }

    fn warn(&mut self, warning: impl Into<String>) {
        add_warning(&mut self.warnings, warning.into());
    }

    fn tree(&mut self, path: &str) -> Result<Option<xml::Document>, Failure> {
        let work = self.work().clone();
        self.part(path, |bytes| {
            work.spend(bytes.len(), UNITS_PER_TREE_BYTE)?;
            xml::parse(bytes, false)
        })
    }

    fn elements<T>(
        &mut self,
        path: &str,
        read: impl FnOnce(&mut Elements<'_>) -> Result<T, Failure>,
    ) -> Result<Option<T>, Failure> {
        let work = self.work().clone();
        self.part(path, |bytes| {
            read(&mut Elements::new(&xml::decode(bytes)?, &work))
        })
    }

    fn part<T>(
        &mut self,
        path: &str,
        read: impl FnOnce(&[u8]) -> Result<T, Failure>,
    ) -> Result<Option<T>, Failure> {
        // The fuel of the first block of a usual file, and of each byte.
        const UNITS_OF_FIRST_BLOCK: u64 = 120_000;
        const UNITS_PER_SMALL_BYTE: u64 = 30;
        let work = self.work().clone();
        work.spend(1, UNITS_PER_FILE)?;
        let Some(index) = self.find(path) else {
            work.spend(1, UNITS_PER_WARNING)?;
            let bytes = path.len() * self.warnings.len();
            work.spend(bytes, UNITS_PER_COMPARED_BYTE)?;
            self.warn(concat(&["The file ", path, " is missing."]));
            return Ok(None);
        };
        let entry = self.archive.entries().get(index);
        let size = entry.map_or(0, Entry::size);
        let is_compact = entry.is_some_and(Entry::is_compact);
        work.spend(1, size.saturating_mul(UNITS_PER_BYTE))?;
        let left = work.left();
        let bytes = self.archive.read(index, xml::MAX_XML_BYTES)?;
        if is_compact {
            let usual = UNITS_OF_FIRST_BLOCK + size * UNITS_PER_SMALL_BYTE;
            work.give_back(usual.min(left - work.left()));
        }
        match read(&bytes) {
            Ok(content) => Ok(Some(content)),
            Err(Failure::Malformed) => {
                self.warn(concat(&["The file ", path, " is not correct XML."]));
                Ok(None)
            }
            Err(failure) => Err(failure),
        }
    }
}

/// Adds `warning` to the first [`MAX_WARNINGS`] different warnings.
fn add_warning(warnings: &mut Vec<String>, warning: String) {
    const UNITS_PER_BYTE: u64 = 20;
    let bytes = (warnings.len() * warning.len()) as u64;
    if warnings.len() < MAX_WARNINGS
        && proceed(bytes * UNITS_PER_BYTE)
        && !warnings.contains(&warning)
    {
        warnings.push(warning);
    }
}

fn child_text(element: &XmlElement, local: &str) -> Option<String> {
    let text = xml::text(child(element, local)?);
    (!text.is_empty()).then_some(text)
}

struct PageEntry {
    id: u32,
    path: String,
}

pub(crate) fn write(input: &Input, output: &mut Output) -> Result<(), Failure> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(Failure::Limit);
    }
    let mut package = Package::open(input)?;
    let mut budget = Budget::new(package.work());
    if package.find(ROOT).is_none() {
        return Err(Failure::UnknownFormat);
    }
    let root = package.tree(ROOT)?.ok_or(Failure::Malformed)?;
    let root = root.root();
    if root.name.local != "OFD" {
        return Err(Failure::Malformed);
    }
    for name in ["Version", "DocType"] {
        if attr(root, name).is_none() {
            package.warn(format!("The element OFD has no attribute {name}."));
        }
    }
    let mut meta = Kept::new(Meta::default());
    let mut blocks = Kept::new(Vec::new());
    let mut bodies = children(root, "DocBody").peekable();
    if bodies.peek().is_none() {
        return Err(Failure::Malformed);
    }
    for body in bodies {
        check_fuel(0)?;
        match child(body, "DocInfo") {
            Some(info) => document_info(info, &mut meta, &mut package),
            None => package.warn("The element DocBody has no DocInfo."),
        }
        match child_text(body, "DocRoot") {
            Some(path) => {
                let path = package.resolve("", &path)?;
                document(&path, &mut package, &mut meta, &mut budget, &mut blocks)?;
            }
            None => package.warn("The element DocBody has no DocRoot."),
        }
    }
    if !package.warnings.is_empty() {
        let bytes: usize = package.warnings.iter().map(String::len).sum();
        check_fuel(bytes as u64 * UNITS_PER_WARNING_BYTE)?;
        let warnings = package.warnings.iter().filter_map(|text| meta_text(text));
        meta.insert("ofd-warnings", MetaValue::MetaList(warnings.collect()));
    }
    let mut doc = DocumentWriter::start(output, meta)?;
    doc.blocks(Kept::into_inner(blocks))?;
    doc.finish()
}

fn insert(meta: &mut Meta, field: &str, text: Option<String>) {
    if !meta.0.contains_key(field)
        && let Some(value) = text.and_then(|text| meta_text(&text))
    {
        meta.insert(field, value);
    }
}

fn document_info(info: &XmlElement, meta: &mut Meta, package: &mut Package<'_>) {
    const FIELDS: [(&str, &str); 6] = [
        ("Title", "title"),
        ("Author", "author"),
        ("Subject", "subject"),
        ("Abstract", "abstract"),
        ("CreationDate", "date"),
        ("DocID", "ofd-id"),
    ];
    for (name, field) in FIELDS {
        insert(meta, field, child_text(info, name));
    }
    if child_text(info, "DocID").is_none() {
        package.warn("The element DocInfo has no DocID.");
    }
    if let Some(keywords) = child(info, "Keywords") {
        let keywords: Vec<MetaValue> = children(keywords, "Keyword")
            .filter_map(|keyword| meta_text(&xml::text(keyword)))
            .collect();
        if !keywords.is_empty() {
            meta.insert("keywords", MetaValue::MetaList(keywords));
        }
    }
    let data = child(info, "CustomDatas");
    let data = data
        .into_iter()
        .flat_map(|data| children(data, "CustomData"));
    let data = data.filter_map(|data| Some((attr(data, "Name")?.trim(), xml::text(data))));
    insert_fields(meta, "ofd-data", data);
}

fn insert_fields<'a>(meta: &mut Meta, name: &str, fields: impl Iterator<Item = (&'a str, String)>) {
    let mut map: OrderedMap<MetaValue> = match meta.0.remove(name) {
        Some(MetaValue::MetaMap(map)) => map,
        _ => OrderedMap::new(),
    };
    for (field, text) in fields {
        if !can_find_name(field.len()) {
            break;
        }
        if let Some(value) = meta_text(&text)
            && !field.is_empty()
        {
            map.entry(copy(field).into()).or_insert(value);
        }
    }
    if !map.is_empty() {
        map.sort_keys();
        meta.insert(name, MetaValue::MetaMap(map));
    }
}

fn document(
    path: &str,
    package: &mut Package<'_>,
    meta: &mut Meta,
    budget: &mut Budget,
    blocks: &mut Vec<weavon_ast::Block>,
) -> Result<(), Failure> {
    let Some(document) = package.tree(path)? else {
        return Err(Failure::Malformed);
    };
    let document = document.root();
    let common = child(document, "CommonData");
    if common
        .and_then(|common| child(common, "PageArea"))
        .is_none()
    {
        package.warn("The document has no PageArea.");
    }
    let entry = |package: &Package<'_>, element: &XmlElement| {
        let id = elements::id(attr(element, "ID"));
        let Some((id, target)) = id.zip(attr(element, "BaseLoc")) else {
            return Ok(None);
        };
        let path = package.resolve(path, target)?;
        Ok(Some(PageEntry { id, path }))
    };
    let mut templates = BTreeMap::new();
    for template in common
        .into_iter()
        .flat_map(|common| children(common, "TemplatePage"))
    {
        let Some(template) = entry(package, template)? else {
            continue;
        };
        let drawing = package.elements(&template.path, |elements| {
            let mut drawing = Drawing::default();
            drawing.read(elements, budget)?;
            Ok(drawing)
        })?;
        if let Some(drawing) = drawing {
            templates.insert(template.id, drawing);
        }
    }
    let pages = child(document, "Pages");
    let pages: Vec<PageEntry> = pages
        .into_iter()
        .flat_map(|pages| children(pages, "Page"))
        .filter_map(|page| entry(package, page).transpose())
        .collect::<Result<_, _>>()?;
    if pages.is_empty() {
        package.warn("The document has no page.");
    }
    if pages.len() > MAX_PAGES {
        return Err(Failure::Limit);
    }
    let outline = child(document, "Outlines");
    let outline = outline.map(layout::Outline::read).unwrap_or_default();
    let mut tags = match child_text(document, "CustomTags") {
        Some(target) => tags::read(&package.resolve(path, &target)?, package, budget)?,
        None => Kept::default(),
    };
    for (number, entry) in (1..).zip(&pages) {
        let page = package.elements(&entry.path, |elements| {
            Page::read(elements, &templates, budget)
        })?;
        let Some(page) = page else {
            continue;
        };
        for warning in fueled(&page.warnings) {
            package.warn(format!("Page {number} {warning}"));
        }
        tags.find(entry.id, &page.drawings, budget)?;
        append(blocks, layout::blocks(page, &outline, budget)?)?;
    }
    for name in fueled(tags.missing()) {
        package.warn(concat(&[
            "The tag ",
            name,
            " names an object that is missing.",
        ]));
    }
    insert_fields(meta, "ofd-tags", tags.values());
    Ok(())
}
