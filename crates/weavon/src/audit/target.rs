//! The losses of the document tree for one target format.

use weavon_ast::source::{NodeKind, NodePath, NodeRef, for_each_node};
use weavon_ast::{Attr, Block, Inline, Pandoc, Table};
use weavon_core::{ByteSpan, Context, FormatId, PathKind, SourceMap, SpanTable};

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
#[cold]
#[inline(never)]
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
    if !profile.lossless() {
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
            profile.embeds_local_media(),
            context,
        );
        media.append(&mut events);
        events = media;
    }
    events
}

static LINK: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Element, 0);
static RAW_BLOCK_PARTIAL: Rule = Rule::new(LossSeverity::Degraded, LossCategory::RawContent, 1);
static RAW_INLINE_PARTIAL: Rule = Rule::new(LossSeverity::Degraded, LossCategory::RawContent, 2);
static RAW_BLOCK: Rule = Rule::new(LossSeverity::Dropped, LossCategory::RawContent, 3);
static RAW_INLINE: Rule = Rule::new(LossSeverity::Dropped, LossCategory::RawContent, 4);
static METADATA: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Element, 5);
static CODE_BLOCK: Rule = Rule::new(LossSeverity::Flattened, LossCategory::Formatting, 6);
static DEFINITION_LIST: Rule = Rule::new(LossSeverity::Degraded, LossCategory::Element, 7);
static FIGURE: Rule = Rule::new(LossSeverity::Flattened, LossCategory::Figure, 8);
static MATH: Rule = Rule::new(LossSeverity::Degraded, LossCategory::Math, 9);
static NOTE: Rule = Rule::new(LossSeverity::Flattened, LossCategory::Note, 10);
static CITATION: Rule = Rule::new(LossSeverity::Flattened, LossCategory::Citation, 11);
static IMAGE: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Image, 12);
static STYLE: Rule = Rule::new(LossSeverity::Flattened, LossCategory::Formatting, 13);
static ATTRIBUTES: Rule = Rule::new(LossSeverity::Flattened, LossCategory::Attributes, 14);
static TABLE: Rule = Rule::new(LossSeverity::Degraded, LossCategory::Table, 15);
static NESTED_TABLE: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Table, 16);
static MEDIA_DROPPED: Rule = Rule::new(LossSeverity::Dropped, LossCategory::Media, 17);
static MEDIA_NOT_FOUND: Rule = Rule::new(LossSeverity::Degraded, LossCategory::Media, 18);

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
type HtmlEffects = Vec<(NodePath, Vec<(HtmlShown, Vec<String>)>)>;

