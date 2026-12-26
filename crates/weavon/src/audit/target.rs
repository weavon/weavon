//! The losses of the document tree for one target format.

use std::collections::HashMap;

use weavon_ast::source::{NodeKind, NodePath, NodeRef, for_each_node};
use weavon_ast::{Attr, Block, Inline, Pandoc, Table};
use weavon_core::{ByteSpan, Context, FileId, FormatId, PathKind, SourceMap, SpanTable};

use super::{
    AuditOptions, LossCategory, LossEvent, LossLocation, LossOrigin, LossSeverity, Rule,
    ancestor_location, loss_location,
};
use crate::shared::{auto_identifier, commonmark_auto_identifier};
use crate::util::{has_scheme, join_path, percent_decode};

mod profile;

use profile::{MetadataSupport, Profile, keeps_raw, target_profile};

/// Returns the events of the document tree for the target of `options`.
///
/// An event of a node has the exact source range of the node when the
/// reader recorded the span of the node and the kind of the node did not
/// change after the read. A raw node with no span gets the range of the
/// first match of its first line in the source text, marked as not exact.
/// A node of a binary input, for example DOCX, has no range.
pub fn analyze_document(
    doc: &Pandoc,
    options: &AuditOptions,
    context: &mut Context,
) -> Vec<LossEvent> {
    let (target, profile) = target_profile(&options.target);
    let html = embedded_html(doc, &target, context);
    let mut walker = Walker {
        target: &target,
        profile,
        citations_processed: options.citations_processed,
        spans: context.span_table(),
        sources: context.source_map(),
        events: Vec::new(),
        images: Vec::new(),
        pptx_table: None,
        html,
    };
    if !profile.lossless {
        walker.metadata(&doc.meta.0);
        for_each_node(&doc.blocks, &mut |path, node| walker.visit(path, node));
    }
    let Walker {
        mut events, images, ..
    } = walker;
    if !options.media_dirs.is_empty() {
        let mut media = missing_media(
            &images,
            &options.media_dirs,
            &target,
            profile.embeds_local_media,
            context,
        );
        media.append(&mut events);
        events = media;
    }
    events
}

static LINK: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::Element,
    "link-destination-dropped\0the \0 writer drops the link destination \0 and keeps only its text",
);
static RAW_BLOCK_PARTIAL: Rule = Rule::new(
    LossSeverity::Degraded,
    LossCategory::RawContent,
    "raw-block-degraded\0the \0 writer shows only a part of a raw \0 block: \0",
);
static RAW_INLINE_PARTIAL: Rule = Rule::new(
    LossSeverity::Degraded,
    LossCategory::RawContent,
    "raw-inline-degraded\0the \0 writer shows only a part of raw \0 text: \0",
);
static RAW_BLOCK: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::RawContent,
    "raw-block-dropped\0the \0 writer drops a raw \0 block: \0",
);
static RAW_INLINE: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::RawContent,
    "raw-inline-dropped\0the \0 writer drops raw \0 text: \0",
);
static METADATA: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::Element,
    "metadata-dropped\0the \0 writer drops the metadata field '\0'",
);
static CODE_BLOCK: Rule = Rule::new(
    LossSeverity::Flattened,
    LossCategory::Formatting,
    "formatting-flattened\0the \0 writer flattens a code block to plain text",
);
static DEFINITION_LIST: Rule = Rule::new(
    LossSeverity::Degraded,
    LossCategory::Element,
    "definition-list-degraded\0the \0 writer has no definition lists: terms and definitions degrade to plain blocks",
);
static FIGURE: Rule = Rule::new(
    LossSeverity::Flattened,
    LossCategory::Figure,
    "figure-flattened\0the \0 writer has no figures: the caption becomes plain text and the figure attributes go",
);
static MATH: Rule = Rule::new(
    LossSeverity::Degraded,
    LossCategory::Math,
    "math-degraded\0the \0 writer writes the TeX math \0 as text",
);
static NOTE: Rule = Rule::new(
    LossSeverity::Flattened,
    LossCategory::Note,
    "note-flattened\0the \0 writer has no footnotes: the note becomes text",
);
static CITATION: Rule = Rule::new(
    LossSeverity::Flattened,
    LossCategory::Citation,
    "citation-flattened\0 as its source text in \0 (use --citeproc to format it)",
);
static IMAGE: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::Image,
    "image-dropped\0the \0 writer drops the image \0 and keeps only its alternative text",
);
static STYLE: Rule = Rule::new(
    LossSeverity::Flattened,
    LossCategory::Formatting,
    "formatting-flattened\0the \0 writer has no \0 style: the text stays plain",
);
static ATTRIBUTES: Rule = Rule::new(
    LossSeverity::Flattened,
    LossCategory::Attributes,
    "attributes-flattened\0the \0 writer drops the attributes {\0} of a \0; its content stays",
);
static TABLE: Rule = Rule::new(
    LossSeverity::Degraded,
    LossCategory::Table,
    "table-degraded\0the \0 writer has only simple tables, so the table structure degrades: \0",
);
static NESTED_TABLE: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::Table,
    "nested-table-dropped\0the \0 writer drops the nested table and its contents",
);
static TABLE_CAPTION_NOTE: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::Note,
    "table-caption-note-dropped\0the \0 writer drops the footnote in the table caption",
);
static MEDIA_DROPPED: Rule = Rule::new(
    LossSeverity::Dropped,
    LossCategory::Media,
    "media-missing\0the image file \0 is missing, so the output cannot show the image",
);
static MEDIA_NOT_FOUND: Rule = Rule::new(
    LossSeverity::Degraded,
    LossCategory::Media,
    "media-missing\0the local image file \0 was not found, though the \0 output keeps the image reference",
);

