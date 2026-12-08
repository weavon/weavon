mod drawing;
mod highlight;
mod properties;

use weavon_ast::SortCold as _;

use crate::CrateResult as Result;
use weavon_archive::media::{decode_data_uri, extension_for_mime, image_size_and_mime, sha1_hex};
use weavon_archive::xml::escape_xml_attr;
use weavon_archive::zip::ArchiveWriter;
use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};
use weavon_core::shared::sections::{prepare_slides, slide_level};
use weavon_core::shared::stringify_meta;
use weavon_core::{
    BinaryWriter, Context, Error, OfficeFamily, OfficeShadow, SlideShadow, SourcePackage,
    WriterOptions,
};

use crate::package::{P, R, rel_kind, resource_path, xml_limits};

use super::reference::{
    Layout, Reference, TYPES, append_main_children, relationship, relative_target,
};

pub(super) fn source_shadow<'a>(
    options: &WriterOptions,
    context: &'a Context,
) -> Option<&'a OfficeShadow> {
    if context.compat_mode().is_native() && options.reference_doc.is_none() {
        context
            .office_shadow
            .as_ref()
            .filter(|shadow| shadow.family == OfficeFamily::Pptx)
    } else {
        None
    }
}

pub(crate) struct PptxWriter;

impl BinaryWriter for PptxWriter {
    fn write(
        &self,
        doc: &Pandoc,
        options: &WriterOptions,
        context: &mut Context,
    ) -> weavon_core::Result<Vec<u8>> {
        write_inner(doc, options, context).map_err(Into::into)
    }
}

