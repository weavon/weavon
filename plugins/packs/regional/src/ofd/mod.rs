//! OFD documents (GB/T 33190-2016), the fixed-layout format of electronic
//! invoices and of official documents in China.

mod elements;
mod layout;
mod page;
mod tags;

use std::collections::BTreeMap;

use weavon_archive::xml::XmlElement;
use weavon_ast::{Meta, MetaValue, Text};
use weavon_plugin_kit::doc::{DocumentWriter, meta_text};
use weavon_plugin_kit::work::Work;
use weavon_plugin_kit::xml::{self, attr};
use weavon_plugin_kit::zip::{Archive, Entry, Limits};
use weavon_plugin_sdk::{Failure, Input, Output};

use crate::{Budget, MAX_ENTRIES, MAX_INPUT_BYTES, MAX_PAGES, MAX_STREAM_BYTES, MAX_TOTAL_BYTES};
use elements::Elements;
use page::{Drawing, Page};

const ROOT: &str = "OFD.xml";
const MAX_WARNINGS: usize = 64;
/// The measured fuel to decompress and to scan one byte is 41 for white space,
/// and at least 140 for an XML file with text. This value is lower, so a file
/// with text that fits the default fuel also fits the budget.
const UNITS_PER_BYTE: u64 = 32;
/// The measured fuel to make a tree of one byte of small elements.
const UNITS_PER_TREE_BYTE: u64 = 250;
/// The measured fuel to open one entry of the archive, to compare its name with
/// a path, and to write the warning of a path with no entry.
const UNITS_PER_ENTRY: u64 = 2_800;
const UNITS_PER_NAME: u64 = 30;
const UNITS_PER_WARNING: u64 = 19_000;

const LIMITS: Limits = Limits {
    entries: MAX_ENTRIES,
    directory_bytes: 4 << 20,
    entry_bytes: MAX_STREAM_BYTES,
    inflated_bytes: MAX_TOTAL_BYTES,
    ratio: 1_000,
};

struct Package<'i> {
    archive: Archive<'i>,
    warnings: Vec<String>,
}

impl Package<'_> {
    fn work(&self) -> &Work {
        self.archive.work()
    }

    fn warn(&mut self, warning: impl Into<String>) {
        let warning = warning.into();
        if self.warnings.len() < MAX_WARNINGS && !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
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
        let work = self.archive.work();
        work.spend(self.archive.entries().len(), UNITS_PER_NAME)?;
        let Some(index) = self.archive.find(path) else {
            work.spend(1, UNITS_PER_WARNING)?;
            self.warn(format!("The file {path} is missing."));
            return Ok(None);
        };
        let size = self.archive.entries().get(index).map_or(0, Entry::size);
        work.spend(size as usize, UNITS_PER_BYTE)?;
        let bytes = self.archive.read(index, xml::MAX_XML_BYTES)?;
        match read(&bytes) {
            Ok(content) => Ok(Some(content)),
            Err(Failure::Malformed) => {
                self.warn(format!("The file {path} is not correct XML."));
                Ok(None)
            }
            Err(failure) => Err(failure),
        }
    }
}

