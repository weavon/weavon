use weavon_ast::slicing::CellExt as _;
use weavon_core::shared::IntoText as _;

mod lists;

use std::cell::RefCell;
use std::path::Path;
use weavon_ast::slicing::SliceExt as _;

use crate::CrateResult as Result;
use weavon_archive::media::{decode_data_uri, image_size_and_mime};
use weavon_ast::{
    Alignment, Attr, Block, ColWidth, Inline, ListAttributes, MathType, MetaValue, Pandoc,
    QuoteType, Row, Table, Target,
};
use weavon_core::shared::meta_context::meta_to_context;
use weavon_core::{Context, Error, FormatId, LogMessage, WriterOptions};
use weavon_layout::Doc;
use weavon_templates::Val;

use self::lists::{HANGING, add_spacing, bullet};

#[derive(Clone, Copy)]
struct Paragraph<'a> {
    indent: usize,
    align: Alignment,
    size: usize,
    list_level: usize,
    lead: &'a str,
    simple_list: bool,
    depth: usize,
}

impl Default for Paragraph<'_> {
    fn default() -> Self {
        Self {
            indent: 0,
            align: Alignment::AlignDefault,
            size: 24,
            list_level: 0,
            lead: "",
            simple_list: false,
            depth: 0,
        }
    }
}

struct Renderer<'a> {
    context: &'a mut Context,
    options: &'a WriterOptions,
    lists: Vec<(usize, Option<ListAttributes>)>,
    cells_left: usize,
    table_depth: usize,
    metadata: bool,
}

pub(crate) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<String> {
    let depth = context.limits.max_nesting_depth;
    let mut renderer = Renderer {
        cells_left: context.limits.max_table_cells,
        context,
        options,
        lists: Vec::new(),
        table_depth: 0,
        metadata: false,
    };
    let mut body = String::new();
    renderer.blocks(&mut body, &doc.blocks, Paragraph::default())?;
    let Some(template) = &options.template else {
        if !body.ends_with('\n') {
            body.push('\n');
        }
        renderer.check(&body, 0)?;
        return Ok(body);
    };
    renderer.metadata = true;
    let mut fields = {
        let renderer = RefCell::new(&mut renderer);
        meta_to_context(
            &doc.meta,
            &options.variables,
            depth,
            &mut |blocks| {
                let mut out = String::new();
                let mut renderer = renderer.write_ref();
                if let [Block::Para(items)] = blocks
                    && ["title", "author", "date"].iter().any(|key| {
                        matches!(doc.meta.get(key), Some(MetaValue::MetaBlocks(value))
                            if std::ptr::eq(value.as_slice(), blocks))
                    })
                {
                    renderer.inlines(&mut out, items, 0)?;
                } else {
                    let p = renderer.base_paragraph();
                    renderer.blocks(&mut out, blocks, p)?;
                }
                Ok(Doc::literal(out.trim_end_matches('\n')))
            },
            &mut |inlines| {
                let mut out = String::new();
                renderer.write_ref().inlines(&mut out, inlines, 0)?;
                Ok(Doc::literal(out))
            },
        )?
    };
    fields.insert("body", Val::text(body.strip_suffix('\n').unwrap_or(&body)));
    if fields.get("listtable").is_none() && !renderer.lists.is_empty() {
        fields.insert("listtable", Val::text(renderer.list_table()));
    }
    if fields.get("spacer").is_none() {
        let spacer = has_metadata_text(doc.meta.get("title"))
            || has_metadata_text(doc.meta.get("date"))
            || matches!(doc.meta.get("author"), Some(MetaValue::MetaList(authors))
                if authors.iter().any(|author| has_metadata_text(Some(author))));
        fields.insert("spacer", Val::Bool(spacer));
    }
    if options.table_of_contents {
        let toc = renderer.toc(&doc.blocks)?;
        if fields.get("toc").is_none() {
            fields.insert("toc", Val::Bool(!toc.is_empty()));
        }
        if fields.get("table-of-contents").is_none() {
            fields.insert("table-of-contents", Val::text(toc));
        }
    }
    Ok(context.render_template_owned(template, fields, None)?)
}