fn write_inner(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Vec<u8>> {
    let depth = context.limits.max_nesting_depth;
    let level = options
        .slide_level
        .unwrap_or_else(|| slide_level(&doc.blocks));
    if !(0..=6).contains(&level) {
        return Err(crate::BoxError::from(Error::Option(
            weavon_core::shared::text_from("Slide level must be between 0 and 6"),
        )));
    }
    let mut slides = plan(&doc.blocks, level, depth)?;
    let metadata = slide_metadata(doc);
    if metadata.iter().any(|value| !value.is_empty()) {
        let mut title = Slide {
            layout: Layout::Title,
            ..Slide::default()
        };
        if let Some(first) = slides.first_mut()
            && first.attr.is_none()
        {
            let lead = first
                .body
                .iter()
                .take_while(|block| is_notes(block))
                .count();
            title.body = first.body.drain(..lead).collect();
            if first.body.is_empty() {
                slides.remove(0);
            }
        }
        slides.insert(0, title);
    }
    let toc = options.table_of_contents;
    if toc {
        let position = usize::from(matches!(
            slides.first().map(|slide| slide.layout),
            Some(Layout::Title)
        ));
        slides.insert(
            position,
            Slide {
                layout: Layout::Content,
                toc,
                ..Slide::default()
            },
        );
    }
    if slides.len() > context.limits.max_archive_entries {
        return Err(crate::BoxError::from(crate::app_err(
            "PPTX exceeds the archive entry limit",
        )));
    }
    if let Some(shadow) = source_shadow(options, context)
        && !toc
        && metadata.iter().all(String::is_empty)
        && slides.len() == shadow.slides.len()
        && slides
            .iter()
            .zip(&shadow.slides)
            .enumerate()
            .all(|(index, (slide, origin))| {
                slide.source_index() == Some(index) && slide.unchanged(origin)
            })
    {
        if let Some(bytes) = &shadow.archive {
            context.check_deadline()?;
            if shadow.package.entries.len() > context.limits.max_archive_entries {
                return Err(crate::BoxError::from(crate::app_err(
                    "PPTX exceeds the archive entry limit",
                )));
            }
            let limit = output_limit(context);
            if bytes.len() as u64 > limit
                || shadow
                    .package
                    .entries
                    .values()
                    .map(|part| part.len() as u64)
                    .sum::<u64>()
                    > limit
            {
                return Err(crate::BoxError::from(crate::app_err(
                    "PPTX exceeds the output limit",
                )));
            }
            return Ok(bytes.to_vec());
        }
        let package = std::sync::Arc::clone(&shadow.package);
        let stamp = timestamp(context);
        let entries: Vec<(&str, &[u8])> = package
            .entries
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        return write_entries(&entries, stamp, context);
    }
    let headings = index_headings(&slides, depth)?;
    let mut reference = Reference::load(options, context)?;
    let shadow = source_shadow(options, context).map(|shadow| {
        (
            std::sync::Arc::clone(&shadow.package),
            shadow.slides.clone(),
        )
    });
    let mut paths = slide_paths(&reference, slides.len() + 1).into_iter();
    let mut assigned: Vec<&str> = Vec::new();
    let mut slide_paths: Vec<_> = slides
        .iter()
        .map(|slide| {
            slide
                .source_index()
                .and_then(|index| reference.source_slides.get(index))
                .filter(|path| {
                    let s = path.as_str();
                    if assigned.contains(&s) {
                        false
                    } else {
                        assigned.push(s);
                        true
                    }
                })
                .cloned()
                .or_else(|| paths.next())
                .unwrap_or_default()
        })
        .collect();
    slide_paths.extend(paths.next());
    let stamp = timestamp(context);
    let mut state = DocumentState {
        context,
        options,
        slide_paths,
        heading_slides: headings
            .iter()
            .map(|(id, _, _, number)| (*id, *number))
            .filter(|(id, _)| !id.is_empty())
            .collect(),
        media_sources: Vec::new(),
        media_hashes: Vec::new(),
        endnotes: Vec::new(),
        highlight: None,
        table_cells: 0,
        assembly_bytes: 0,
        endnote_slide: slides.len(),
    };
    // Draw the contents slide after the other slides have collected the endnotes.
    let mut order: Vec<usize> = Vec::with_capacity(slides.len());
    for (index, slide) in slides.iter().enumerate() {
        if !slide.toc {
            order.push(index);
        }
    }
    for (index, slide) in slides.iter().enumerate() {
        if slide.toc {
            order.push(index);
        }
    }
    for index in order {
        let Some(slide) = slides.get(index) else {
            continue;
        };
        reference.select_layout(slide.attr.and_then(|attr| attr.get("layout")));
        if let Some((package, origins)) = &shadow
            && let Some(origin_index) = slide.source_index()
            && let Some(origin) = origins.get(origin_index)
            && reference.source_slides.get(origin_index) == state.slide_paths.get(index)
            && slide.unchanged(origin)
        {
            replay_slide(
                package,
                &mut reference,
                &state.slide_paths[index],
                &state.context.limits,
            )?;
            continue;
        }
        let output = drawing::draw_slide(
            &mut state,
            &mut reference,
            slide,
            index,
            &metadata,
            &headings,
        )?;
        write_slide(&state, &mut reference, index, output);
    }
    let mut count = slides.len();
    if !state.endnotes.is_empty() {
        reference.select_layout(None);
        let output = drawing::draw_endnotes(&mut state, &mut reference)?;
        write_slide(&state, &mut reference, count, output);
        count += 1;
    }
    finish(
        reference,
        state.slide_paths.get(..count).unwrap_or_default(),
        doc,
        stamp,
        state.context,
    )
}

struct Slide<'a> {
    title: &'a [Inline],
    attr: Option<&'a Attr>,
    heading_level: i64,
    layout: Layout,
    toc: bool,
    body: Vec<&'a Block>,
}

impl Default for Slide<'_> {
    fn default() -> Self {
        Self {
            title: &[],
            attr: None,
            heading_level: 0,
            layout: Layout::Blank,
            toc: false,
            body: Vec::new(),
        }
    }
}

impl Slide<'_> {
    fn source_index(&self) -> Option<usize> {
        self.attr?
            .id
            .strip_prefix("slide-")?
            .parse::<usize>()
            .ok()?
            .checked_sub(1)
    }

    fn unchanged(&self, origin: &SlideShadow) -> bool {
        let Some(attr) = self.attr else { return false };
        if origin.layout_name.as_deref() != attr.get("layout") {
            return false;
        }
        let blocks: Vec<_> = std::iter::once(Block::header(
            self.heading_level,
            attr.clone(),
            self.title.to_vec(),
        ))
        .chain(self.body.iter().map(|block| (*block).clone()))
        .collect();
        origin.content_hash == Some(OfficeShadow::hash_blocks(&blocks))
    }
}

