use std::collections::{HashMap, HashSet};
use weavon_core::shared::IntoText;

use weavon_ast::SortCold as _;

use crate::CrateResult as Result;
use weavon_archive::gather::{Gather as _, Keep as _, Put as _, one};
use weavon_archive::media::{image_size_and_mime, mime_from_extension};
use weavon_archive::xml::{XmlElement, XmlOptions, XmlParseError};
use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, OrderedMap, Pandoc, Target, Text};
use weavon_core::{
    BinaryReader, Context, Error, Extension, MediaItem, Reader, ReaderOptions, Sources,
};

use crate::book_xml::BookXml;
use crate::{path, tree, xhtml};

const CONTAINER: &str = "META-INF/container.xml";
const CONTAINER_NS: &str = "urn:oasis:names:tc:opendocument:xmlns:container";
const DC: &str = "http://purl.org/dc/elements/1.1/";

pub(crate) struct EpubReader;

impl BinaryReader for EpubReader {
    fn read(
        &self,
        bytes: &[u8],
        options: &ReaderOptions,
        context: &mut Context,
    ) -> weavon_core::Result<Pandoc> {
        read(bytes, options, context).map_err(Into::into)
    }
}

#[derive(Default)]
pub(crate) struct Item<'a> {
    pub id: &'a str,
    pub href: &'a str,
    pub mime: &'a str,
    pub properties: &'a str,
}

pub(crate) fn archive_error(error: impl std::fmt::Display) -> Error {
    crate::parse_err_fmt(format_args!("Couldn't extract ePub file: {error}"))
}

fn entry(archive: &mut Archive<'_>, name: &str) -> Result<Vec<u8>> {
    (archive
        .read(name)
        .map_err(archive_error)?
        .ok_or_else(|| missing(name)))
    .map_err(Into::into)
}

fn missing(name: &str) -> Error {
    crate::parse_err_fmt(format_args!("No entry on path: {name}"))
}

fn utf8(bytes: Vec<u8>) -> Result<String> {
    let mut text = String::from_utf8(bytes).map_err(|err| {
        let byte = err
            .as_bytes()
            .get(err.utf8_error().valid_up_to())
            .copied()
            .unwrap_or(0);
        let mut msg = String::from("Cannot decode byte '\\x");
        weavon_data::push_hex(&mut msg, u64::from(byte), 2, false);
        msg.push_str("': Data.Text.Internal.Encoding: Invalid UTF-8 stream");
        Error::Fatal(weavon_core::shared::text_owned(msg))
    })?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

fn document(bytes: Vec<u8>, name: &str, xml: &mut BookXml) -> Result<XmlElement> {
    xml.parse(&utf8(bytes)?, XmlOptions::default())
        .map_err(|error| xml_error(&error, name).into())
}

pub(crate) fn xml_error(error: &XmlParseError, name: &str) -> Error {
    error.native_refusal("EPUB").unwrap_or_else(|| Error::Xml {
        file: weavon_core::shared::text_owned(weavon_data::concat3("'", name, "'")),
        message: error.format_pandoc(),
    })
}

pub(crate) struct Package<'a> {
    pub archive: Archive<'a>,
    pub xml: BookXml,
    pub path: String,
    pub root: XmlElement,
}

impl<'a> Package<'a> {
    #[inline(never)]
    pub(crate) fn open(bytes: &'a [u8], context: &Context, max_depth: usize) -> Result<Self> {
        let mode = context.compat_mode();
        let mut archive =
            Archive::open_in_mode(bytes, ArchiveLimits::from_limits(&context.limits), mode)
                .map_err(|err| {
                    err.native_refusal("EPUB", mode)
                        .unwrap_or_else(|| archive_error(err))
                })?;
        let mut xml = BookXml::new(context, max_depth);
        let container = document(entry(&mut archive, CONTAINER)?, CONTAINER, &mut xml)?;
        let rootfile = container
            .child(CONTAINER_NS, "rootfiles")
            .and_then(|files| files.child(CONTAINER_NS, "rootfile"))
            .ok_or_else(|| {
                Error::Parse(weavon_core::shared::text_owned(weavon_data::concat3(
                    "Unable to find element: QName {qName = \"rootfile\", qURI = Just \"",
                    CONTAINER_NS,
                    "\", qPrefix = Nothing}",
                )))
            })?;
        let opf = rootfile.attr_unqualified("full-path").unwrap_or_default();
        let opf = path::resolve("", opf).ok_or_else(|| missing(opf))?;
        let root = document(entry(&mut archive, &opf)?, &opf, &mut xml)?;
        Ok(Self {
            archive,
            xml,
            path: opf,
            root,
        })
    }
}