fn has_metadata_text(value: Option<&MetaValue>) -> bool {
    match value {
        Some(MetaValue::MetaString(_)) => true,
        Some(MetaValue::MetaInlines(items)) => !items.is_empty(),
        Some(MetaValue::MetaBlocks(blocks)) => {
            matches!(&blocks[..], [Block::Plain(items) | Block::Para(items)] if !items.is_empty())
        }
        _ => false,
    }
}

impl Renderer<'_> {
    fn in_table(&self, out: &mut String) {
        for _ in 0..self.table_depth {
            out.push_str("\\intbl");
        }
    }

    fn paragraph_start(&self, out: &mut String, p: Paragraph<'_>, plain: bool) {
        self.paragraph_prefix(out, p, plain);
        out.push_str(p.lead);
        out.push_str(if p.lead.contains(HANGING) {
            " "
        } else {
            "\\fi0 "
        });
    }

    fn paragraph_prefix(&self, out: &mut String, p: Paragraph<'_>, plain: bool) {
        let alignment = match p.align {
            Alignment::AlignCenter => " \\qc \\f0 \\fs",
            Alignment::AlignRight => " \\qr \\f0 \\fs",
            _ => " \\ql \\f0 \\fs",
        };
        let spacing = if plain {
            " \\sa0 \\li"
        } else {
            " \\sa180 \\li"
        };
        out.push_str("{\\pard");
        self.in_table(out);
        weavon_data::push_wrap_u64(out, alignment, p.size as u64, spacing);
        weavon_data::push_usize(out, p.indent);
        out.push(' ');
    }

    fn base_paragraph(&self) -> Paragraph<'static> {
        if self.metadata {
            Paragraph {
                size: 12,
                simple_list: true,
                ..Paragraph::default()
            }
        } else {
            Paragraph::default()
        }
    }

    fn check(&self, out: &str, depth: usize) -> Result<()> {
        crate::check_deadline(self.context)?;
        if out.len() as u64 > self.context.limits.max_output_size {
            return Err(crate::app_err("The RTF output size limit was exceeded.").into());
        }
        if depth >= self.context.limits.max_nesting_depth {
            return Err(crate::app_err("The RTF document is nested too deeply.").into());
        }
        Ok(())
    }

    fn blocks<'b>(
        &mut self,
        out: &mut String,
        blocks: impl IntoIterator<Item = &'b Block>,
        mut p: Paragraph<'_>,
    ) -> Result<()> {
        for block in blocks {
            let start = out.len();
            self.block(out, block, p)?;
            if out.len() > start {
                p.lead = "";
            }
        }
        Ok(())
    }

    fn block(&mut self, out: &mut String, block: &Block, p: Paragraph<'_>) -> Result<()> {
        self.check(out, p.depth)?;
        let nested = Paragraph {
            depth: p.depth + 1,
            ..p
        };
        match block {
            Block::Plain(items) | Block::Para(items) => {
                self.paragraph_start(out, p, matches!(block, Block::Plain(_)));
                self.inlines(out, items, nested.depth)?;
                out.push_str("\\par}\n");
            }
            Block::LineBlock(lines) => {
                self.paragraph_start(out, p, false);
                for (index, line) in lines.iter().enumerate() {
                    if index > 0 {
                        out.push_str("\\line ");
                    }
                    self.inlines(out, line, nested.depth)?;
                }
                out.push_str("\\par}\n");
            }
            Block::Header(bx) => {
                let (level, _, items) = &**bx;
                self.paragraph_start(out, p, false);
                let outline = level.saturating_sub(1);
                let size = (p.size as i64 + 12).saturating_sub(level.saturating_mul(2));
                {
                    weavon_data::push_wrap_i64(out, "\\outlinelevel", outline, " \\b \\fs");
                    weavon_data::push_i64(out, size);
                    (out).push(' ');
                }
                self.inlines(out, items, nested.depth)?;
                out.push_str("\\par}\n");
            }
            Block::CodeBlock(b) => {
                let (_, text) = &**b;
                let p = Paragraph {
                    align: Alignment::AlignLeft,
                    ..p
                };
                self.paragraph_start(out, p, false);
                weavon_data::push_wrap_u64(out, "\\f1 \\fs", (p.size) as u64, " ");
                escape(out, text.strip_suffix('\n').unwrap_or(text));
                out.push_str("\\par}\n");
            }
            Block::HorizontalRule => {
                self.paragraph_start(
                    out,
                    Paragraph {
                        align: Alignment::AlignCenter,
                        ..p
                    },
                    false,
                );
                out.push_str("\\emdash\\emdash\\emdash\\emdash\\emdash\\par}\n");
            }
            Block::BlockQuote(items) => {
                self.blocks(
                    out,
                    items,
                    Paragraph {
                        indent: p.indent + 720,
                        ..nested
                    },
                )?;
            }
            Block::Div(b) => {
                let (_, items) = &**b;
                self.blocks(out, items, nested)?
            }
            Block::Figure(b) => {
                let (_, caption, items) = &**b;
                self.blocks(out, items.iter().chain(&caption.long), nested)?;
            }
            Block::BulletList(items) => self.list(out, items, None, nested)?,
            Block::OrderedList(b) => {
                let (attrs, items) = &**b;
                self.list(out, items, Some(*attrs), nested)?
            }
            Block::DefinitionList(items) => {
                let start = out.len();
                let mut p = p;
                for (term, definitions) in items {
                    self.paragraph_start(out, p, true);
                    p.lead = "";
                    self.inlines(out, term, nested.depth)?;
                    out.push_str("\\par}\n");
                    let p = Paragraph {
                        indent: p.indent + 360,
                        list_level: p.list_level + 1,
                        lead: "",
                        simple_list: true,
                        ..nested
                    };
                    for definition in definitions {
                        self.blocks(out, definition, p)?;
                    }
                }
                add_spacing(out, start);
            }
            Block::Table(table) => self.table(out, table, nested)?,
            Block::RawBlock(b) if b.0.as_str().eq_ignore_ascii_case(FormatId::Rtf.as_str()) => {
                out.push_str(&b.1)
            }
            Block::RawBlock(..) => {}
        }
        Ok(())
    }

    fn table(&mut self, out: &mut String, table: &Table, p: Paragraph<'_>) -> Result<()> {
        let cols = table.col_specs.len();
        let rows = table.bodies.iter().fold(
            table.head.rows.len().saturating_add(table.foot.rows.len()),
            |count, body| {
                count
                    .saturating_add(body.head.len())
                    .saturating_add(body.body.len())
            },
        );
        self.cells_left = cols
            .checked_mul(rows)
            .and_then(|cells| cells.checked_add(cols))
            .and_then(|cells| self.cells_left.checked_sub(cells))
            .ok_or_else(|| crate::app_err("The RTF table cell limit was exceeded."))?;
        let all_default = table
            .col_specs
            .iter()
            .all(|col| col.width == ColWidth::ColWidthDefault);
        let default_width = if all_default && cols != 0 {
            1.0 / cols as f64
        } else {
            0.0
        };
        let mut right = 0_i64;
        let boundaries: Vec<_> = table
            .col_specs
            .iter()
            .map(|col| {
                let fraction = match col.width {
                    ColWidth::ColWidthDefault => default_width,
                    ColWidth::ColWidth(value) => value,
                };
                right = right.saturating_add((8640.0 * fraction) as i64);
                right
            })
            .collect();
        let mut groups = vec![(&table.head.rows, true)];
        for body in &table.bodies {
            groups.extend([(&body.head, true), (&body.body, false)]);
        }
        groups.push((&table.foot.rows, false));
        let mut spans = vec![0; cols];
        let mut p = p;
        for (rows, head) in groups {
            spans.fill(0);
            for (index, row) in rows.iter().enumerate() {
                self.row(
                    out,
                    row,
                    table,
                    &boundaries,
                    &mut spans,
                    head && index == 0,
                    &mut p,
                )?;
            }
        }
        if table.caption.long.is_empty() {
            self.paragraph_start(out, p, false);
            out.push_str("\\par}\n");
        } else {
            for block in &table.caption.long {
                if let Block::Plain(items) = block {
                    self.paragraph_start(out, p, false);
                    self.inlines(out, items, p.depth + 1)?;
                    out.push_str("\\par}\n");
                } else {
                    self.block(out, block, p)?;
                }
            }
        }
        Ok(())
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "a table row needs the table, the cell boundaries, the row spans and the paragraph style together"
    )]
    fn row(
        &mut self,
        out: &mut String,
        row: &Row,
        table: &Table,
        boundaries: &[i64],
        spans: &mut [usize],
        head: bool,
        paragraph: &mut Paragraph<'_>,
    ) -> Result<()> {
        out.push_str("{\n\\trowd \\trgaph120\n");
        for boundary in boundaries {
            if head {
                out.push_str("\\clbrdrb\\brdrs");
            }
            weavon_data::push_prefix_i64(out, "\\cellx", *boundary);
        }
        out.push_str("\n\\trkeep\\intbl\n{\n");
        let mut cells = row.cells.iter();
        let mut covered = 0;
        for (index, col) in table.col_specs.iter().enumerate() {
            if covered > 0 {
                out.push_str("{\\cell}\n");
                covered -= 1;
                continue;
            }
            if spans.copy_at(index) > 0 {
                spans[index] -= 1;
                out.push_str("{\\cell}\n");
                continue;
            }
            if let Some(cell) = cells.next() {
                covered = usize::try_from(cell.col_span.saturating_sub(1))
                    .unwrap_or(0)
                    .min(spans.len() - index - 1);
                let rows_left = usize::try_from(cell.row_span.saturating_sub(1)).unwrap_or(0);
                spans.at_mut(index..=index + covered).fill(rows_left);
                out.push('{');
                let p = Paragraph {
                    align: col.align,
                    simple_list: true,
                    ..*paragraph
                };
                let start = out.len();
                self.table_depth += 1;
                self.blocks(out, &cell.content, p)?;
                self.table_depth -= 1;
                if out.len() > start {
                    paragraph.lead = "";
                }
                out.push_str("\\cell}\n");
            } else {
                out.push_str("{\\cell}\n");
            }
        }
        out.push_str("}\n\\intbl\\row}\n");
        Ok(())
    }

    fn inlines(&mut self, out: &mut String, items: &[Inline], depth: usize) -> Result<()> {
        self.check(out, depth)?;
        for item in items {
            let group = match item {
                Inline::Strong(items) => Some(("\\b ", items)),
                Inline::Emph(items) => Some(("\\i ", items)),
                Inline::Underline(items) => Some(("\\ul ", items)),
                Inline::Strikeout(items) => Some(("\\strike ", items)),
                Inline::Superscript(items) => Some(("\\super ", items)),
                Inline::Subscript(items) => Some(("\\sub ", items)),
                Inline::SmallCaps(items) => Some(("\\scaps ", items)),
                _ => None,
            };
            if let Some((prefix, items)) = group {
                out.push('{');
                out.push_str(prefix);
                self.inlines(out, items, depth + 1)?;
                out.push('}');
                continue;
            }
            match item {
                Inline::Str(text) => escape(out, text),
                Inline::Space | Inline::SoftBreak => out.push(' '),
                Inline::LineBreak => out.push_str("\\line "),
                Inline::Code(b) => {
                    let (_, text) = &**b;
                    weavon_data::push_wrap_u64(
                        out,
                        "{\\f1 \\fs",
                        (self.base_paragraph().size) as u64,
                        " ",
                    );
                    escape(out, text);
                    out.push('}');
                }
                Inline::Quoted(kind, items) => {
                    let (left, right) = if *kind == QuoteType::SingleQuote {
                        ("‘", "’")
                    } else {
                        ("“", "”")
                    };
                    escape(out, left);
                    self.inlines(out, items, depth + 1)?;
                    escape(out, right);
                }
                Inline::Link(b) => {
                    let (_, items, target) = &**b;
                    self.link(out, items, &target.url, depth + 1)?;
                }
                Inline::Image(b) => {
                    let (attr, _, target) = &**b;
                    self.image(out, attr, target)?
                }
                Inline::Note(blocks) => {
                    out.push_str("{\\super\\chftn}{\\*\\footnote\\chftn\\~\\plain\\pard");
                    self.in_table(out);
                    out.push(' ');
                    self.blocks(
                        out,
                        blocks,
                        Paragraph {
                            depth: depth + 1,
                            simple_list: true,
                            ..self.base_paragraph()
                        },
                    )?;
                    out.push('}');
                }
                Inline::Math(kind, tex) => {
                    let remaining = self.context.limits.max_nesting_depth.saturating_sub(depth);
                    match weavon_math::to_inlines(*kind, tex, remaining) {
                        Ok(math) => self.inlines(out, &math, depth + 1)?,
                        Err(error) => {
                            self.context.report(LogMessage::CouldNotConvertTexMath(
                                tex.clone(),
                                error.detail(tex).into_text(),
                            ));
                            let marker = if *kind == MathType::DisplayMath {
                                "$$"
                            } else {
                                "$"
                            };
                            out.push_str(marker);
                            escape(out, tex);
                            out.push_str(marker);
                        }
                    }
                }
                Inline::RawInline(b)
                    if b.0.as_str().eq_ignore_ascii_case(FormatId::Rtf.as_str()) =>
                {
                    out.push_str(&b.1)
                }
                Inline::Span(b) => {
                    let (_, items) = &**b;
                    self.inlines(out, items, depth + 1)?
                }
                Inline::Cite(b) => {
                    let (_, items) = &**b;
                    self.inlines(out, items, depth + 1)?
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn link(&mut self, out: &mut String, items: &[Inline], url: &str, depth: usize) -> Result<()> {
        out.push_str("{\\field{\\*\\fldinst{HYPERLINK \"");
        escape(out, url);
        out.push_str("\"}}{\\fldrslt{\\ul\n");
        self.inlines(out, items, depth)?;
        out.push_str("\n}}}\n");
        Ok(())
    }

    fn toc(&mut self, blocks: &[Block]) -> Result<String> {
        let mut out = String::new();
        let mut levels = Vec::new();
        let mut containers = vec![blocks.iter()];
        while let Some(container) = containers.last_mut() {
            let Some(block) = container.next() else {
                containers.pop();
                continue;
            };
            if let Block::Div(b) = block {
                let (_, children) = &**b;
                containers.push(children.iter());
                continue;
            }
            if let Block::Header(b) = block
                && b.0 <= self.options.toc_depth
                && !b.1.has_class("unlisted")
            {
                let (level, attr, items) = &**b;
                let mut endings = 0;
                while levels.last().is_some_and(|previous| previous > level) {
                    levels.pop();
                    endings += 1;
                }
                if endings > 0 {
                    let start = out.len().saturating_sub("\\par}\n".len());
                    out.insert_str(start, &"\\sa180".repeat(endings));
                }
                if levels.last() != Some(level) {
                    levels.push(*level);
                }
                let indent = levels.len() * 360;
                let bullet = bullet(levels.len() - 1);
                {
                    weavon_data::push_wrap_u64(
                        &mut out,
                        "{\\pard \\ql \\f0 \\fs24 \\sa0 \\li",
                        (indent) as u64,
                        " \\fi-360 ",
                    );
                    out.push_str(bullet);
                    out.push_str("\\tx360\\tab ");
                }
                self.link(&mut out, items, &weavon_data::concat2("#", &attr.id), 0)?;
                out.push_str("\\par}\n");
            }
        }
        if !out.is_empty() {
            let start = out.len() - "\\par}\n".len();
            out.insert_str(start, &"\\sa180".repeat(levels.len()));
            out.pop();
        }
        Ok(out)
    }

    fn read_image_file(&mut self, url: &str, limit: usize) -> Result<Vec<u8>> {
        if url.starts_with('/')
            || Path::new(url).is_absolute()
            || self.context.state.resource_path.is_empty()
        {
            return self
                .context
                .read_file_limited(url, limit)
                .map_err(Into::into);
        }
        let mut last = None;
        for directory in self.context.state.resource_path.clone() {
            let candidate = if directory == "." || directory.is_empty() {
                url.to_owned()
            } else {
                let Some(joined) = Path::new(&directory).join(url).to_str().map(str::to_owned)
                else {
                    continue;
                };
                joined
            };
            match self.context.read_file_limited(&candidate, limit) {
                Ok(bytes) => return Ok(bytes),
                Err(err) => last = Some(err),
            }
        }
        Err(last
            .map(Into::into)
            .unwrap_or_else(|| Error::ResourceNotFound(url.into_text()).into()))
    }

    fn image(&mut self, out: &mut String, attr: &Attr, target: &Target) -> Result<()> {
        let max = self.context.limits.max_resource_size;
        let url = &target.url;
        let mode = self.context.compat_mode();
        let mut mime_src: Option<String> = None;
        let mut compat_file_uri = false;
        let owned;
        let bytes = if let Some(item) = self.context.media.get(url) {
            &item.contents
        } else {
            let mut missing_name = None;
            let result = if url.starts_with("data:") {
                decode_data_uri(url, max)
                    .map(|(_, bytes)| bytes)
                    .ok_or_else(|| Error::ResourceNotFound(url.clone()).into())
            } else {
                let resource = weavon_core::local_resource(url, mode);
                match &resource {
                    weavon_core::LocalResource::Path(name)
                    | weavon_core::LocalResource::FileUri { path: name, .. } => {
                        compat_file_uri = mode.is_compat()
                            && matches!(resource, weavon_core::LocalResource::FileUri { .. });
                        mime_src = Some(resource.mime_source(url, mode).to_owned());
                        let loaded =
                            self.read_image_file(name, usize::try_from(max).unwrap_or(usize::MAX));
                        if loaded.is_err() {
                            missing_name = Some(name.clone());
                        }
                        loaded
                    }
                    weavon_core::LocalResource::InvalidFileUri => {
                        Err(Error::ResourceNotFound(url.clone()).into())
                    }
                    weavon_core::LocalResource::InvalidScheme => {
                        self.context.report(LogMessage::http_error(
                            url,
                            url,
                            &weavon_core::invalid_scheme_message(url),
                        ));
                        image_placeholder(out, url);
                        return Ok(());
                    }
                }
            };
            owned = match result {
                Ok(bytes) => bytes,
                Err(_) => {
                    let reported = missing_name.as_deref().unwrap_or(url);
                    self.context
                        .report(LogMessage::resource_not_found(url, reported));
                    image_placeholder(out, url);
                    return Ok(());
                }
            };
            &owned
        };
        if bytes.len() as u64 > max {
            return Err(crate::app_err("The RTF picture size limit was exceeded.").into());
        }
        let effective_path = mime_src.as_deref().unwrap_or(url);
        if compat_file_uri && weavon_archive::mime::by_path(effective_path).is_none() {
            self.context
                .report(LogMessage::CouldNotDetermineMimeType(url.clone()));
            image_placeholder(out, url);
            return Ok(());
        }
        let (size, mime) = image_size_and_mime(bytes, Some(effective_path));
        let blip = match mime {
            Some("image/png") => "pngblip",
            Some("image/jpeg") => "jpegblip",
            _ => {
                self.context.report(LogMessage::CouldNotFetchResource(
                    url.clone(),
                    weavon_core::shared::text_from("image is not a jpeg or png"),
                ));
                image_placeholder(out, url);
                return Ok(());
            }
        };
        let (w, h) = size.unwrap_or((0, 0));
        let (dpi_x, dpi_y) = image_density(bytes).unwrap_or((72.0, 72.0));
        let intrinsic_w = f64::from(w) * 1440.0 / dpi_x;
        let intrinsic_h = f64::from(h) * 1440.0 / dpi_y;
        let width = dimension(attr.get("width"), self.options.dpi);
        let height = dimension(attr.get("height"), self.options.dpi);
        let (goal_w, goal_h) = match (width, height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * intrinsic_h / intrinsic_w),
            (None, Some(h)) => (h * intrinsic_w / intrinsic_h, h),
            (None, None) => (intrinsic_w, intrinsic_h),
        };
        let hex_size = bytes
            .len()
            .checked_mul(2)
            .ok_or_else(|| crate::app_err("The RTF picture size limit was exceeded."))?;
        out.try_reserve(hex_size)
            .map_err(|_| crate::app_err("Cannot allocate the RTF picture."))?;
        {
            (out).push_str("{\\pict\\");
            (out).push_str(blip);
            weavon_data::push_wrap_u64(out, "\\picw", u64::from(w), "\\pich");
            weavon_data::push_u64(out, u64::from(h));
            weavon_data::push_wrap_i64(
                out,
                "\\picwgoal",
                goal_w.round_ties_even() as i64,
                "\\pichgoal",
            );
            weavon_data::push_i64(out, goal_h.round_ties_even() as i64);
            (out).push(' ');
        }
        for chunk in bytes.chunks(512) {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let mut digits = [[0; 2]; 512];
            for (pair, byte) in digits.iter_mut().zip(chunk) {
                *pair = [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]];
            }
            let digits = digits.as_flattened().get(..2 * chunk.len());
            out.push_str(std::str::from_utf8(digits.unwrap_or_default()).unwrap_or_default());
        }
        out.push('}');
        Ok(())
    }
}

/// The bytes that `escape` does not copy.
static ESCAPED: [bool; 256] = {
    let mut table = [false; 256];
    let mut byte = 0;
    while byte < table.len() {
        table[byte] = byte >= 128 || matches!(byte as u8, b'\t' | b'\n' | b'\\' | b'{' | b'}');
        byte += 1;
    }
    table
};

pub(crate) fn escape(out: &mut String, mut text: &str) {
    loop {
        let end = text.bytes().position(|byte| ESCAPED[usize::from(byte)]);
        let (run, rest) = text.split_at(end.unwrap_or(text.len()));
        out.push_str(run);
        let mut rest = rest.chars();
        let Some(character) = rest.next() else {
            return;
        };
        text = rest.as_str();
        let fallback = match character {
            '\t' => {
                out.push_str("\\tab ");
                continue;
            }
            '\n' => {
                out.push_str("\\line\n");
                continue;
            }
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(character);
                continue;
            }
            '‘' | '’' => "'",
            '“' | '”' => "\"",
            '–' | '—' => "-",
            _ => " ?",
        };
        for unit in character.encode_utf16(&mut [0; 2]) {
            weavon_data::push_wrap_u64(out, "\\u", u64::from(*unit), fallback);
        }
    }
}