/// What the embedded PDF engine shows of one raw HTML node.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(feature = "reader-pdf"),
    allow(dead_code, reason = "only the embedded PDF engine reports coverage")
)]
enum HtmlShown {
    Complete,
    Partial,
    /// A link keeps its text, but its destination gets no action.
    LostDestination,
    Unsupported,
}

/// The coverage and the URLs of each raw HTML node, by path.
type HtmlEffects = HashMap<NodePath, Vec<(HtmlShown, Vec<String>)>>;

/// Returns what the embedded PDF engine shows of each raw HTML node in
/// native mode. A failed pass returns nothing, so each raw node keeps its
/// loss.
#[cfg(feature = "reader-pdf")]
fn embedded_html(doc: &Pandoc, target: &str, context: &Context) -> HtmlEffects {
    use weavon_pdf::HtmlCoverage;
    let mut effects = HtmlEffects::new();
    if target != "embedded" {
        return effects;
    }
    let visited = weavon_pdf::visit_embedded_html(doc, context, &mut |path, coverage, urls| {
        let shown = match coverage {
            HtmlCoverage::Complete => HtmlShown::Complete,
            HtmlCoverage::Partial => HtmlShown::Partial,
            HtmlCoverage::LostDestination => HtmlShown::LostDestination,
            _ => HtmlShown::Unsupported,
        };
        let urls = urls.to_vec();
        effects.entry(path.clone()).or_default().push((shown, urls));
    });
    if visited.is_err() {
        effects.clear();
    }
    effects
}

#[cfg(not(feature = "reader-pdf"))]
fn embedded_html(_doc: &Pandoc, _target: &str, _context: &Context) -> HtmlEffects {
    HtmlEffects::new()
}

/// The facts of one image for the media check.
struct ImageRef {
    url: String,
    path: NodePath,
    location: Option<LossLocation>,
}

struct Walker<'a> {
    target: &'a str,
    profile: Profile,
    citations_processed: bool,
    spans: &'a SpanTable,
    sources: &'a SourceMap,
    events: Vec<LossEvent>,
    images: Vec<ImageRef>,
    pptx_table: Option<NodePath>,
    html: HtmlEffects,
}