pub(crate) fn manifest(package: &XmlElement) -> Vec<Item<'_>> {
    package
        .child_local("manifest")
        .into_iter()
        .flat_map(|manifest| manifest.children_local("item"))
        .map(|item| Item {
            id: item.attr_unqualified("id").unwrap_or_default(),
            href: item.attr_unqualified("href").unwrap_or_default(),
            mime: item.attr_unqualified("media-type").unwrap_or_default(),
            properties: item.attr_unqualified("properties").unwrap_or_default(),
        })
        .gather()
}

fn read(bytes: &[u8], options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let Package {
        mut archive,
        mut xml,
        path: opf,
        root: package,
    } = Package::open(bytes, context, tree::STACK_DEPTH)?;
    let dir = path::parent(&opf);
    let metadata = package.child_local("metadata");
    let items = manifest(&package);
    let mut by_id: Vec<(&str, &Item)> = items.iter().map(|item| (item.id, item)).gather();
    by_id.sort_cold_by_key(|&(id, _)| id);
    let spine: Vec<_> = package
        .child_local("spine")
        .into_iter()
        .flat_map(|spine| spine.children_local("itemref"))
        .filter_map(|item| {
            let idref = item.attr_unqualified("idref")?;
            let idx = by_id.binary_search_by_key(&idref, |&(id, _)| id).ok()?;
            Some((by_id[idx].1, item))
        })
        .gather();
    let native = context.compat_mode().is_native();
    let chapter_ids = native.then(|| native_chapter_ids(dir, &spine));
    let basenames: Vec<_> = spine
        .iter()
        .filter(|(_, itemref)| is_linear(itemref))
        .map(|(item, _)| path::basename(item.href).replace(' ', "%20"))
        .gather();
    let mut media = Media {
        archive: &mut archive,
        dir,
        mime: items
            .iter()
            .filter(|item| !item.mime.is_empty())
            .map(|item| (path::decode(item.href), item.mime))
            .gather(),
        loaded: Vec::new(),
    };
    let mut blocks = Vec::new();
    if let Some(cover) = cover(&items, metadata) {
        let resolved = media.load(cover.href, context)?;
        blocks.put(Block::Para(one(Inline::image(
            Attr::default(),
            Vec::new(),
            Target::new(resolved, ""),
        ))));
    }
    let Some(Reader::Text(html)) = weavon_html_reader::reader("html") else {
        return Err(crate::BoxError::from(crate::app_err(
            "The HTML reader is unavailable.",
        )));
    };
    let table_limit = context.limits.max_table_cells;
    let mut remaining = table_limit;
    for (item, itemref) in spine {
        context.check_deadline()?;
        if !is_linear(itemref) {
            continue;
        }
        let name = path::basename(item.href);
        let href = path::decode(item.href);
        let archive_path =
            path::resolve(dir, &href).ok_or_else(|| missing(&path::join(dir, &href)))?;
        // Compat keeps the manifest spelling on the chapter marker.
        let native_id = chapter_ids.as_ref().and_then(|ids| ids.get(&archive_path));
        let chapter_id = native_id
            .cloned()
            .unwrap_or_else(|| path::decode(name).replace(' ', "%20"));
        blocks.put(Block::Para(one(Inline::span(
            Attr::new(
                native_id.map_or(name, String::as_str),
                Vec::new(),
                Vec::new(),
            ),
            Vec::new(),
        ))));
        // Each occurrence consumes the cumulative archive budget because it
        // also contributes a separate chapter to the document.
        let bytes = entry(media.archive, &archive_path)?;
        if item.mime != "application/xhtml+xml" {
            continue;
        }
        let original = context.limits;
        let depth = original.max_nesting_depth.min(tree::STACK_DEPTH);
        let mut text = utf8(bytes)?;
        xml.charge_chapter(&text)
            .map_err(|error| xml_error(&error, &archive_path))?;
        if context.compat_mode().is_native() {
            xml.check_entities(&text)
                .map_err(|error| xml_error(&error, &archive_path))?;
        }
        let extensions = options.extensions.contains(Extension::EpubHtmlExts);
        if extensions
            && let std::borrow::Cow::Owned(selected) = xhtml::select_switches(&text, depth)?
        {
            text = selected;
        }
        let may_have_title_page = extensions && xhtml::may_have_title_page(&text);
        let sources = Sources::from_text(text);
        context.limits.max_table_cells = remaining;
        context.limits.max_nesting_depth = depth;
        let chapter = html.read(&sources, options, context);
        context.limits = original;
        drop(sources);
        let mut chapter = chapter?;
        let used = tree::inspect(&chapter.blocks, None, original.max_nesting_depth)?;
        remaining = remaining.checked_sub(used).ok_or_else(|| {
            Error::Parse(weavon_core::shared::text_owned(weavon_data::wrap_u64(
                "the tables need more than ",
                table_limit as u64,
                " cells that the input does not write",
            )))
        })?;
        if may_have_title_page {
            remove_title_pages(&mut chapter.blocks);
        }
        let mut visitor = ChapterVisitor {
            id: &chapter_id,
            path: &archive_path,
            folder: path::parent(item.href),
            native_ids: chapter_ids.as_ref(),
            basenames: &basenames,
            media: &mut media,
            context,
            result: Ok(()),
        };
        walk_mut(&mut chapter.blocks, &mut visitor);
        visitor.result?;
        append_chapter(&mut blocks, chapter, metadata, native);
    }
    Ok(Pandoc {
        meta: read_metadata(metadata, context.compat_mode().is_native()),
        blocks,
    })
}