fn replay_slide(
    package: &SourcePackage,
    reference: &mut Reference,
    path: &str,
    limits: &weavon_core::Limits,
) -> Result<()> {
    let mut source = crate::package::Package::from_shadow(package, limits);
    for rel in source.relationships(path)? {
        if rel_kind(&rel, "notesSlide")
            && let Some(notes_path) = crate::package::internal_target(path, &rel)
        {
            reference.notes_master_used = true;
            reference.replay_part(package, &notes_path, "presentationml.notesSlide");
        }
    }
    reference.replay_part(package, path, "presentationml.slide");
    Ok(())
}

fn plan(blocks: &[Block], level: i64, depth: usize) -> Result<Vec<Slide<'_>>> {
    let mut source: Vec<_> = blocks.iter().collect();
    // A leading wrapper can contain the first slide heading.
    while let Some(Block::Div(b)) = source.first()
        && b.0.is_empty()
        && matches!(b.1.first(), Some(Block::Header(h)) if h.0 <= level)
    {
        source.splice(..1, &b.1);
    }
    let boundaries = source
        .iter()
        .map(|block| match block {
            Block::Header(b) => {
                let (rank, ..) = &**b;
                Block::header(*rank, Attr::default(), Vec::new())
            }
            Block::HorizontalRule => Block::HorizontalRule,
            _ => Block::Plain(Vec::new()),
        })
        .collect();
    let prepared = prepare_slides(boundaries, level, depth)?;
    let mut slides = Vec::new();
    let mut current = Slide::default();
    let mut source = source.into_iter();
    let inserted = prepared.len() > source.len();
    for boundary in prepared.iter().skip(usize::from(inserted)) {
        let Some(block) = source.next() else { break };
        if matches!(boundary, Block::Header(b) if b.0 <= level) {
            push_slide(&mut slides, std::mem::take(&mut current));
            if let Block::Header(b) = block {
                let (rank, attr, title) = &**b;
                current.title = title;
                current.attr = Some(attr);
                current.heading_level = *rank;
                current.layout = if *rank < level {
                    Layout::Section
                } else {
                    Layout::Content
                };
            }
        } else {
            if matches!(current.layout, Layout::Section) && !is_notes(block) {
                push_slide(&mut slides, std::mem::take(&mut current));
            }
            current.body.push(block);
        }
    }
    push_slide(&mut slides, current);
    Ok(slides)
}

fn is_notes(block: &Block) -> bool {
    matches!(block, Block::Div(b) if b.0.has_class("notes"))
}

fn push_slide<'a>(slides: &mut Vec<Slide<'a>>, mut slide: Slide<'a>) {
    if slide.body.is_empty() && slide.title.is_empty() && slide.attr.is_none() {
        return;
    }
    let mut body = slide.body.iter().copied().filter(|block| !is_notes(block));
    let first = body.next();
    if !matches!(slide.layout, Layout::Section) {
        slide.layout = match first {
            Some(Block::Div(b))
                if b.0.has_class("columns")
                    && b.1
                        .iter()
                        .filter(|block| matches!(block, Block::Div(c) if c.0.has_class("column")))
                        .count()
                        == 2 =>
            {
                let columns = &b.1;
                if columns.iter().all(|column| {
                    matches!(column, Block::Div(c) if c.1.first().is_some_and(is_text) && c.1.iter().any(is_picture))
                }) {
                    Layout::Comparison
                } else {
                    Layout::Columns
                }
            }
            Some(block) if is_text(block) && body.next().is_some_and(is_captioned_picture) => {
                Layout::Caption
            }
            Some(_) => Layout::Content,
            None if slide.attr.is_some() => Layout::Content,
            None => Layout::Blank,
        };
    }
    slides.push(slide);
}

fn is_text(block: &Block) -> bool {
    matches!(block, Block::Para(_) | Block::Plain(_)) && !is_picture(block)
}

fn is_picture(block: &Block) -> bool {
    match block {
        Block::Para(xs) | Block::Plain(xs) => matches!(xs.as_slice(), [Inline::Image(..)]),
        Block::Figure(b) => {
            let (_, _, blocks) = &**b;
            blocks.len() == 1
                && matches!(&blocks[0], Block::Para(xs) | Block::Plain(xs) if matches!(xs.as_slice(), [Inline::Image(..)]))
        }
        _ => false,
    }
}