impl Walker<'_> {
    /// Returns the location of a node: its recorded span, else the first
    /// match of `needle` in the source text, else the span of the nearest
    /// recorded ancestor. Only the recorded span of the node is exact.
    fn locate(
        &self,
        path: &NodePath,
        kind: NodeKind,
        needle: Option<&str>,
    ) -> Option<LossLocation> {
        let exact = self
            .spans
            .entry(path)
            .filter(|entry| entry.kind.matches(kind))
            .and_then(|entry| self.sources.map_reader_span(entry.span));
        if let Some(span) = exact {
            return loss_location(self.sources, span, true);
        }
        if let Some(found) = needle.and_then(|needle| self.search(needle)) {
            return Some(found);
        }
        // A later step of the reader can wrap a node, for example an
        // implicit figure. The nearest recorded ancestor holds the node.
        ancestor_location(path, self.spans, self.sources)
    }

    /// Returns the range of the first match of the first line of `needle`
    /// in the source text.
    fn search(&self, needle: &str) -> Option<LossLocation> {
        let needle = needle.trim();
        let needle = needle.lines().next()?.trim();
        if needle.is_empty() {
            return None;
        }
        let text = self.sources.file_content(FileId(0))?;
        let start = text.find(needle)?;
        let span = ByteSpan::new(
            FileId(0),
            u32::try_from(start).ok()?,
            u32::try_from(start + needle.len()).ok()?,
        );
        loss_location(self.sources, span, false)
    }

    fn emit(
        &mut self,
        path: &NodePath,
        kind: NodeKind,
        rule: &Rule,
        values: [&str; 2],
        subject: Option<&str>,
        needle: Option<&str>,
    ) {
        let [first, second] = values;
        let mut event = rule.event(LossOrigin::Target, &[self.target, first, second]);
        event.location = self.locate(path, kind, needle);
        event.subject = subject.map(str::to_owned);
        event.node_path = Some(path.clone());
        event.node_kind = Some(kind);
        self.events.push(event);
    }

    /// Reports a raw node that the target does not keep. The embedded PDF
    /// engine shows common raw HTML, so for it the coverage of the node
    /// decides the event, and the images of the node go to the media check.
    fn raw(&mut self, path: &NodePath, kind: NodeKind, format: &str, text: &str, block: bool) {
        let target = self.target;
        if keeps_raw(target, self.profile.raw, format) {
            return;
        }
        let mut shown = HtmlShown::Unsupported;
        for (coverage, urls) in self.html.remove(path).unwrap_or_default() {
            if coverage != HtmlShown::LostDestination {
                shown = coverage;
                let location = self.locate(path, kind, Some(text));
                for url in urls {
                    let path = path.clone();
                    let location = location.clone();
                    self.images.push(ImageRef {
                        url,
                        path,
                        location,
                    });
                }
                continue;
            }
            for url in urls {
                let url = url.as_str();
                self.emit(path, kind, &LINK, [url, ""], Some(url), Some(url));
            }
        }
        let preview = preview(text);
        let rule = match (shown, block) {
            (HtmlShown::Complete, _) => return,
            (HtmlShown::Partial, true) => &RAW_BLOCK_PARTIAL,
            (HtmlShown::Partial, false) => &RAW_INLINE_PARTIAL,
            (_, true) => &RAW_BLOCK,
            (_, false) => &RAW_INLINE,
        };
        let values = [format, preview.as_str()];
        self.emit(path, kind, rule, values, Some(format), Some(text));
    }

    fn metadata(&mut self, meta: &weavon_ast::OrderedMap<weavon_ast::MetaValue>) {
        if self.profile.metadata == MetadataSupport::All || meta.is_empty() {
            return;
        }
        let target = self.target;
        for key in meta.keys() {
            if self.profile.metadata == MetadataSupport::StandardOnly
                && (is_standard_metadata_key(key)
                    || target == "embedded" && is_embedded_pdf_metadata_key(key))
            {
                continue;
            }
            let location = self.search(&weavon_ast::join_text!(key, ":"));
            let mut event = METADATA.event(LossOrigin::Target, &[target, key]);
            event.subject = Some(key.to_string());
            event.location = location;
            self.events.push(event);
        }
    }

    fn visit(&mut self, path: &NodePath, node: NodeRef<'_>) -> bool {
        let kind = node.kind();
        if let Some(table) = &self.pptx_table
            && let Some(relative) = path.indices().strip_prefix(table.indices())
        {
            let loss = match kind {
                NodeKind::Table if relative.first() == Some(&0) => return true,
                NodeKind::Table => Some(&NESTED_TABLE),
                NodeKind::Note if relative.first() == Some(&0) => Some(&TABLE_CAPTION_NOTE),
                _ => None,
            };
            if let Some(rule) = loss {
                self.emit(path, kind, rule, ["", ""], None, None);
                return false;
            }
        }
        match node {
            NodeRef::Block(block) => match block {
                Block::RawBlock(raw) => self.raw(path, kind, raw.0.as_str(), &raw.1, true),
                Block::Header(header) => {
                    let attr = &header.1;
                    let auto_id = !attr.id.is_empty()
                        && (attr.id == auto_identifier(&header.2, Default::default())
                            || attr.id
                                == commonmark_auto_identifier(&header.2, Default::default()));
                    if auto_id {
                        if !attr.classes.is_empty() || !attr.attributes.is_empty() {
                            let explicit =
                                Attr::new("", attr.classes.clone(), attr.attributes.clone());
                            self.attributes(path, kind, &explicit, "Header");
                        }
                    } else {
                        self.attributes(path, kind, attr, "Header");
                    }
                }
                Block::CodeBlock(code) => {
                    self.attributes(path, kind, &code.0, "CodeBlock");
                    if self.profile.flattens_code_blocks {
                        let subject = Some("code block");
                        self.emit(path, kind, &CODE_BLOCK, ["", ""], subject, None);
                    }
                }
                Block::DefinitionList(_) if self.profile.flattens_definition_lists => {
                    self.emit(path, kind, &DEFINITION_LIST, ["", ""], None, None);
                }
                Block::Div(div) => self.attributes(path, kind, &div.0, "Div"),
                Block::Table(table) => {
                    if self.target == FormatId::Pptx {
                        self.pptx_table = Some(path.clone());
                    }
                    self.attributes(path, kind, &table.attr, "Table");
                    self.table(path, kind, table);
                }
                Block::Figure(figure) if self.profile.flattens_figures => {
                    let attr = &figure.0;
                    if !figure.1.long.is_empty() || !attr_is_empty(attr) {
                        self.emit(path, kind, &FIGURE, ["", ""], None, None);
                    }
                }
                _ => {}
            },
            NodeRef::Inline(inline) => self.inline(path, kind, inline),
            _ => {}
        }
        true
    }

    fn inline(&mut self, path: &NodePath, kind: NodeKind, inline: &Inline) {
        match inline {
            Inline::RawInline(raw) => self.raw(path, kind, raw.0.as_str(), &raw.1, false),
            Inline::Span(span) => self.attributes(path, kind, &span.0, "Span"),
            Inline::Link(link) => {
                self.attributes(path, kind, &link.0, "Link");
                if self.profile.drops_links && !link.2.url.is_empty() {
                    let url = link.2.url.as_str();
                    self.emit(path, kind, &LINK, [url, ""], Some(url), Some(url));
                }
            }
            Inline::Code(code) => {
                self.attributes(path, kind, &code.0, "Code");
                self.style(path, kind);
            }
            Inline::Math(_, tex) if self.profile.math_as_text => {
                let tex = tex.as_str();
                self.emit(path, kind, &MATH, [&preview(tex), ""], Some(tex), None);
            }
            Inline::Note(_) if self.profile.flattens_notes => {
                self.emit(path, kind, &NOTE, ["", ""], None, None);
            }
            Inline::Cite(cite) if !self.citations_processed && !self.profile.keeps_citations => {
                let keys: Vec<String> = cite
                    .0
                    .iter()
                    .map(|c| weavon_ast::join_text!("@", c.id))
                    .collect();
                let subject = keys.join(";");
                self.emit(path, kind, &CITATION, ["", ""], Some(&subject), None);
                if let Some(event) = self.events.last_mut() {
                    let cited = weavon_ast::join_text!("the citation ", keys.join("; "), " stays");
                    event.message = cited + &event.message;
                }
            }
            Inline::Image(image) => {
                let url = image.2.url.to_string();
                if self.profile.drops_images {
                    self.emit(path, kind, &IMAGE, [&url, ""], Some(&url), None);
                } else {
                    self.attributes(path, kind, &image.0, "Image");
                }
                let location = self.locate(path, kind, None);
                self.images.push(ImageRef {
                    url,
                    path: path.clone(),
                    location,
                });
            }
            Inline::Emph(_)
            | Inline::Strong(_)
            | Inline::Strikeout(_)
            | Inline::Underline(_)
            | Inline::Superscript(_)
            | Inline::Subscript(_)
            | Inline::SmallCaps(_) => self.style(path, kind),
            _ => {}
        }
    }

    fn style(&mut self, path: &NodePath, kind: NodeKind) {
        if self.profile.plain_styles.contains(&kind) {
            let name = style_name(kind);
            self.emit(path, kind, &STYLE, [name, ""], Some(name), None);
        }
    }

    fn attributes(&mut self, path: &NodePath, kind: NodeKind, attr: &Attr, name: &str) {
        if !self.profile.drops_attributes || attr_is_empty(attr) {
            return;
        }
        let kept = |key: &str| self.profile.keeps_custom_style && key == "custom-style";
        let lost_keys: Vec<&str> = attr
            .attributes
            .iter()
            .map(|(key, _)| key.as_str())
            .filter(|key| !kept(key))
            .collect();
        if attr.id.is_empty() && attr.classes.is_empty() && lost_keys.is_empty() {
            return;
        }
        let mut parts = Vec::new();
        if !attr.id.is_empty() {
            parts.push(weavon_ast::join_text!("#", attr.id));
        }
        parts.extend(
            attr.classes
                .iter()
                .map(|class| weavon_ast::join_text!(".", class)),
        );
        parts.extend(lost_keys.iter().map(|key| weavon_ast::join_text!(key, "=")));
        let parts = parts.join(" ");
        self.emit(path, kind, &ATTRIBUTES, [&parts, name], Some(&parts), None);
    }

    fn table(&mut self, path: &NodePath, kind: NodeKind, table: &Table) {
        if !self.profile.simple_tables {
            return;
        }
        let rows = table
            .head
            .rows
            .iter()
            .chain(
                table
                    .bodies
                    .iter()
                    .flat_map(|body| body.head.iter().chain(&body.body)),
            )
            .chain(&table.foot.rows);
        let mut merged = 0usize;
        let mut block_cells = 0usize;
        for cell in rows.flat_map(|row| &row.cells) {
            if cell.row_span > 1 || cell.col_span > 1 {
                merged += 1;
            }
            let simple = match cell.content.as_slice() {
                [] => true,
                [one] => matches!(one, Block::Plain(_) | Block::Para(_)),
                _ => false,
            };
            if !simple {
                block_cells += 1;
            }
        }
        let mut problems = Vec::new();
        if merged > 0 {
            problems.push(weavon_ast::join_text!(merged, " merged cell(s)"));
        }
        if table.head.rows.len() > 1 {
            problems.push(weavon_ast::join_text!(table.head.rows.len(), " head rows"));
        }
        if !table.caption.long.is_empty() && !self.profile.keeps_table_captions {
            problems.push("a table caption".to_owned());
        }
        if block_cells > 0 {
            problems.push(weavon_ast::join_text!(
                block_cells,
                " cell(s) with block content"
            ));
        }
        if problems.is_empty() {
            return;
        }
        self.emit(path, kind, &TABLE, [&problems.join(", "), ""], None, None);
    }
}