struct ChapterVisitor<'a, 'b, 'c> {
    id: &'a str,
    path: &'a str,
    folder: &'a str,
    native_ids: Option<&'a HashMap<String, String>>,
    basenames: &'a [String],
    media: &'a mut Media<'b, 'c>,
    context: &'a mut Context,
    result: Result<()>,
}

impl ChapterVisitor<'_, '_, '_> {
    fn rename(&self, attr: &mut Attr) {
        if !attr.id.is_empty() {
            attr.id = weavon_core::shared::text_owned(weavon_data::concat3(self.id, "_", &attr.id));
        }
    }
}

fn remove_type(attr: &mut Attr) {
    attr.attributes.keep(|(key, _)| key != "epub:type");
}

impl VisitorMut for ChapterVisitor<'_, '_, '_> {
    fn block(&mut self, block: &mut Block) {
        let table = matches!(block, Block::Table(..));
        let prefix_id = self.native_ids.is_some() || !(table || matches!(block, Block::Figure(..)));
        tree::block_attrs(block, |attr| {
            if prefix_id {
                self.rename(attr);
            }
            if !table {
                remove_type(attr);
            }
        });
    }

    fn inline(&mut self, inline: &mut Inline) {
        let is_image = matches!(inline, Inline::Image(..));
        if let Some(attr) = tree::inline_attr(inline) {
            self.rename(attr);
            if !is_image {
                remove_type(attr);
            }
        }
        if self.result.is_err() {
            return;
        }
        match inline {
            Inline::Link(b) => {
                let url = &mut b.2.url;
                if let Some(ids) = self.native_ids {
                    rewrite_native_link(url, self.path, ids);
                } else {
                    rewrite_link(url, self.id, self.basenames);
                }
            }
            Inline::Image(b) if !path::external(&b.2.url) && !b.2.url.starts_with('/') => {
                let url = &mut b.2.url;
                match self.media.load(&path::join(self.folder, url), self.context) {
                    Ok(name) => *url = weavon_core::shared::text_owned(name),
                    Err(error) => self.result = Err(error),
                }
            }
            _ => {}
        }
    }
}