fn is_captioned_picture(block: &Block) -> bool {
    match block {
        Block::Para(xs) | Block::Plain(xs) => {
            matches!(xs.as_slice(), [Inline::Image(b)] if !b.1.is_empty())
        }
        Block::Figure(b) => {
            let (_, caption, _) = &**b;
            is_picture(block) && (!caption.long.is_empty() || caption.short.is_some())
        }
        _ => false,
    }
}

type Heading<'a> = (&'a str, i64, &'a [Inline], usize);

fn index_headings<'a>(slides: &[Slide<'a>], depth: usize) -> Result<Vec<Heading<'a>>> {
    let mut headings = Vec::new();
    for (index, slide) in slides.iter().enumerate() {
        if let Some(attr) = slide.attr {
            headings.push((attr.id.as_str(), slide.heading_level, slide.title, index));
        }
        let mut work: Vec<_> = slide.body.iter().rev().map(|block| (*block, 1)).collect();
        while let Some((block, level)) = work.pop() {
            check_depth(level, depth)?;
            match block {
                Block::Header(b) => {
                    let (rank, attr, inlines) = &**b;
                    headings.push((attr.id.as_str(), *rank, inlines, index))
                }
                Block::BlockQuote(blocks) => {
                    work.extend(blocks.iter().rev().map(|block| (block, level + 1)));
                }
                Block::Div(b) => {
                    let (_, blocks) = &**b;
                    work.extend(blocks.iter().rev().map(|block| (block, level + 1)));
                }
                Block::Figure(b) => {
                    let (_, _, blocks) = &**b;
                    work.extend(blocks.iter().rev().map(|block| (block, level + 1)));
                }
                Block::BulletList(items) => {
                    work.extend(items.iter().rev().flatten().map(|block| (block, level + 1)));
                }
                Block::OrderedList(b) => {
                    let (_, items) = &**b;
                    work.extend(items.iter().rev().flatten().map(|block| (block, level + 1)));
                }
                Block::DefinitionList(items) => {
                    work.extend(
                        items
                            .iter()
                            .rev()
                            .flat_map(|(_, defs)| {
                                defs.iter().rev().flat_map(|blocks| blocks.iter().rev())
                            })
                            .map(|block| (block, level + 1)),
                    );
                }
                _ => {}
            }
        }
    }
    Ok(headings)
}

fn check_depth(depth: usize, max: usize) -> Result<()> {
    if depth > max {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_owned(weavon_data::wrap_u64(
                "the value is nested deeper than the limit of ",
                (max) as u64,
                " levels",
            )),
        )));
    }
    Ok(())
}

fn meta_value(doc: &Pandoc, key: &str, separator: &str) -> String {
    match doc.meta.get(key) {
        Some(MetaValue::MetaList(values)) => values
            .iter()
            .map(stringify_meta)
            .collect::<Vec<_>>()
            .join(separator),
        Some(value) => (stringify_meta(value)).into_string(),
        None => String::new(),
    }
}

fn slide_metadata(doc: &Pandoc) -> [String; 4] {
    [
        meta_value(doc, "title", " "),
        meta_value(doc, "subtitle", " "),
        meta_value(doc, "author", "\n"),
        meta_value(doc, "date", " "),
    ]
}

#[derive(Clone)]
struct Media {
    path: String,
    size: (u32, u32),
}

struct DocumentState<'a, 'b> {
    context: &'a mut Context,
    options: &'a WriterOptions,
    slide_paths: Vec<String>,
    heading_slides: Vec<(&'b str, usize)>,
    media_sources: Vec<(String, Media)>,
    media_hashes: Vec<(String, Media)>,
    endnotes: Vec<&'b [Block]>,
    table_cells: usize,
    highlight: Option<highlight::Highlight>,
    assembly_bytes: u64,
    endnote_slide: usize,
}

impl DocumentState<'_, '_> {
    fn charge(&mut self, bytes: usize) -> Result<()> {
        self.assembly_bytes = self
            .assembly_bytes
            .checked_add(bytes as u64)
            .filter(|total| *total <= output_limit(self.context))
            .ok_or_else(|| crate::app_err("PPTX exceeds the output limit"))?;
        Ok(())
    }