/// Returns the events of the local images that are in none of the media
/// folders. A host without file access gives no event.
fn missing_media(
    images: &[ImageRef],
    dirs: &[String],
    target: &str,
    embeds_local_media: bool,
    context: &mut Context,
) -> Vec<LossEvent> {
    let mut events = Vec::new();
    let mut checked = std::collections::HashSet::new();
    for image in images {
        let url = image.url.as_str();
        if url.is_empty() || url.starts_with(['#', '/']) || has_scheme(url) {
            continue;
        }
        let path = url.split(['?', '#']).next().unwrap_or(url);
        if path.is_empty() || !checked.insert(path.to_owned()) {
            continue;
        }
        let decoded = percent_decode(path);
        // The reader put an embedded image, for example of a DOCX or an
        // EPUB file, in the media bag. It is not a file on the disk.
        if [url, path, decoded.as_str()]
            .iter()
            .any(|key| context.media.get(key).is_some())
        {
            continue;
        }
        let mut missing = true;
        for dir in dirs {
            match context.host().path_kind(&join_path(dir, &decoded), true) {
                Ok(PathKind::Missing) => {}
                // A host without file access cannot tell, so the image is not
                // reported.
                Ok(_) | Err(_) => {
                    missing = false;
                    break;
                }
            }
        }
        if missing {
            let rule = if embeds_local_media {
                &MEDIA_DROPPED
            } else {
                &MEDIA_NOT_FOUND
            };
            let mut event = rule.event(LossOrigin::Reader, &[path, target]);
            event.subject = Some(url.to_owned());
            event.location.clone_from(&image.location);
            event.node_path = Some(image.path.clone());
            event.node_kind = Some(NodeKind::Image);
            events.push(event);
        }
    }
    events
}