/// The path of the file `target` that the file `base` names. A path that
/// starts with a slash starts at the root of the package.
fn resolve(base: &str, target: &str) -> String {
    let target = target.trim().replace('\\', "/");
    let folder = base.rsplit_once('/').map_or("", |(folder, _)| folder);
    let base = if target.starts_with('/') { "" } else { folder };
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(target.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

fn child_text(element: &XmlElement, local: &str) -> Option<String> {
    let text = xml::text(element.child_local(local)?);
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
    let archive = Archive::open(input, LIMITS)?;
    let work = archive.work();
    work.spend(archive.entries().len(), UNITS_PER_ENTRY)?;
    let mut budget = Budget::new(work);
    if archive.find(ROOT).is_none() {
        return Err(Failure::UnknownFormat);
    }
    let mut package = Package {
        archive,
        warnings: Vec::new(),
    };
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
    let mut meta = Meta::default();
    let mut blocks = Vec::new();
    let mut bodies = root.children_local("DocBody").peekable();
    if bodies.peek().is_none() {
        return Err(Failure::Malformed);
    }
    for body in bodies {
        match body.child_local("DocInfo") {
            Some(info) => document_info(info, &mut meta, &mut package),
            None => package.warn("The element DocBody has no DocInfo."),
        }
        match child_text(body, "DocRoot") {
            Some(path) => {
                let path = resolve("", &path);
                document(&path, &mut package, &mut meta, &mut budget, &mut blocks)?;
            }
            None => package.warn("The element DocBody has no DocRoot."),
        }
    }
    if !package.warnings.is_empty() {
        let warnings = package.warnings.iter().filter_map(|text| meta_text(text));
        meta.insert("ofd-warnings", MetaValue::MetaList(warnings.collect()));
    }
    let mut doc = DocumentWriter::start(output, &meta)?;
    for block in &blocks {
        doc.block(block)?;
    }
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
    if let Some(keywords) = info.child_local("Keywords") {
        let keywords: Vec<MetaValue> = keywords
            .children_local("Keyword")
            .filter_map(|keyword| meta_text(&xml::text(keyword)))
            .collect();
        if !keywords.is_empty() {
            meta.insert("keywords", MetaValue::MetaList(keywords));
        }
    }
    let data = info.child_local("CustomDatas");
    let data = data
        .into_iter()
        .flat_map(|data| data.children_local("CustomData"));
    let data = data.filter_map(|data| Some((attr(data, "Name")?.trim(), xml::text(data))));
    insert_fields(meta, "ofd-data", data);
}

fn insert_fields<'a>(meta: &mut Meta, name: &str, fields: impl Iterator<Item = (&'a str, String)>) {
    let mut map: BTreeMap<Text, MetaValue> = match meta.0.remove(name) {
        Some(MetaValue::MetaMap(map)) => map,
        _ => BTreeMap::new(),
    };
    for (field, text) in fields {
        if let Some(value) = meta_text(&text)
            && !field.is_empty()
        {
            map.entry(field.into()).or_insert(value);
        }
    }
    if !map.is_empty() {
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
    let common = document.child_local("CommonData");
    if common
        .and_then(|common| common.child_local("PageArea"))
        .is_none()
    {
        package.warn("The document has no PageArea.");
    }
    let entry = |element: &XmlElement| {
        Some(PageEntry {
            id: elements::id(attr(element, "ID"))?,
            path: resolve(path, attr(element, "BaseLoc")?),
        })
    };
    let mut templates = BTreeMap::new();
    for template in common
        .into_iter()
        .flat_map(|common| common.children_local("TemplatePage"))
        .filter_map(entry)
    {
        let drawing = package.elements(&template.path, |elements| {
            let mut drawing = Drawing::default();
            drawing.read(elements, budget)?;
            Ok(drawing)
        })?;
        if let Some(drawing) = drawing {
            templates.insert(template.id, drawing);
        }
    }
    let pages = document.child_local("Pages");
    let pages: Vec<PageEntry> = pages
        .into_iter()
        .flat_map(|pages| pages.children_local("Page"))
        .filter_map(entry)
        .collect();
    if pages.is_empty() {
        package.warn("The document has no page.");
    }
    if pages.len() > MAX_PAGES {
        return Err(Failure::Limit);
    }
    let outline = document.child_local("Outlines");
    let outline = outline.map(layout::Outline::read).unwrap_or_default();
    let mut tags = match child_text(document, "CustomTags") {
        Some(target) => tags::read(&resolve(path, &target), package, budget)?,
        None => tags::Tags::default(),
    };
    for (number, entry) in (1..).zip(&pages) {
        let page = package.elements(&entry.path, |elements| {
            Page::read(elements, &templates, budget)
        })?;
        let Some(page) = page else {
            continue;
        };
        for warning in &page.warnings {
            package.warn(format!("Page {number} {warning}"));
        }
        tags.find(entry.id, &page.drawings, budget)?;
        blocks.extend(layout::blocks(page, &outline, budget)?);
    }
    for name in tags.missing() {
        package.warn(format!("The tag {name} names an object that is missing."));
    }
    insert_fields(meta, "ofd-tags", tags.values());
    Ok(())
}
