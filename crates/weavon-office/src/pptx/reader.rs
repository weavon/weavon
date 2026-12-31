use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::IntoText as _;

use crate::CrateResult as Result;
use crate::chart_table::{CHART, chart_block, paragraph_text};
use crate::gather::Gather as _;
use weavon_archive::media::{image_size_and_mime, sanitize_media_path};
use weavon_archive::xml::XmlElement;
use weavon_ast::{Alignment, Attr, Block, Cell, ColWidth, Inline, Pandoc, Row, Target};
use weavon_core::{
    BinaryReader, Context, Extension, MediaItem, OfficeFamily, OfficeShadow, ReaderOptions,
    SlideShadow, SourcePackage,
};

use crate::package::{
    A, P, Package, RelIndex, internal_target, rel_attr, rel_index, rel_kind, table,
};

use weavon_core::Diagnostic;
use weavon_scene::{DocSettings, Family, SceneBuilder, SceneContext as _};

mod bullets;
mod from_xml;
mod rich;
mod to_scene;

use bullets::{Bullets, Design};
use rich::RichText;

const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
const TABLE: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";

pub(crate) struct PptxReader;

impl BinaryReader for PptxReader {
    fn read(
        &self,
        bytes: &[u8],
        options: &ReaderOptions,
        context: &mut Context,
    ) -> weavon_core::Result<Pandoc> {
        read_pptx_inner(bytes, options, context).map_err(Into::into)
    }
}

fn read_pptx_inner(bytes: &[u8], options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
    let native = context.compat_mode().is_native();
    let mut original = Package::open(bytes, context, "PPTX")?;
    let preserve_shadow = context.preserve_office_shadow();
    let source = if preserve_shadow {
        context.set_office_shadow(None);
        let names: Vec<_> = original
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .gather();
        let mut entries = BTreeMap::new();
        for name in names {
            context.check_deadline()?;
            let bytes = original.read(&name)?;
            entries.insert(name, bytes);
        }
        Some(Arc::new(SourcePackage { entries }))
    } else {
        None
    };
    let mut package = original;
    let mut shadow = source.as_ref().map(|source| {
        package = Package::from_shadow(source, context);
        OfficeShadow::new(OfficeFamily::Pptx, Arc::clone(source))
    });
    let root = package.relationships("")?;
    let part = root
        .iter()
        .find(|rel| rel_kind(rel, "officeDocument"))
        .and_then(|rel| internal_target("", rel))
        .unwrap_or_else(|| "ppt/presentation.xml".into());
    let presentation = package.xml(&part)?;
    let rels = rel_index(package.relationships(&part)?);
    let mut paths = Vec::new();
    if let Some(list) = presentation.root.child(P, "sldIdLst") {
        for slide in list.children_ns(P, "sldId") {
            let target = rel_attr(slide, "id")
                .and_then(|id| rels.get(id))
                .and_then(|rel| internal_target(&part, rel))
                .ok_or_else(|| package.error("Invalid slide relationship"))?;
            paths.push(target);
        }
    }
    let slide_numbers: Vec<(String, usize)> = paths
        .iter()
        .enumerate()
        .map(|(index, path)| (path.clone(), index + 1))
        .collect();
    let mut reader = SlideReader {
        package,
        context,
        media: Vec::new(),
        used_cells: 0,
        groups: true,
        native,
        preserve_shadow,
        include_hidden: !native
            || preserve_shadow
            || options.extensions.contains(Extension::XHidden),
        include_notes: !native || preserve_shadow || options.extensions.contains(Extension::XNotes),
        slide_numbers: Rc::new(slide_numbers),
        designs: Vec::new(),
    };
    let mut blocks = Vec::new();
    let max_guides = if reader.context.is_sandboxed() {
        16_384
    } else {
        weavon_pptx_scene::Limits::DEFAULT_MAX_GUIDES
    };
    let mut capture =
        if reader.context.capture_scene() && !options.extensions.contains(Extension::XNotes) {
            Some(from_xml::begin(
                &mut reader,
                &part,
                &presentation.root,
                &paths,
                max_guides,
            )?)
        } else {
            None
        };
    for (number, path) in paths.iter().enumerate() {
        reader.context.check_deadline()?;
        let slide = reader.slide(path, number + 1, &mut blocks, capture.as_mut())?;
        if let (Some(shadow), Some(slide)) = (&mut shadow, slide) {
            shadow.push_slide(slide);
        }
    }
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    reader.context.set_scene(None);
    if let Some(capture) = capture {
        let max_bytes = reader.context.conversion_limits().max_xml_memory;
        let limits = weavon_pptx_scene::Limits {
            max_bytes,
            max_guides,
            ..Default::default()
        };
        let mut timed_out = false;
        let result = weavon_pptx_scene::lower_checked(&capture.deck, &limits, &mut || {
            let ok = reader.context.check_deadline().is_ok();
            if !ok {
                timed_out = true;
            }
            ok
        });
        drop(capture);
        if timed_out {
            reader.context.check_deadline()?;
        }
        match result {
            Ok(lowered) => {
                for warning in lowered.warnings {
                    reader
                        .context
                        .emit_diagnostic(Diagnostic::warning(warning.kind.name(), warning.detail));
                }
                let mut builder =
                    SceneBuilder::new(Family::Pptx, DocSettings::default(), max_bytes);
                match to_scene::add(&mut builder, &lowered.scene) {
                    Ok(()) => {
                        drop(lowered.scene);
                        let built = builder.finish(&doc);
                        for warning in built.warnings {
                            reader.context.emit_diagnostic(Diagnostic::warning(
                                warning.name,
                                warning.detail.to_string(),
                            ));
                        }
                        for error in built.faults {
                            reader.context.emit_diagnostic(Diagnostic::warning(
                                "pptx-scene-layout",
                                error.to_string(),
                            ));
                        }
                        if built.scene.mirror().is_empty() && !doc.blocks.is_empty() {
                            reader.context.emit_diagnostic(Diagnostic::warning(
                                "pptx-scene-budget",
                                "The slide layout exceeds the document memory limit.",
                            ));
                        } else {
                            reader.context.set_scene(Some(Arc::new(built.scene)));
                        }
                    }
                    Err(error) => reader.context.emit_diagnostic(Diagnostic::warning(
                        "pptx-scene-layout",
                        error.to_string(),
                    )),
                }
            }
            Err(error) => reader
                .context
                .emit_diagnostic(Diagnostic::warning("pptx-scene-budget", error.to_string())),
        }
    }
    if let Some(mut shadow) = shadow {
        shadow.keep_archive(bytes);
        context.set_office_shadow(Some(shadow));
    }
    Ok(doc)
}