fn is_standard_metadata_key(key: &str) -> bool {
    weavon_ast::is_name!(
        key,
        "title"
            | "subtitle"
            | "author"
            | "date"
            | "abstract"
            | "abstract-title"
            | "keywords"
            | "description"
            | "subject"
            | "lang"
            | "dir"
            | "pagetitle"
            | "title-prefix"
            | "toc-title"
            | "bibliography"
            | "csl"
            | "nocite"
            | "reference-section-title"
            | "link-citations"
            | "suppress-bibliography"
    )
}

/// Returns `true` for a metadata field that the embedded PDF engine reads
/// as a setting.
fn is_embedded_pdf_metadata_key(key: &str) -> bool {
    weavon_ast::is_name!(
        key,
        "pdf-align"
            | "pdf-bates"
            | "pdf-columns"
            | "pdf-css"
            | "pdf-fallback"
            | "pdf-font"
            | "pdf-microtype"
            | "pdf-notes"
            | "notes"
            | "endnotes"
            | "pdf-preset"
            | "pdf-standard"
            | "pdf-watermark"
            | "mainfont"
            | "monofont"
            | "CJKmainfont"
            | "papersize"
            | "geometry"
            | "margin"
            | "fontsize"
            | "pagestyle"
            | "header-includes"
            | "columns"
            | "microtype"
            | "protrusion"
            | "expansion"
            | "font-expansion"
            | "hyphenate"
            | "hyphens"
            | "text-align"
            | "line-break"
            | "word-break"
            | "text-autospace"
            | "text-spacing-trim"
            | "hanging-punctuation"
            | "toc"
            | "table-of-contents"
            | "toc-depth"
            | "number-sections"
            | "numbersections"
            | "weavon-suppress-title"
    )
}

fn attr_is_empty(attr: &Attr) -> bool {
    attr.id.is_empty() && attr.classes.is_empty() && attr.attributes.is_empty()
}

fn style_name(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Emph => "emphasis",
        NodeKind::Strong => "strong emphasis",
        NodeKind::Code => "inline code",
        NodeKind::Strikeout => "strikeout",
        NodeKind::Underline => "underline",
        NodeKind::Superscript => "superscript",
        NodeKind::Subscript => "subscript",
        NodeKind::SmallCaps => "small caps",
        _ => "text",
    }
}

/// Returns the first 40 characters of the first line of a text.
fn preview(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    let mut out: String = line.chars().take(40).collect();
    if line.chars().count() > 40 || text.trim().lines().nth(1).is_some() {
        out.push_str("...");
    }
    out
}