    fn media(&mut self, reference: &mut Reference, source: &str) -> Result<Media> {
        if let Some((_, media)) = self.media_sources.iter().find(|(k, _)| k == source) {
            return Ok(media.clone());
        }
        let limit = self.context.limits.max_resource_size;
        let (bytes, declared) = if let Some(item) = self.context.media.get(source) {
            if item.contents.len() as u64 > limit {
                return Err(crate::BoxError::from(crate::app_err(
                    "Image exceeds the resource limit",
                )));
            }
            (item.contents.clone(), Some(item.mime_type.clone()))
        } else if source.starts_with("data:") {
            let (mime, bytes) = decode_data_uri(source, limit)
                .ok_or_else(|| Error::ResourceNotFound(source.chars().take(80).collect()))?;
            (bytes, Some(weavon_core::shared::text_owned(mime)))
        } else if source.starts_with("https://") || source.starts_with("http://") {
            let headers = self.context.state.request_headers.clone();
            self.context.host().fetch_url(source, &headers)?
        } else if let Some(resolved) =
            weavon_core::resolve_resource_url(self.context.state.source_url.as_deref(), source)
        {
            let headers = self.context.state.request_headers.clone();
            self.context.host().fetch_url(&resolved, &headers)?
        } else {
            let path = resource_path(self.context, source)
                .ok_or_else(|| Error::ResourceNotFound(weavon_core::shared::text_from(source)))?;
            (
                self.context
                    .read_file_limited(&path, usize::try_from(limit).unwrap_or(usize::MAX))?,
                None,
            )
        };
        if bytes.len() as u64 > limit {
            return Err(crate::BoxError::from(crate::app_err(
                "Image exceeds the resource limit",
            )));
        }
        let hash = sha1_hex(&bytes);
        if let Some((_, media)) = self.media_hashes.iter().find(|(k, _)| k == &hash) {
            let media = media.clone();
            self.media_sources.push((source.into(), media.clone()));
            return Ok(media);
        }
        let (size, detected) = image_size_and_mime(&bytes, Some(source));
        let mime = detected
            .or(declared.as_deref())
            .unwrap_or("application/octet-stream");
        let ext = extension_for_mime(mime).unwrap_or("bin");
        self.charge(bytes.len())?;
        let path = reference.unused_path("ppt/media/image", ext);
        reference.overrides.insert(path.clone(), mime.into());
        reference.parts.insert(path.clone(), bytes);
        let media = Media {
            path,
            size: size.unwrap_or((4, 3)),
        };
        self.media_hashes.push((hash, media.clone()));
        self.media_sources.push((source.into(), media.clone()));
        Ok(media)
    }
}

fn write_slide(
    state: &DocumentState<'_, '_>,
    reference: &mut Reference,
    index: usize,
    output: drawing::SlideOutput,
) {
    let path = &state.slide_paths[index];
    let mut relationships = output.relationships;
    if let Some(notes) = output.notes {
        reference.add_notes_master();
        let note_path = reference.unused_notes_path();
        relationships.push(relationship(
            relationships.len() + 1,
            "notesSlide",
            relative_target(path, &note_path),
            false,
        ));
        let note_rels = [
            relationship(
                1,
                "notesMaster",
                relative_target(&note_path, &reference.notes_master),
                false,
            ),
            relationship(2, "slide", relative_target(&note_path, path), false),
        ];
        reference.add_rels(&note_path, &note_rels);
        reference.add_xml(note_path, "presentationml.notesSlide", notes);
    }
    reference.add_rels(path, &relationships);
    reference.add_xml(path.clone(), "presentationml.slide", output.xml);
}

fn slide_paths(reference: &Reference, count: usize) -> Vec<String> {
    let mut paths = Vec::new();
    for number in 1.. {
        let path = weavon_data::wrap_i64("ppt/slides/slide", (number) as i64, ".xml");
        if !reference.parts.contains_key(&path)
            && reference.main_path != path
            && !reference.source_slides.contains(&path)
        {
            paths.push(path);
            if paths.len() == count {
                break;
            }
        }
    }
    paths
}

fn output_limit(context: &Context) -> u64 {
    context
        .limits
        .max_input_size
        .min(context.limits.max_archive_size)
}

fn finish(
    mut reference: Reference,
    slides: &[String],
    doc: &Pandoc,
    stamp: i64,
    context: &Context,
) -> Result<Vec<u8>> {
    reference.prepare_notes_master();
    let mut next = if reference.imported {
        reference
            .main_rels
            .iter()
            .filter(|rel| rel_kind(rel, "slideMaster"))
            .filter_map(|rel| rel.id.strip_prefix("rId")?.parse::<usize>().ok())
            .max()
            .and_then(|id| id.checked_add(1))
            .unwrap_or(1)
    } else {
        1
    };
    let mut trailing = Vec::new();
    let mut used: Vec<weavon_ast::Text> = Vec::new();
    for (index, rel) in reference.main_rels.iter().enumerate() {
        if reference.imported
            && (["presProps", "viewProps", "tableStyles"]
                .iter()
                .any(|kind| rel_kind(rel, kind))
                || rel_kind(rel, "theme"))
            && let Some(number) = rel
                .id
                .strip_prefix("rId")
                .and_then(weavon_data::parse_usize)
            && number >= next
        {
            trailing.push((index, number));
        } else if !used.contains(&rel.id) {
            used.push(rel.id.clone());
        }
    }
    let mut allocate = || {
        loop {
            let number = next;
            next = next.checked_add(1).unwrap_or(1);
            let candidate: weavon_ast::Text =
                weavon_core::shared::text_owned(weavon_data::prefix_u64("rId", (number) as u64));
            if !used.contains(&candidate) {
                used.push(candidate);
                return number;
            }
        }
    };
    let mut make_rel = |kind: &str, target: String| relationship(allocate(), kind, target, false);
    let mut slide_rels = Vec::new();
    if reference.imported {
        slide_rels.extend(
            slides
                .iter()
                .map(|path| make_rel("slide", relative_target(&reference.main_path, path))),
        );
    }
    let mut notes_xml = String::new();
    if !reference.notes_master.is_empty() {
        let id = if let Some(rel) = reference
            .main_rels
            .iter()
            .find(|rel| rel_kind(rel, "notesMaster"))
        {
            rel.id.clone()
        } else {
            let rel = make_rel(
                "notesMaster",
                relative_target(&reference.main_path, &reference.notes_master),
            );
            let id = rel.id.clone();
            if reference.imported {
                slide_rels.push(rel);
            } else {
                reference.main_rels.push(rel);
            }
            id
        };
        let id = attr(&id);
        weavon_data::push_slices(
            &mut notes_xml,
            &[
                "<p:notesMasterIdLst xmlns:p=\"",
                P,
                "\" xmlns:r=\"",
                R,
                "\"><p:notesMasterId r:id=\"",
                &id,
                "\" /></p:notesMasterIdLst>",
            ],
        );
    }
    let mut source_ids: Vec<(&str, u32)> = Vec::new();
    if let Some(list) = reference.main.root.child(P, "sldIdLst") {
        for (path, slide) in reference
            .source_slides
            .iter()
            .zip(list.children_ns(P, "sldId"))
        {
            if let Some(id) = slide.attr_unqualified("id").and_then(|s| s.parse().ok()) {
                if let Some((_, slot)) = source_ids.iter_mut().find(|(k, _)| *k == path.as_str()) {
                    *slot = id;
                } else {
                    source_ids.push((path.as_str(), id));
                }
            }
        }
    }
    let mut max_slide_id = source_ids
        .iter()
        .map(|&(_, id)| id)
        .max()
        .unwrap_or(255)
        .max(255);
    let mut retained_ids: Vec<u32> = Vec::new();
    let mut slide_xml =
        weavon_data::concat5("<p:sldIdLst xmlns:p=\"", P, "\" xmlns:r=\"", R, "\">");
    for (index, path) in slides.iter().enumerate() {
        let rel = if let Some(rel) = slide_rels.get(index) {
            rel.clone()
        } else {
            make_rel("slide", relative_target(&reference.main_path, path))
        };
        let id = if let Some(&(_, id)) = source_ids.iter().find(|&&(k, _)| k == path.as_str()) {
            if !retained_ids.contains(&id) {
                retained_ids.push(id);
            }
            id
        } else {
            max_slide_id = max_slide_id
                .checked_add(1)
                .filter(|&id| id < (1 << 31))
                .ok_or_else(|| crate::app_err("PPTX slide ID limit exceeded"))?;
            max_slide_id
        };
        {
            weavon_data::push_wrap_u64(
                &mut slide_xml,
                "<p:sldId id=\"",
                u64::from(id),
                "\" r:id=\"",
            );
            slide_xml.push_str(&rel.id);
            slide_xml.push_str("\" />");
        }
        if !reference.imported {
            reference.main_rels.push(rel);
        }
    }
    if reference.imported {
        // Allocate the property IDs in numeric order and keep their XML order.
        trailing.sort_cold_by_key(|&(_, number)| number);
        for (index, _) in trailing {
            reference.main_rels[index].id = weavon_core::shared::text_owned(
                weavon_data::prefix_u64("rId", (allocate()) as u64),
            );
        }
        slide_rels.append(&mut reference.main_rels);
        reference.main_rels = slide_rels;
    }
    slide_xml.push_str("</p:sldIdLst>");
    let xml_limits = xml_limits(&context.limits);
    if !source_ids.is_empty() {
        super::reference::prune_section_slides(&mut reference.main.root, &retained_ids);
    }
    append_main_children(&mut reference, &slide_xml, &notes_xml, &xml_limits)?;
    let rels = super::reference::relationship_xml(&reference.main_rels);
    reference.parts.insert(
        weavon_archive::opc::rels_part_for(&reference.main_path),
        rels.into_bytes(),
    );
    properties::add(&mut reference, doc, stamp, slides.len());
    let root_rels = std::mem::take(&mut reference.root_rels);
    reference.add_rels("", &root_rels);
    let mut types = weavon_data::concat4(
        super::reference::DECLARATION,
        "<Types xmlns=\"",
        TYPES,
        "\">",
    );
    let mut defaults: Vec<_> = reference.defaults.iter().collect();
    let mut overrides: Vec<_> = reference.overrides.iter().collect();
    if reference.imported {
        defaults.sort_cold_by_key(|(ext, _)| match ext.as_str() {
            "xml" => 0,
            "rels" => 1,
            _ => 2,
        });
        overrides.sort_cold_by_key(|(path, mime)| reference.manifest_order(path, mime));
    } else {
        defaults.sort_cold_by(|a, b| a.0.cmp(b.0));
        overrides.sort_cold_by(|a, b| a.0.cmp(b.0));
    }
    for (ext, mime) in defaults {
        weavon_data::push_slices(
            &mut types,
            &[
                "<Default Extension=\"",
                &attr(ext),
                "\" ContentType=\"",
                &attr(mime),
                "\" />",
            ],
        );
    }
    for (part, mime) in overrides {
        weavon_data::push_slices(
            &mut types,
            &[
                "<Override PartName=\"/",
                &attr(part),
                "\" ContentType=\"",
                &attr(mime),
                "\" />",
            ],
        );
    }
    types.push_str("</Types>");
    reference
        .parts
        .insert("[Content_Types].xml".into(), types.into_bytes());
    let mut entries: Vec<(&str, &[u8])> = reference
        .parts
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    entries.sort_cold_by(|a, b| a.0.cmp(b.0));
    write_entries(&entries, stamp, context)
}

fn write_entries(entries: &[(&str, &[u8])], stamp: i64, context: &Context) -> Result<Vec<u8>> {
    if entries.len() > context.limits.max_archive_entries {
        return Err(crate::BoxError::from(crate::app_err(
            "PPTX exceeds the archive entry limit",
        )));
    }
    let mut archive = ArchiveWriter::with_input_limit(output_limit(context));
    let error = |error| crate::app_err_fmt(format_args!("Could not write PPTX: {error}"));
    for &(name, bytes) in entries {
        context.check_deadline()?;
        archive
            .write_deflated_with_time(name, bytes, Some(stamp))
            .map_err(error)?;
    }
    (archive.finish().map_err(error)).map_err(Into::into)
}

/// Returns the time of the ZIP entries and of `docProps/core.xml`.
///
/// [`Context::source_date_epoch`] comes first, so that two runs with the same
/// fixed time give the same bytes on each host clock. Compat mode then reads
/// the variable `SOURCE_DATE_EPOCH` as Pandoc does. Else the time is the
/// current time.
fn timestamp(context: &mut Context) -> i64 {
    if let Some(seconds) = context.source_date_epoch() {
        return seconds;
    }
    let variable = if context.compat_mode().is_compat() {
        context
            .host()
            .environment_variable("SOURCE_DATE_EPOCH")
            .and_then(|value| value.parse().ok())
    } else {
        None
    };
    variable.unwrap_or_else(|| context.host().current_time().unix_seconds)
}

fn attr(text: &str) -> String {
    let mut out = String::new();
    escape_xml_attr(text, &mut out);
    out
}