struct SlideReader<'a, 'b> {
    package: Package<'a>,
    context: &'b mut Context,
    media: Vec<(String, String)>,
    used_cells: usize,
    /// Native mode reads the shapes of a group (`p:grpSp`).
    groups: bool,
    native: bool,
    preserve_shadow: bool,
    include_hidden: bool,
    include_notes: bool,
    /// The slide number for each slide part, for slide-jump links.
    slide_numbers: Rc<Vec<(String, usize)>>,
    /// The designs that compat mode has read, by the path of the layout.
    designs: Vec<(String, Option<Rc<Design>>)>,
}

impl SlideReader<'_, '_> {
    /// Returns the native-mode text reader for the slide part `path`.
    fn rich<'r>(
        &self,
        path: &'r str,
        rels: Option<&'r RelIndex>,
        slides: &'r [(String, usize)],
    ) -> RichText<'r> {
        RichText {
            path,
            rels,
            slides,
            max_depth: self.context.limits.max_nesting_depth,
            native: self.native,
            shape_link: None,
        }
    }

    #[cold]
    #[inline(never)]
    fn emit_omitted(&mut self, number: usize, suffix: &str) {
        let mut msg = String::with_capacity(12 + suffix.len());
        msg.push_str("Slide ");
        weavon_data::push_u64(&mut msg, number as u64);
        msg.push_str(suffix);
        self.context
            .emit_diagnostic(weavon_core::Diagnostic::info("I_OMITTED_BY_OPTION", msg));
    }

    fn slide(
        &mut self,
        path: &str,
        number: usize,
        output: &mut Vec<Block>,
        capture: Option<&mut from_xml::Reader<'_>>,
    ) -> Result<Option<SlideShadow>> {
        let xml = self.package.xml(path)?;
        if let Some(capture) = capture {
            capture.slide(self, path, &xml.root)?;
        }
        let show = xml.root.attr_unqualified("show");
        let hidden = show == Some("0") || (self.native && show == Some("false"));
        if hidden && !self.include_hidden {
            if self.native && !self.preserve_shadow {
                self.emit_omitted(number, " was omitted because it is hidden.");
            }
            return Ok(None);
        }
        let tree = xml
            .root
            .child(P, "cSld")
            .and_then(|slide| slide.child(P, "spTree"));
        if tree.is_none() && !self.native {
            return Ok(None);
        }
        let rels = rel_index(self.package.relationships(path)?);
        let related = |kind| {
            rels.values()
                .find(|rel| rel_kind(rel, kind))
                .and_then(|rel| internal_target(path, rel))
        };
        let layout_path = related("slideLayout");
        let design = match &layout_path {
            Some(path) if !self.native => self.design(path)?,
            _ => None,
        };
        let layout = layout_path
            .as_ref()
            .filter(|_| self.native)
            .map(|path| self.package.xml(path))
            .transpose()?;
        let layout_name = layout
            .as_ref()
            .and_then(|layout| layout.root.child(P, "cSld"))
            .and_then(|slide| slide.attr_unqualified("name"));
        let slides = Rc::clone(&self.slide_numbers);
        let title = tree
            .and_then(|tree| tree.children_ns(P, "sp").find(|shape| is_title(shape)))
            .and_then(|shape| {
                let rich = self.rich(path, Some(&rels), &slides).with_shape_link(shape);
                Some(rich.line(shape.child(P, "txBody")?))
            })
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| {
                if self.native {
                    vec![Inline::Str(weavon_core::shared::text_owned(
                        weavon_data::prefix_u64("Slide ", (number) as u64),
                    ))]
                } else {
                    vec![
                        Inline::Str(weavon_core::shared::text_from("Slide")),
                        Inline::Space,
                        Inline::Str(weavon_core::shared::text_owned(number.to_string())),
                    ]
                }
            });
        let classes = if hidden {
            vec![weavon_core::shared::text_from("hidden")]
        } else {
            Vec::new()
        };
        let start = output.len();
        output.push(Block::header(
            2,
            Attr::new(
                weavon_data::prefix_u64("slide-", (number) as u64),
                classes,
                layout_name
                    .into_iter()
                    .map(|name| {
                        (
                            weavon_core::shared::text_from("layout"),
                            weavon_core::shared::text_from(name),
                        )
                    })
                    .collect(),
            ),
            title,
        ));
        if let Some(tree) = tree {
            self.shapes(path, &rels, tree, design.as_deref(), output)?;
        }
        let notes_path = related("notesSlide");
        if !self.include_notes
            && self.native
            && !self.preserve_shadow
            && let Some(path) = &notes_path
            && let Ok(parsed) = self.package.xml(path)
            && notes_slide_has_text(&parsed.root)
        {
            self.emit_omitted(number, " speaker notes were omitted by default.");
        }
        if self.include_notes
            && let Some(path) = &notes_path
        {
            let parsed = self.package.xml(path)?;
            let notes_rels = if self.native {
                Some(rel_index(self.package.relationships(path)?))
            } else {
                None
            };
            let mut content = Vec::new();
            if let Some(tree) = parsed
                .root
                .child(P, "cSld")
                .and_then(|slide| slide.child(P, "spTree"))
            {
                for shape in tree.children_ns(P, "sp").filter(|shape| {
                    placeholder(shape).and_then(|ph| ph.attr_unqualified("type")) == Some("body")
                }) {
                    if let Some(body) = shape.child(P, "txBody") {
                        self.rich(path, notes_rels.as_ref(), &slides)
                            .with_shape_link(shape)
                            .body(body, &Bullets::default(), &mut content);
                    }
                }
            }
            let has_nonempty_notes = content
                .iter()
                .any(|block| !matches!(block, Block::Para(inlines) if inlines.is_empty()));
            if has_nonempty_notes || self.native {
                output.push(Block::div(
                    Attr::new("", vec![weavon_core::shared::text_from("notes")], vec![]),
                    content,
                ));
            }
        }
        if !self.native {
            return Ok(None);
        }
        Ok(self.preserve_shadow.then(|| SlideShadow {
            layout_name: layout_name.map(Into::into),
            layout_path: layout_path.map(Into::into),
            notes_path: notes_path.map(Into::into),
            content_hash: Some(OfficeShadow::hash_blocks(
                output.get(start..).unwrap_or_default(),
            )),
        }))
    }

    /// Reads a layout and its master once for all slides that use them.
    fn design(&mut self, path: &str) -> Result<Option<Rc<Design>>> {
        if let Some((_, design)) = self.designs.iter().find(|(known, _)| known == path) {
            return Ok(design.clone());
        }
        let design = match self.package.optional_xml(path)? {
            Some(layout) => {
                let master = (self.package.relationships(path)?.iter())
                    .find(|rel| rel_kind(rel, "slideMaster"))
                    .and_then(|rel| internal_target(path, rel));
                let master = match master {
                    Some(master) => self.package.optional_xml(&master)?,
                    None => None,
                };
                Some(Rc::new(Design { layout, master }))
            }
            None => None,
        };
        self.designs.push((path.to_owned(), design.clone()));
        Ok(design)
    }

    /// Reads the shapes of `tree` in document order.
    ///
    /// Native mode also reads the shapes in each group shape `p:grpSp`, at
    /// each level of nesting. Compat mode ignores group shapes, as Pandoc
    /// does. A stack of open groups replaces recursion, so that deep nesting
    /// cannot overflow a small thread stack. The XML limits bound the depth.
    fn shapes(
        &mut self,
        path: &str,
        rels: &RelIndex,
        tree: &XmlElement,
        design: Option<&Design>,
        output: &mut Vec<Block>,
    ) -> Result<()> {
        let groups = self.groups;
        let native = self.native;
        let slides = Rc::clone(&self.slide_numbers);
        let mut multi_column = false;
        if native {
            let mut first_slot: Option<&str> = None;
            'slots: for shape in tree.elements() {
                if let Some(chosen) = rich::chosen_shapes(shape) {
                    for el in chosen.elements() {
                        if let Some(s) = body_slot(el) {
                            if let Some(prev) = first_slot {
                                if prev != s {
                                    multi_column = true;
                                    break 'slots;
                                }
                            } else {
                                first_slot = Some(s);
                            }
                        }
                    }
                } else if let Some(s) = body_slot(shape) {
                    if let Some(prev) = first_slot {
                        if prev != s {
                            multi_column = true;
                            break 'slots;
                        }
                    } else {
                        first_slot = Some(s);
                    }
                }
            }
        }
        let mut columns: Vec<Vec<Block>> = Vec::new();
        let mut column_indices: Vec<(&str, usize)> = Vec::new();
        let mut column_position = None;
        let mut open = vec![tree.elements()];
        while let Some(children) = open.last_mut() {
            let Some(shape) = children.next() else {
                open.pop();
                continue;
            };
            if let Some(chosen) = rich::chosen_shapes(shape) {
                open.push(chosen.elements());
                continue;
            }
            if shape.name.ns.as_deref() != Some(P) {
                continue;
            }
            let target = if let Some(slot) = multi_column.then(|| body_slot(shape)).flatten() {
                column_position.get_or_insert(output.len());
                let index =
                    if let Some(&(_, idx)) = column_indices.iter().find(|&&(s, _)| s == slot) {
                        idx
                    } else {
                        let idx = columns.len();
                        columns.push(Vec::new());
                        column_indices.push((slot, idx));
                        idx
                    };
                columns.at_mut(index)
            } else {
                &mut *output
            };
            match shape.name.local.as_str() {
                "grpSp" if groups => open.push(shape.elements()),
                "sp" if !is_title(shape) && !is_auxiliary_placeholder(shape, native) => {
                    if let Some(body) = shape.child(P, "txBody") {
                        let bullets = if native {
                            Bullets::all(is_body_placeholder(shape))
                        } else {
                            Bullets::inherited(shape, body, design)
                        };
                        self.rich(path, Some(rels), &slides)
                            .with_shape_link(shape)
                            .body(body, &bullets, target);
                    }
                }
                "pic" => {
                    if let Some(image) = self.image(path, rels, shape)? {
                        target.push(Block::Para(vec![image]));
                    }
                }
                "graphicFrame" => {
                    let Some(data) = shape
                        .child(A, "graphic")
                        .and_then(|g| g.child(A, "graphicData"))
                    else {
                        continue;
                    };
                    let uri = data.attr_unqualified("uri");
                    if let Some(table) = data.child(A, "tbl")
                        && (native || uri == Some(TABLE))
                    {
                        let rich = self.rich(path, Some(rels), &slides);
                        let block = self.read_table(table, &rich)?;
                        target.push(block);
                        continue;
                    }
                    let read =
                        if uri == Some(DGM) || (native && data.child(DGM, "relIds").is_some()) {
                            self.diagram(path, rels, data)?
                        } else if native || uri == Some(CHART) {
                            self.chart(path, rels, data)?
                                .ok_or_else(|| weavon_ast::join_text!("Graphic: other: ", CHART))
                        } else {
                            Err(match uri {
                                Some(TABLE) => continue,
                                Some(uri) => weavon_ast::join_text!("Graphic: other: ", uri),
                                None => "Graphic: no-uri".to_owned(),
                            })
                        };
                    match read {
                        Ok(block) => target.push(block),
                        Err(note) if !native => target.push(Block::Para(vec![Inline::Str(
                            weavon_ast::join_text!("[", note, "]").into_text(),
                        )])),
                        Err(_) => {}
                    }
                }
                _ => {}
            }
        }
        if let Some(position) = column_position {
            output.insert_at(
                position,
                Block::div(
                    Attr::new("", vec![weavon_core::shared::text_from("columns")], vec![]),
                    columns
                        .into_iter()
                        .map(|blocks| {
                            Block::div(
                                Attr::new(
                                    "",
                                    vec![weavon_core::shared::text_from("column")],
                                    vec![],
                                ),
                                blocks,
                            )
                        })
                        .collect(),
                ),
            );
        }
        Ok(())
    }

    fn media_part(&mut self, part: String) -> Result<String> {
        let url = if let Some((_, name)) = self.media.iter().find(|(k, _)| k == &part) {
            name.clone()
        } else {
            let contents = self.package.read(&part)?;
            if contents.len() as u64 > self.context.limits.max_resource_size {
                return Err(crate::BoxError::from(
                    self.package.error("Image exceeds the resource limit"),
                ));
            }
            let (_, mime) = image_size_and_mime(&contents, Some(&part));
            let name = sanitize_media_path(&part, &contents);
            self.context.media.insert(
                name.clone(),
                MediaItem {
                    mime_type: weavon_core::shared::text_from(
                        mime.unwrap_or("application/octet-stream"),
                    ),
                    contents,
                },
            );
            self.media.push((part, name.to_string()));
            name.into_string()
        };
        Ok(url)
    }

    fn image(&mut self, path: &str, rels: &RelIndex, shape: &XmlElement) -> Result<Option<Inline>> {
        let Some(rel) = shape
            .child(P, "blipFill")
            .and_then(|fill| fill.child(A, "blip"))
            .and_then(|blip| rel_attr(blip, "embed"))
            .and_then(|id| rels.get(id))
        else {
            return Ok(None);
        };
        let Some(part) = internal_target(path, rel) else {
            return Ok(None);
        };
        let url = self.media_part(part)?;
        let properties = shape
            .child(P, "nvPicPr")
            .and_then(|props| props.child(P, "cNvPr"));
        let title = properties
            .and_then(|props| props.attr_unqualified("name"))
            .unwrap_or_default();
        let alt = properties
            .and_then(|props| props.attr_unqualified("descr"))
            .filter(|text| !text.is_empty())
            .map_or_else(Vec::new, |text| vec![Inline::Str(text.into_text())]);
        Ok(Some(Inline::image(
            Attr::default(),
            alt,
            Target::new(url, title),
        )))
    }

    fn read_table(&mut self, element: &XmlElement, rich: &RichText<'_>) -> Result<Block> {
        let grid_width = element
            .child(A, "tblGrid")
            .map_or(0, |grid| grid.children_ns(A, "gridCol").count());
        let mut width = grid_width;
        let mut height = 0usize;
        let mut real_cells = 0usize;
        for row in element.children_ns(A, "tr") {
            height += 1;
            let count = row.children_ns(A, "tc").count();
            real_cells += count;
            width = width.max(count);
        }
        self.used_cells = height
            .max(1)
            .checked_mul(width)
            .and_then(|area| area.checked_sub(real_cells))
            .and_then(|padding| self.used_cells.checked_add(padding))
            .filter(|total| *total <= self.context.limits.max_table_cells)
            .ok_or_else(|| self.package.error("Table exceeds the cell limit"))?;
        let mut rows = Vec::new();
        // In Pandoc a header cell ends with the header. Each column has the
        // number of rows that its header cell covers in the file.
        let mut head_spans = vec![1; if self.native { 0 } else { width }];
        for (index, row) in element.children_ns(A, "tr").enumerate() {
            let mut cells = Vec::new();
            for (column, cell) in row.children_ns(A, "tc").enumerate() {
                let mut row_span = cell_span(cell, "rowSpan", height);
                let col_span = cell_span(cell, "gridSpan", width);
                if !self.native && index == 0 && row_span > 1 {
                    let covered = head_spans.iter_mut().skip(column);
                    covered
                        .take(col_span as usize)
                        .for_each(|span| *span = row_span);
                    row_span = 1;
                } else if index > 0
                    && head_spans
                        .get(column)
                        .is_some_and(|span| *span > index as i64)
                {
                    cells.push(Cell {
                        content: vec![Block::Plain(Vec::new())],
                        ..Cell::default()
                    });
                    continue;
                }
                if matches!(cell.attr_unqualified("hMerge"), Some("1" | "true"))
                    || matches!(cell.attr_unqualified("vMerge"), Some("1" | "true"))
                {
                    continue;
                }
                let body = cell.child(A, "txBody");
                cells.push(Cell {
                    col_span,
                    row_span,
                    align: body
                        .filter(|_| self.native)
                        .map_or(Alignment::AlignDefault, cell_alignment),
                    content: body.map_or_else(Vec::new, |body| rich.cell(body)),
                    ..Cell::default()
                });
            }
            rows.push(Row {
                cells,
                ..Row::default()
            });
        }
        let mut block = table(width, rows);
        if self.native
            && let Some(properties) = element.child(A, "tblPr")
            && !matches!(properties.attr_unqualified("firstRow"), Some("1" | "true"))
            && let Block::Table(table) = &mut block
            && let Some(body) = table.bodies.first_mut()
            && let Some(row) = table.head.rows.pop()
        {
            body.body.insert(0, row);
        }
        if self.native
            && let Block::Table(value) = &mut block
            && let Some(grid) = element.child(A, "tblGrid")
        {
            let sizes: Vec<_> = grid
                .children_ns(A, "gridCol")
                .map(|col| {
                    col.attr_unqualified("w")
                        .and_then(weavon_data::parse_u32)
                        .unwrap_or_default()
                })
                .gather();
            let total: f64 = sizes.iter().map(|w| f64::from(*w)).sum();
            for (spec, size) in value
                .col_specs
                .iter_mut()
                .zip(sizes)
                .filter(|(_, size)| *size > 0)
            {
                spec.width = ColWidth::ColWidth(f64::from(size) / total);
            }
        }
        Ok(block)
    }

    fn chart(&mut self, path: &str, rels: &RelIndex, data: &XmlElement) -> Result<Option<Block>> {
        let part = data
            .child(CHART, "chart")
            .and_then(|chart| rel_attr(chart, "id"))
            .and_then(|id| rels.get(id))
            .and_then(|rel| internal_target(path, rel));
        let Some(part) = part else {
            return Ok(None);
        };
        let Some(document) = self.package.optional_xml(&part)? else {
            return Ok(None);
        };
        chart_block(&document.root, |cells| {
            self.used_cells = (self.used_cells.checked_add(cells))
                .filter(|total| *total <= self.context.limits.max_table_cells)
                .ok_or_else(|| self.package.error("Table exceeds the cell limit"))?;
            Ok(())
        })
    }

    /// Finds a part of a diagram by the attribute `name` of its `relIds`. The
    /// error is the note that Pandoc puts in place of the diagram.
    fn diagram_part(
        &self,
        path: &str,
        rels: &RelIndex,
        ids: &XmlElement,
        name: &str,
    ) -> std::result::Result<String, String> {
        let Some(id) = rel_attr(ids, name) else {
            return Err("Graphic: diagram-missing-rels".to_owned());
        };
        let part = (rels.get(id).and_then(|rel| internal_target(path, rel))).ok_or_else(|| {
            weavon_ast::join_text!("Diagram parse error: Relationship not found: ", id)
        })?;
        if self.package.contains(&part) {
            Ok(part)
        } else {
            Err(weavon_ast::join_text!(
                "Diagram parse error: File not found in archive: ",
                part
            ))
        }
    }

    /// Reads a SmartArt diagram, or returns the note that Pandoc puts in its place.
    fn diagram(
        &mut self,
        path: &str,
        rels: &RelIndex,
        frame: &XmlElement,
    ) -> Result<std::result::Result<Block, String>> {
        let Some(ids) = frame.child(DGM, "relIds") else {
            return Ok(Err("Graphic: diagram-no-relIds".to_owned()));
        };
        let data = match self.diagram_part(path, rels, ids, "dm") {
            Ok(data) => data,
            Err(note) => return Ok(Err(note)),
        };
        let layout = match self.diagram_part(path, rels, ids, "lo") {
            Ok(part) => Some(part),
            Err(_) if self.native => None,
            Err(note) => return Ok(Err(note)),
        };
        let doc = self.package.xml(&data)?;
        let layout = match layout {
            Some(path) => self
                .package
                .xml(&path)?
                .root
                .attr_unqualified("uniqueId")
                .and_then(|id| id.rsplit('/').next())
                .unwrap_or_default()
                .to_owned(),
            None => String::new(),
        };
        if doc.root.child(DGM, "ptLst").is_none() {
            return Ok(Err("Diagram parse error: Missing dgm:ptLst".to_owned()));
        }
        let mut text: Vec<(&str, Vec<Inline>)> = Vec::new();
        let mut root = None;
        if let Some(list) = doc.root.child(DGM, "ptLst") {
            for pt in list.children_ns(DGM, "pt") {
                let Some(id) = pt.attr_unqualified("modelId") else {
                    continue;
                };
                match pt.attr_unqualified("type").unwrap_or("node") {
                    "doc" => root = Some(id),
                    "node" => {
                        if let Some(body) = pt.child(DGM, "t") {
                            let val = body_words(body);
                            if let Some((_, slot)) = text.iter_mut().find(|(k, _)| *k == id) {
                                *slot = val;
                            } else {
                                text.push((id, val));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let Some(root) = root else {
            return Ok(Err("Diagram parse error: No document node found".to_owned()));
        };
        let mut children: Vec<(&str, Vec<&str>)> = Vec::new();
        if let Some(list) = doc.root.child(DGM, "cxnLst") {
            for edge in list.children_ns(DGM, "cxn") {
                let is_parent_edge = if self.native {
                    edge.attr_unqualified("type").unwrap_or("parOf") == "parOf"
                } else {
                    edge.attr_unqualified("type").is_none()
                };
                if is_parent_edge
                    && let (Some(from), Some(to)) = (
                        edge.attr_unqualified("srcId"),
                        edge.attr_unqualified("destId"),
                    )
                {
                    if let Some((_, list)) = children.iter_mut().find(|(k, _)| *k == from) {
                        list.push(to);
                    } else {
                        children.push((from, vec![to]));
                    }
                }
            }
        }
        let mut blocks = Vec::new();
        let mut seen: Vec<&str> = Vec::new();
        if let Some((_, root_children)) = children.iter().find(|&&(k, _)| k == root) {
            for &id in root_children {
                if seen.contains(&id) {
                    continue;
                }
                seen.push(id);
                let words = |id| {
                    text.iter()
                        .find(|&&(k, _)| k == id)
                        .map_or(&[][..], |(_, words)| words.as_slice())
                };
                let mut has_children = false;
                let mut items = Vec::new();
                if let Some((_, sub_children)) = children.iter().find(|&&(k, _)| k == id) {
                    for &child_id in sub_children {
                        if seen.contains(&child_id) {
                            continue;
                        }
                        seen.push(child_id);
                        has_children = true;
                        let item = words(child_id);
                        if !item.is_empty() {
                            items.push(vec![Block::Plain(item.to_vec())]);
                        }
                    }
                }
                let title = words(id);
                if !self.native && (!has_children || title.is_empty()) {
                    continue;
                }
                if !title.is_empty() {
                    blocks.push(Block::Para(vec![Inline::Strong(title.to_vec())]));
                }
                if !items.is_empty() {
                    blocks.push(Block::BulletList(items));
                }
            }
        }
        Ok(Ok(Block::div(
            Attr::new(
                "",
                vec![
                    weavon_core::shared::text_from("smartart"),
                    weavon_core::shared::text_owned(layout.clone()),
                ],
                vec![(
                    weavon_core::shared::text_from("layout"),
                    weavon_core::shared::text_owned(layout),
                )],
            ),
            blocks,
        )))
    }
}

fn body_words(body: &XmlElement) -> Vec<Inline> {
    let text = body
        .children_ns(A, "p")
        .map(paragraph_text)
        .gather()
        .join(" ");
    weavon_core::shared::ascii_words_to_inlines(&text)
}

fn cell_alignment(body: &XmlElement) -> Alignment {
    let alignment = |paragraph: &XmlElement| match paragraph
        .child(A, "pPr")
        .and_then(|props| props.attr_unqualified("algn"))
    {
        Some("l") => Alignment::AlignLeft,
        Some("ctr") => Alignment::AlignCenter,
        Some("r") => Alignment::AlignRight,
        _ => Alignment::AlignDefault,
    };
    let mut paragraphs = body.children_ns(A, "p");
    let first = paragraphs.next().map_or(Alignment::AlignDefault, alignment);
    // The document tree can only hold one alignment per cell.
    if first != Alignment::AlignDefault && paragraphs.all(|para| alignment(para) == first) {
        first
    } else {
        Alignment::AlignDefault
    }
}

fn cell_span(cell: &XmlElement, name: &str, limit: usize) -> i64 {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX).max(1);
    cell.attr_unqualified(name)
        .and_then(weavon_data::parse_i64)
        .unwrap_or(1)
        .clamp(1, limit)
}

fn placeholder(shape: &XmlElement) -> Option<&XmlElement> {
    let properties = weavon_ast::match_name! { shape.name.local.as_str(),
        "sp" => "nvSpPr",
        "pic" => "nvPicPr",
        "graphicFrame" => "nvGraphicFramePr",
        _ => return None,
    };
    shape.child(P, properties)?.child(P, "nvPr")?.child(P, "ph")
}

fn body_slot(shape: &XmlElement) -> Option<&str> {
    let ph = placeholder(shape)?;
    match ph.attr_unqualified("type") {
        Some("body" | "obj" | "pic" | "tbl") => Some(ph.attr_unqualified("idx").unwrap_or("0")),
        None => ph.attr_unqualified("idx"),
        _ => None,
    }
}

/// Returns `true` for a body placeholder: its paragraphs inherit the bullets
/// of the layout.
fn is_body_placeholder(shape: &XmlElement) -> bool {
    placeholder(shape)
        .is_some_and(|ph| matches!(ph.attr_unqualified("type"), None | Some("body" | "obj")))
}

/// Returns `true` for a placeholder that is not part of the content of the
/// slide. Pandoc reads the text of a header, footer and date.
fn is_auxiliary_placeholder(shape: &XmlElement, native: bool) -> bool {
    match placeholder(shape).and_then(|ph| ph.attr_unqualified("type")) {
        Some("sldNum") => true,
        Some("ftr" | "hdr" | "dt") => native,
        _ => false,
    }
}

fn is_title(shape: &XmlElement) -> bool {
    matches!(
        shape
            .child(P, "nvSpPr")
            .and_then(|props| props.child(P, "nvPr"))
            .and_then(|props| props.child(P, "ph"))
            .and_then(|ph| ph.attr_unqualified("type")),
        Some("title" | "ctrTitle")
    )
}

#[cold]
#[inline(never)]
fn notes_slide_has_text(root: &XmlElement) -> bool {
    root.child(P, "cSld")
        .and_then(|slide| slide.child(P, "spTree"))
        .is_some_and(|tree| {
            tree.children_ns(P, "sp")
                .filter(|shape| {
                    placeholder(shape).and_then(|ph| ph.attr_unqualified("type")) == Some("body")
                })
                .filter_map(|shape| shape.child(P, "txBody"))
                .any(|body| !body.all_text().trim().is_empty())
        })
}