#[inline(never)]
fn append_chapter(
    output: &mut Vec<Block>,
    chapter: Pandoc,
    metadata: Option<&XmlElement>,
    native: bool,
) {
    let language = native
        .then(|| chapter.meta.get("lang"))
        .flatten()
        .map(weavon_core::shared::stringify_meta);
    let Some(language) = language.filter(|lang| {
        !lang.trim().is_empty()
            && metadata
                .and_then(|element| element.child(DC, "language"))
                .is_some_and(|primary| !lang.trim().eq_ignore_ascii_case(primary.all_text().trim()))
    }) else {
        output.extend(chapter.blocks);
        return;
    };
    let lang_attr = || ("lang".into(), language.clone());
    let wrap = |blocks| Block::div(Attr::new("", Vec::new(), one(lang_attr())), blocks);
    // Keep headings visible to the EPUB chapter splitter and table of contents.
    let mut body = Vec::new();
    for mut block in chapter.blocks {
        if let Block::Header(heading) = &mut block {
            if !body.is_empty() {
                output.push(wrap(std::mem::take(&mut body)));
            }
            if heading.1.get("lang").is_none() {
                heading.1.attributes.push(lang_attr());
            }
            output.push(block);
        } else {
            body.push(block);
        }
    }
    if !body.is_empty() {
        output.push(wrap(body));
    }
}

fn remove_title_pages(blocks: &mut Vec<Block>) {
    struct TitlePages;
    impl VisitorMut for TitlePages {
        fn blocks(&mut self, blocks: &mut Vec<Block>) {
            blocks.keep(|block| !matches!(block, Block::Div(b) if matches!(b.0.get("epub:type"), Some("titlepage" | "halftitlepage"))));
        }
    }
    walk_mut(blocks, &mut TitlePages);
}

#[inline(never)]
fn read_metadata(metadata: Option<&XmlElement>, native: bool) -> Meta {
    let mut values: Vec<(Text, Vec<MetaValue>)> = Vec::new();
    for element in metadata.into_iter().flat_map(XmlElement::elements) {
        if element.name.ns.as_deref() != Some(DC) {
            continue;
        }
        let name = weavon_ast::match_name! { element.name.local.as_str(),
            "creator" => "author",
            "title" | "language" | "contributor" | "coverage" | "date" | "description"
            | "format" | "identifier" | "publisher" | "relation" | "rights" | "source"
            | "subject" | "type" => &element.name.local,
            _ => continue,
        };
        let entry = MetaValue::MetaInlines(one(Inline::Str(element.all_text())));
        let (key, mut list) = match values.iter().position(|(key, _)| key.as_str() == name) {
            Some(index) => values.remove(index),
            None => (weavon_core::shared::text_from(name), Vec::new()),
        };
        list.put(entry);
        values.put((key, list));
    }
    let mut map = OrderedMap::new();
    // Pandoc puts the last element first.
    for (key, mut entries) in values.into_iter().rev() {
        let value = if entries.len() == 1 {
            entries
                .pop()
                .unwrap_or_else(|| MetaValue::MetaList(Vec::new()))
        } else {
            if !native || !matches!(key.as_str(), "author" | "language") {
                entries.reverse();
            }
            MetaValue::MetaList(entries)
        };
        map.insert(key, value);
    }
    Meta(map)
}