/// Returns what the embedded PDF engine shows of each raw HTML node in
/// native mode. A failed pass returns nothing, so each raw node keeps its
/// loss.
#[cfg(feature = "reader-pdf")]
#[cold]
#[inline(never)]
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
        if let Some((_, list)) = effects.iter_mut().find(|(p, _)| p == path) {
            list.push((shown, urls));
        } else {
            effects.push((path.clone(), vec![(shown, urls)]));
        }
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
    #[cold]
    #[inline(never)]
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
        let needle = needle.split('\n').next()?.trim();
        if needle.is_empty() {
            return None;
        }
        let file = self.sources.file_id(0)?;
        let text = self.sources.file_content(file)?;
        let start = text.find(needle)?;
        let span = ByteSpan::new(
            file,
            u32::try_from(start).ok()?,
            u32::try_from(start + needle.len()).ok()?,
        );
        loss_location(self.sources, span, false)
    }

    #[cold]
    #[inline(never)]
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

    #[cold]
    #[inline(never)]
    fn emit_plain(&mut self, path: &NodePath, kind: NodeKind, rule: &Rule) {
        self.emit(path, kind, rule, ["", ""], None, None);
    }

    /// Reports a raw node the target does not accept as-is. The native PDF
    /// engine shows common raw HTML, so for it the coverage of the node
    /// decides the event, and the images of the node go to the media check.
    #[cold]
    #[inline(never)]
    fn raw(&mut self, path: &NodePath, kind: NodeKind, format: &str, text: &str, block: bool) {
        let target = self.target;
        if keeps_raw(target, self.profile.raw, format) {
            return;
        }
        let mut shown = HtmlShown::Unsupported;
        if let Some(idx) = self.html.iter().position(|(p, _)| p == path) {
            for (coverage, urls) in self.html.swap_remove(idx).1 {
                if coverage != HtmlShown::LostDestination {
                    shown = coverage;
                    let location = self.locate(path, kind, Some(text));
                    for url in urls {
                        self.images.push(ImageRef {
                            url,
                            path: path.clone(),
                            location: location.clone(),
                        });
                    }
                    continue;
                }
                for url in urls {
                    let url = url.as_str();
                    self.emit(path, kind, &LINK, [url, ""], Some(url), Some(url));
                }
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

    #[cold]
    #[inline(never)]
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
            let needle = weavon_data::concat2(key, ":");
            let location = self.search(&needle);
            let mut event = METADATA.event(LossOrigin::Target, &[target, key]);
            event.subject = Some(key.to_string());
            event.location = location;
            self.events.push(event);
        }
    }

    #[cold]
    #[inline(never)]
    fn visit(&mut self, path: &NodePath, node: NodeRef<'_>) -> bool {
        let kind = node.kind();
        if kind == NodeKind::Table
            && let Some(table) = &self.pptx_table
            && let Some(relative) = path.indices().strip_prefix(table.indices())
        {
            let in_caption = relative.first() == Some(&0);
            if !in_caption {
                self.emit_plain(path, kind, &NESTED_TABLE);
            }
            return in_caption;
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
                    self.attributes(path, kind, attr, "Header", auto_id);
                }
                Block::CodeBlock(code) => {
                    self.attributes(path, kind, &code.0, "CodeBlock", false);
                    if self.profile.flattens_code_blocks() {
                        let subject = Some("code block");
                        self.emit(path, kind, &CODE_BLOCK, ["", ""], subject, None);
                    }
                }
                Block::DefinitionList(_) if self.profile.flattens_definition_lists() => {
                    self.emit_plain(path, kind, &DEFINITION_LIST);
                }
                Block::Div(div) => self.attributes(path, kind, &div.0, "Div", false),
                Block::Table(table) => {
                    if self.target == FormatId::Pptx {
                        self.pptx_table = Some(path.clone());
                    }
                    self.attributes(path, kind, &table.attr, "Table", false);
                    self.table(path, kind, table);
                }
                Block::Figure(figure) if self.profile.flattens_figures() => {
                    let attr = &figure.0;
                    if !figure.1.long.is_empty() || !attr_is_empty(attr) {
                        self.emit_plain(path, kind, &FIGURE);
                    }
                }
                _ => {}
            },
            NodeRef::Inline(inline) => self.inline(path, kind, inline),
            _ => {}
        }
        true
    }

    #[cold]
    #[inline(never)]
    fn inline(&mut self, path: &NodePath, kind: NodeKind, inline: &Inline) {
        match inline {
            Inline::RawInline(raw) => self.raw(path, kind, raw.0.as_str(), &raw.1, false),
            Inline::Span(span) => self.attributes(path, kind, &span.0, "Span", false),
            Inline::Link(link) => {
                self.attributes(path, kind, &link.0, "Link", false);
                if self.profile.drops_links() && !link.2.url.is_empty() {
                    let url = link.2.url.as_str();
                    self.emit(path, kind, &LINK, [url, ""], Some(url), Some(url));
                }
            }
            Inline::Code(code) => {
                self.attributes(path, kind, &code.0, "Code", false);
                self.style(path, kind);
            }
            Inline::Math(_, tex) if self.profile.math_as_text() => {
                let tex = tex.as_str();
                self.emit(path, kind, &MATH, [&preview(tex), ""], Some(tex), None);
            }
            Inline::Note(_) if self.profile.flattens_notes() => {
                self.emit_plain(path, kind, &NOTE);
            }
            Inline::Cite(cite) if !self.citations_processed && !self.profile.keeps_citations() => {
                let mut subject = String::new();
                let mut spaced = String::from("the citation ");
                for (i, c) in cite.0.iter().enumerate() {
                    if i > 0 {
                        subject.push(';');
                        spaced.push_str("; ");
                    }
                    subject.push('@');
                    subject.push_str(&c.id);
                    spaced.push('@');
                    spaced.push_str(&c.id);
                }
                spaced.push_str(" stays");
                self.emit(path, kind, &CITATION, ["", ""], Some(&subject), None);
                if let Some(event) = self.events.last_mut() {
                    spaced.push_str(&event.message);
                    event.message = spaced;
                }
            }
            Inline::Image(image) => {
                let url = image.2.url.to_string();
                if self.profile.drops_images() {
                    self.emit(path, kind, &IMAGE, [&url, ""], Some(&url), None);
                } else {
                    self.attributes(path, kind, &image.0, "Image", false);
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
        if let Some(name) = self.profile.style_info(kind) {
            self.emit(path, kind, &STYLE, [name, ""], Some(name), None);
        }
    }

    #[cold]
    #[inline(never)]
    fn attributes(
        &mut self,
        path: &NodePath,
        kind: NodeKind,
        attr: &Attr,
        name: &str,
        skip_id: bool,
    ) {
        if !self.profile.drops_attributes() || attr_is_empty(attr) {
            return;
        }
        let mut parts = String::new();
        if !skip_id && !attr.id.is_empty() {
            parts.push('#');
            parts.push_str(&attr.id);
        }
        for class in &attr.classes {
            if !parts.is_empty() {
                parts.push(' ');
            }
            parts.push('.');
            parts.push_str(class);
        }
        for (key, _) in &attr.attributes {
            if !(self.profile.keeps_custom_style() && key == "custom-style") {
                if !parts.is_empty() {
                    parts.push(' ');
                }
                parts.push_str(key);
                parts.push('=');
            }
        }
        if parts.is_empty() {
            return;
        }
        self.emit(path, kind, &ATTRIBUTES, [&parts, name], Some(&parts), None);
    }

    #[cold]
    #[inline(never)]
    fn table(&mut self, path: &NodePath, kind: NodeKind, table: &Table) {
        if !self.profile.simple_tables() {
            return;
        }
        fn scan_rows(rows: &[weavon_ast::Row], merged: &mut usize, block_cells: &mut usize) {
            for row in rows {
                for cell in &row.cells {
                    if cell.row_span > 1 || cell.col_span > 1 {
                        *merged += 1;
                    }
                    let simple = match cell.content.as_slice() {
                        [] => true,
                        [one] => matches!(one, Block::Plain(_) | Block::Para(_)),
                        _ => false,
                    };
                    if !simple {
                        *block_cells += 1;
                    }
                }
            }
        }
        let (mut merged, mut block_cells) = (0usize, 0usize);
        scan_rows(&table.head.rows, &mut merged, &mut block_cells);
        for body in &table.bodies {
            scan_rows(&body.head, &mut merged, &mut block_cells);
            scan_rows(&body.body, &mut merged, &mut block_cells);
        }
        scan_rows(&table.foot.rows, &mut merged, &mut block_cells);

        let mut problems = String::new();
        let mut push_prob = |n: usize, suffix: &str| {
            if n == 0 {
                return;
            }
            if !problems.is_empty() {
                problems.push_str(", ");
            }
            if !suffix.starts_with('a') {
                crate::util::push_u64(&mut problems, n as u64);
            }
            problems.push_str(suffix);
        };
        push_prob(merged, " merged cell(s)");
        push_prob(
            usize::from(table.head.rows.len() > 1) * table.head.rows.len(),
            " head rows",
        );
        push_prob(
            usize::from(!table.caption.long.is_empty() && !self.profile.keeps_table_captions()),
            "a table caption",
        );
        push_prob(block_cells, " cell(s) with block content");
        if problems.is_empty() {
            return;
        }
        self.emit(path, kind, &TABLE, [&problems, ""], None, None);
    }
}

/// Returns the events of the local images that are in none of the media
/// folders. A host without file access gives no event.
#[cold]
#[inline(never)]
fn missing_media(
    images: &[ImageRef],
    dirs: &[String],
    target: &str,
    embeds_local_media: bool,
    context: &mut Context,
) -> Vec<LossEvent> {
    let mut events = Vec::new();
    let mut checked: Vec<&str> = Vec::new();
    for image in images {
        let url = image.url.as_str();
        if url.is_empty() || matches!(url.as_bytes().first(), Some(b'#' | b'/')) || has_scheme(url)
        {
            continue;
        }
        let path_end = url
            .as_bytes()
            .iter()
            .position(|&b| b == b'?' || b == b'#')
            .unwrap_or(url.len());
        let path = &url[..path_end];
        if path.is_empty() || checked.contains(&path) {
            continue;
        }
        checked.push(path);
        let decoded = percent_decode(path);
        // The reader put an embedded image, for example of a DOCX or an
        // EPUB file, in the media bag. It is not a file on the disk.
        if context.media.get(url).is_some()
            || context.media.get(path).is_some()
            || context.media.get(decoded.as_str()).is_some()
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
    weavon_data::cold::lookup_byte(weavon_data::cold::AUDIT_META, key) == Some(b'S')
}

/// Returns `true` for a metadata field that the embedded PDF engine reads
/// as a setting.
fn is_embedded_pdf_metadata_key(key: &str) -> bool {
    weavon_data::cold::lookup_byte(weavon_data::cold::AUDIT_META, key) == Some(b'P')
}

fn attr_is_empty(attr: &Attr) -> bool {
    attr.id.is_empty() && attr.classes.is_empty() && attr.attributes.is_empty()
}

/// Returns the first 40 characters of the first line of a text.
#[cold]
#[inline(never)]
fn preview(text: &str) -> String {
    let trimmed = text.trim();
    let (line, more) = match trimmed.split_once('\n') {
        Some((first, _)) => (first.trim_end_matches('\r'), true),
        None => (trimmed, false),
    };
    let mut out = match line.char_indices().nth(40) {
        Some((byte, _)) => {
            let mut s = line[..byte].to_owned();
            s.push_str("...");
            return s;
        }
        None => line.to_owned(),
    };
    if more {
        out.push_str("...");
    }
    out
}