fn image_placeholder(out: &mut String, url: &str) {
    out.push_str("{\\cf1 [image: ");
    escape(out, url);
    out.push_str("]\\cf0}");
}

fn dimension(value: Option<&str>, dpi: i64) -> Option<f64> {
    let value = value?.trim();
    let end = value
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(value.len());
    let number = weavon_data::parse_f64(weavon_core::shared::str_to(value, end))?;
    let factor = match weavon_core::shared::str_from(value, end) {
        "in" => 1440.0,
        "cm" => 1440.0 / 2.54,
        "mm" => 1440.0 / 25.4,
        "pt" => 20.0,
        "pc" => 240.0,
        "" | "px" if dpi > 0 => 1440.0 / dpi as f64,
        _ => return None,
    };
    Some(number * factor)
}

fn image_density(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.starts_with(b"\xff\xd8\xff\xe0") && bytes.get(6..11) == Some(b"JFIF\0") {
        let unit = *bytes.get(13)?;
        let x = f64::from(u16::from_be_bytes(bytes.get(14..16)?.try_into().ok()?));
        let y = f64::from(u16::from_be_bytes(bytes.get(16..18)?.try_into().ok()?));
        if x > 0.0 && y > 0.0 {
            return match unit {
                1 => Some((x, y)),
                2 => Some((x * 2.54, y * 2.54)),
                _ => None,
            };
        }
    }
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut chunks = bytes.get(8..)?;
    while chunks.len() >= 12 {
        let size = u32::from_be_bytes(chunks.get(..4)?.try_into().ok()?) as usize;
        if chunks.get(4..8) == Some(b"pHYs") && size == 9 && chunks.get(16) == Some(&1) {
            let x = u32::from_be_bytes(chunks.get(8..12)?.try_into().ok()?);
            let y = u32::from_be_bytes(chunks.get(12..16)?.try_into().ok()?);
            if x > 0 && y > 0 {
                return Some((f64::from(x) * 0.0254, f64::from(y) * 0.0254));
            }
        }
        chunks = chunks.get(size.checked_add(12)?..)?;
    }
    None
}