fn cover<'a>(items: &'a [Item<'a>], metadata: Option<&XmlElement>) -> Option<&'a Item<'a>> {
    items
        .iter()
        .find(|item| {
            item.properties
                .split_whitespace()
                .any(|p| p == "cover-image")
        })
        .or_else(|| {
            let name = metadata?
                .children_local("meta")
                .find(|meta| meta.attr_unqualified("name") == Some("cover"))?
                .attr_unqualified("content")?;
            items
                .iter()
                .find(|item| item.id == name)
                .or_else(|| items.iter().find(|item| item.href == name))
        })
}

fn is_linear(itemref: &XmlElement) -> bool {
    !itemref
        .attr_unqualified("linear")
        .is_some_and(|value| value.eq_ignore_ascii_case("no"))
}

#[inline(never)]
fn native_chapter_ids(dir: &str, spine: &[(&Item<'_>, &XmlElement)]) -> HashMap<String, String> {
    let mut ids = HashMap::new();
    let mut used = HashSet::new();
    let mut suffix = 0;
    for (item, itemref) in spine {
        if item.mime == "application/xhtml+xml"
            && is_linear(itemref)
            && let Some(file) = path::resolve(dir, &path::decode(item.href))
            && !ids.contains_key(&file)
        {
            let mut id = path::basename(&file).replace(' ', "%20");
            while !used.insert(id.clone()) {
                suffix += 1;
                id = weavon_ast::join_text!("epub-chapter-", suffix);
            }
            ids.insert(file, id);
        }
    }
    ids
}

fn rewrite_native_link(url: &mut Text, file: &str, chapters: &HashMap<String, String>) {
    if path::external(url) {
        return;
    }
    if url == "#" {
        url.clear();
        return;
    }
    let (target, fragment) = url.split_once('#').unwrap_or((url.as_str(), ""));
    let id = if target.is_empty() {
        chapters.get(file)
    } else {
        path::resolve(path::parent(file), &path::decode(target))
            .and_then(|path| chapters.get(&path))
    };
    if let Some(id) = id {
        *url = if fragment.is_empty() {
            weavon_ast::join_text!("#", id).into_text()
        } else {
            weavon_ast::join_text!("#", id, "_", fragment).into_text()
        };
    }
}

fn rewrite_link(url: &mut Text, chapter: &str, basenames: &[String]) {
    if path::external(url) {
        return;
    }
    if url == "#" {
        url.clear();
    } else if let Some(fragment) = url.strip_prefix('#') {
        *url = weavon_core::shared::text_owned(weavon_data::concat4("#", chapter, "_", fragment));
    } else if let Some((target, fragment)) = url.split_once('#') {
        let target = path::basename(target);
        let prefix = if basenames.iter().any(|b| b == target) {
            "#"
        } else {
            ""
        };
        *url = weavon_core::shared::text_owned(weavon_data::concat4(prefix, target, "_", fragment));
    } else if basenames.iter().any(|b| b == url.as_str()) {
        url.insert(0, '#');
    }
}

struct Media<'a, 'b> {
    archive: &'a mut Archive<'b>,
    dir: &'a str,
    mime: Vec<(String, &'a str)>,
    loaded: Vec<String>,
}

impl Media<'_, '_> {
    fn load(&mut self, href: &str, context: &mut Context) -> Result<String> {
        let display = path::normalize_relative(href);
        let decoded = path::decode(href);
        let Some(relative) = path::resolve("", &decoded) else {
            return Ok(display);
        };
        let full_path = path::join(self.dir, &relative);
        if self.loaded.iter().any(|p| p == &display) {
            return Ok(display);
        }
        let Some(contents) = self.archive.read(&full_path).map_err(archive_error)? else {
            return Ok(display);
        };
        let mime = self
            .mime
            .iter()
            .rfind(|(k, _)| k == &relative)
            .map(|&(_, v)| v)
            .or_else(|| image_size_and_mime(&contents, Some(&display)).1)
            .or_else(|| mime_from_extension(&display))
            .unwrap_or("application/octet-stream");
        context.media.insert(
            display.as_str(),
            MediaItem {
                mime_type: weavon_core::shared::text_from(mime),
                contents,
            },
        );
        self.loaded.push(display.clone());
        Ok(display)
    }
}
