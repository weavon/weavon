//! Reads the page setup, the headers and the footers of a reference document.

use super::format::{self, ThemeFonts, length, number, signed};
use super::{LikeError, LikeLoss, StoryPart, of_part};
use crate::model::{
    Anchor, AnchorBase, AnchorPlace, AnchorPosition, Block, BreakKind, Cell, CellProps, Column,
    ColumnLayout, Columns, Field, Grid, GridKind, HeaderSet, ImageFormat, Inline, LineGrid,
    Margins, Media, MediaIx, NumberFormat, PageNumbers, PageSize, Paragraph, Picture, Placement,
    Role, Row, Run, SectionProps, SectionStart, StyleId, TabKind, TabLeader, TabStop, Table, Wrap,
};
use crate::units::{Emu, SignedEmu, SignedTwips, Twips};
use crate::xml_read::{Node, Ns, document};

/// A section, with the relationships of its headers and footers.
#[derive(Debug, Clone, Default)]
pub(super) struct SectionUse {
    pub(super) props: SectionProps,
    /// The relationship of the default, the first and the even header.
    pub(super) headers: [Option<String>; 3],
    pub(super) footers: [Option<String>; 3],
    /// The number of characters of its text.
    pub(super) weight: u64,
}

pub(super) fn section(node: &Node<'_>) -> SectionUse {
    let mut out = SectionUse::default();
    for child in &node.children {
        let set = match child.element.local {
            "headerReference" => &mut out.headers,
            "footerReference" => &mut out.footers,
            _ => continue,
        };
        let page = match child.w("type") {
            Some("first") => 1,
            Some("even") => 2,
            _ => 0,
        };
        if let Some(slot) = set.get_mut(page) {
            *slot = child
                .element
                .get(Ns::Relationships, "id")
                .map(str::to_owned);
        }
    }
    let props = &mut out.props;
    if let Some(size) = node.child("pgSz") {
        let side = |name, usual: Twips| length(size.w(name)).unwrap_or(usual).get();
        let usual = PageSize::default();
        props.page = PageSize::new(side("w", usual.width()), side("h", usual.height()));
    }
    if let Some(node) = node.child("pgMar") {
        let usual = Margins::default();
        let side = |name, usual| length(node.w(name)).unwrap_or(usual);
        props.margins = Margins {
            top: signed(node.w("top")).unwrap_or(usual.top),
            bottom: signed(node.w("bottom")).unwrap_or(usual.bottom),
            left: side("left", usual.left),
            right: side("right", usual.right),
            header: side("header", usual.header),
            footer: side("footer", usual.footer),
            gutter: side("gutter", usual.gutter),
            gutter_at_top: false,
        };
    }
    props.start = match node.value("type") {
        Some("continuous") => SectionStart::Continuous,
        Some("evenPage") => SectionStart::EvenPage,
        Some("oddPage") => SectionStart::OddPage,
        Some("nextColumn") => SectionStart::NextColumn,
        _ => SectionStart::NextPage,
    };
    if let Some(node) = node.child("cols") {
        props.columns = columns(node);
    }
    props.title_page = format::toggle(node, "titlePg") == Some(true);
    if let Some(node) = node.child("pgNumType") {
        props.page_numbers = PageNumbers {
            start: number(node.w("start")),
            format: node.w("fmt").and_then(NumberFormat::from_name),
        };
    }
    props.vertical_align = node
        .value("vAlign")
        .and_then(format::vertical)
        .unwrap_or_default();
    props.grid = node.child("docGrid").and_then(|grid| {
        Some(LineGrid {
            kind: match grid.w("type") {
                Some("lines") => GridKind::Lines,
                Some("linesAndChars") => GridKind::LinesAndChars,
                Some("snapToChars") => GridKind::SnapToChars,
                _ => GridKind::None,
            },
            line_pitch: length(grid.w("linePitch"))?,
            char_space: number(grid.w("charSpace")).unwrap_or(0),
        })
    });
    out
}

fn columns(node: &Node<'_>) -> Columns {
    let gap = length(node.w("space")).unwrap_or(Twips::new(720));
    let own = format::flag(&node.element, "equalWidth") == Some(false);
    let widths: Vec<Column> = node
        .children
        .iter()
        .filter_map(|column| {
            Some(Column {
                width: length(column.w("w"))?,
                gap: length(column.w("space")).unwrap_or_default(),
            })
        })
        .collect();
    Columns {
        layout: if own && !widths.is_empty() {
            ColumnLayout::Widths(widths)
        } else {
            ColumnLayout::Equal {
                count: number(node.w("num")).unwrap_or(1),
                gap,
            }
        },
        separator: format::flag(&node.element, "sep") == Some(true),
    }
}

/// Reads the headers and footers of one section.
#[derive(Debug)]
pub(super) struct StoryReader<'a> {
    pub(super) parts: &'a [StoryPart<'a>],
    pub(super) theme: &'a ThemeFonts,
    pub(super) media: Vec<Media>,
    pub(super) losses: Vec<LikeLoss>,
    /// The text width of the section, for tabs that are at a margin.
    pub(super) width: Twips,
}

/// A field whose end the reader has not seen yet.
struct OpenField {
    instruction: String,
    result: Vec<Run>,
    in_result: bool,
}

/// What a paragraph gets while the reader goes through it.
#[derive(Default)]
struct Content {
    inlines: Vec<Inline>,
    fields: Vec<OpenField>,
    tabs: Vec<TabStop>,
}

impl Content {
    fn run(&mut self, run: Run) {
        match self.fields.last_mut() {
            Some(field) if field.in_result => field.result.push(run),
            // The text of an instruction is in `w:instrText`.
            Some(_) => {}
            None => self.inlines.push(Inline::Run(run)),
        }
    }
}

/// What `--like` does with a field of a header.
enum FieldUse {
    /// The result is a number of the page, so it stays.
    Keep,
    /// The result is text of the reference document, so Word must compute it
    /// again.
    Compute,
    /// The result is a part of the header, and the new document cannot compute
    /// it.
    Text,
    /// The field reads a different file or a different part of the text.
    Drop,
}

fn field_use(instruction: &str) -> FieldUse {
    let name = instruction.split_whitespace().next().unwrap_or_default();
    match name.to_ascii_uppercase().as_str() {
        "PAGE" | "NUMPAGES" | "SECTIONPAGES" | "SECTION" => FieldUse::Keep,
        "STYLEREF" | "TITLE" | "AUTHOR" | "SUBJECT" | "DATE" | "TIME" => FieldUse::Compute,
        "DOCPROPERTY" | "HYPERLINK" | "SYMBOL" => FieldUse::Text,
        _ => FieldUse::Drop,
    }
}

impl StoryReader<'_> {
    /// The headers or the footers with the relationships in `ids`.
    pub(super) fn set(
        &mut self,
        ids: &[Option<String>; 3],
        role: Role,
    ) -> Result<HeaderSet, LikeError> {
        let [default, first, even] = ids;
        let mut read = |id: &Option<String>| match id {
            Some(id) => self.part(id, role),
            None => Ok(None),
        };
        Ok(HeaderSet {
            default: read(default)?,
            first: read(first)?,
            even: read(even)?,
        })
    }

    fn part(&mut self, id: &str, role: Role) -> Result<Option<Vec<Block>>, LikeError> {
        let parts = self.parts;
        let Some(part) = parts.iter().find(|part| part.relationship == id) else {
            self.losses.push(LikeLoss::HeaderPartMissing {
                relationship: id.to_owned(),
            });
            return Ok(None);
        };
        let name = format!("header or footer {id}");
        let mut ids = std::collections::BTreeSet::new();
        if part
            .images
            .iter()
            .any(|(id, _)| id.trim().is_empty() || !ids.insert(*id))
        {
            return Err(of_part(&name)(crate::XmlError::at_start(
                "missing or duplicate image relationship ID",
            )));
        }
        let root = document(part.xml).map_err(of_part(&name))?;
        let expected = if role == Role::Header { "hdr" } else { "ftr" };
        if !root.element.is(Ns::Word, expected) {
            return Err(of_part(&name)(crate::XmlError::at_start(
                "incorrect header or footer root",
            )));
        }
        Ok(Some(self.blocks(&root, part, role)))
    }

    fn blocks(&mut self, node: &Node<'_>, part: &StoryPart<'_>, role: Role) -> Vec<Block> {
        let mut blocks = Vec::new();
        for child in &node.children {
            match (child.element.ns, child.element.local) {
                (Ns::Word, "p") => {
                    blocks.push(Block::Paragraph(self.paragraph(child, part, role)));
                }
                (Ns::Word, "tbl") => blocks.push(Block::Table(self.table(child, part, role))),
                (Ns::Word, "sdt" | "sdtContent" | "ins" | "customXml" | "smartTag") => {
                    blocks.extend(self.blocks(child, part, role));
                }
                _ => {}
            }
        }
        blocks
    }

    fn paragraph(&mut self, node: &Node<'_>, part: &StoryPart<'_>, role: Role) -> Paragraph {
        let mut content = Content::default();
        self.inlines(node, part, &mut content);
        // A field with no end keeps its result as text.
        for field in std::mem::take(&mut content.fields) {
            self.end_field(field, &mut content);
        }
        let properties = node.child("pPr");
        let mut props = properties.map(format::paragraph).unwrap_or_default();
        if !content.tabs.is_empty() {
            let mut tabs = props.tabs.take().unwrap_or_default();
            tabs.retain(|stop| content.tabs.iter().all(|new| new.position != stop.position));
            tabs.append(&mut content.tabs);
            tabs.sort_by_key(|stop| stop.position);
            props.tabs = Some(tabs);
        }
        Paragraph {
            role,
            style: properties
                .and_then(|properties| properties.value("pStyle"))
                .map(StyleId::new),
            props,
            content: content.inlines,
            ..Paragraph::default()
        }
    }

    fn inlines(&mut self, node: &Node<'_>, part: &StoryPart<'_>, content: &mut Content) {
        for child in &node.children {
            match (child.element.ns, child.element.local) {
                (Ns::Word, "r") => self.run(child, part, content),
                (Ns::Word, "fldSimple") => {
                    let mut inner = Content::default();
                    self.inlines(child, part, &mut inner);
                    let runs = inner.inlines.into_iter().filter_map(|inline| match inline {
                        Inline::Run(run) => Some(run),
                        _ => None,
                    });
                    let field = OpenField {
                        instruction: child.w("instr").unwrap_or_default().to_owned(),
                        result: runs.collect(),
                        in_result: true,
                    };
                    self.end_field(field, content);
                }
                (Ns::Word, "sdt") => match bound_field(child) {
                    // The text is a property of the reference document.
                    Some(name) => {
                        let field = OpenField {
                            instruction: name.to_owned(),
                            result: Vec::new(),
                            in_result: true,
                        };
                        self.end_field(field, content);
                    }
                    None => self.inlines(child, part, content),
                },
                (Ns::Word, "sdtContent" | "hyperlink" | "ins" | "smartTag" | "customXml") => {
                    self.inlines(child, part, content);
                }
                _ => {}
            }
        }
    }

    fn end_field(&mut self, field: OpenField, content: &mut Content) {
        let mut result = field.result;
        match field_use(&field.instruction) {
            FieldUse::Keep => {}
            // The first run stays without its text, because it has the format.
            FieldUse::Compute => {
                result.truncate(1);
                result.iter_mut().for_each(|run| run.text.clear());
            }
            FieldUse::Text => {
                result.into_iter().for_each(|run| content.run(run));
                return;
            }
            FieldUse::Drop => {
                let name = field.instruction.split_whitespace().next();
                self.losses.push(LikeLoss::HeaderFieldDropped {
                    field: name.unwrap_or_default().to_owned(),
                });
                return;
            }
        }
        if content.fields.is_empty() {
            content.inlines.push(Inline::Field(Field {
                instruction: field.instruction.trim().to_owned(),
                result,
            }));
        } else {
            result.into_iter().for_each(|run| content.run(run));
        }
    }

    fn run(&mut self, node: &Node<'_>, part: &StoryPart<'_>, content: &mut Content) {
        let properties = node.child("rPr");
        let props = properties.map(|run| format::run(run, self.theme).0);
        let format = Run {
            text: String::new(),
            style: properties
                .and_then(|properties| properties.value("rStyle"))
                .map(StyleId::new),
            props: props.unwrap_or_default(),
        };
        let with = |text: &str| Run {
            text: text.to_owned(),
            ..format.clone()
        };
        for child in &node.children {
            match (child.element.ns, child.element.local) {
                (Ns::Word, "t") => content.run(with(&child.text)),
                (Ns::Word, "tab") => content.run(with("\t")),
                (Ns::Word, "cr") => content.run(with("\n")),
                (Ns::Word, "noBreakHyphen") => content.run(with("\u{2011}")),
                (Ns::Word, "softHyphen") => content.run(with("\u{AD}")),
                (Ns::Word, "br") => match child.w("type") {
                    Some("page") => content.inlines.push(Inline::Break(BreakKind::Page)),
                    Some("column") => content.inlines.push(Inline::Break(BreakKind::Column)),
                    _ => content.run(with("\n")),
                },
                (Ns::Word, "sym") => {
                    let code = child
                        .w("char")
                        .and_then(|hex| u32::from_str_radix(hex, 16).ok());
                    if let Some(symbol) = code.and_then(char::from_u32) {
                        let mut run = with(&symbol.to_string());
                        if let Some(font) = child.w("font") {
                            run.props = run.props.with_font(font);
                        }
                        content.run(run);
                    }
                }
                (Ns::Word, "ptab") => {
                    content.tabs.extend(self.margin_tab(child));
                    content.run(with("\t"));
                }
                (Ns::Word, "instrText") => {
                    if let Some(field) = content.fields.last_mut() {
                        field.instruction.push_str(&child.text);
                    }
                }
                (Ns::Word, "fldChar") => match child.w("fldCharType") {
                    Some("begin") => content.fields.push(OpenField {
                        instruction: String::new(),
                        result: Vec::new(),
                        in_result: false,
                    }),
                    Some("separate") => {
                        if let Some(field) = content.fields.last_mut() {
                            field.in_result = true;
                        }
                    }
                    _ => {
                        if let Some(field) = content.fields.pop() {
                            self.end_field(field, content);
                        }
                    }
                },
                (Ns::Word, "drawing" | "pict" | "object") | (Ns::Compatibility, _) => {
                    match self.picture(child, part) {
                        Ok(picture) => content.inlines.push(Inline::Picture(picture)),
                        Err(loss) => self.losses.push(loss),
                    }
                }
                _ => {}
            }
        }
    }

    /// The tab stop for a tab that Word aligns to a margin (`w:ptab`).
    fn margin_tab(&self, node: &Node<'_>) -> Option<TabStop> {
        let width = self.width.get();
        let (position, kind) = match node.w("alignment") {
            Some("center") => (width / 2, TabKind::Center),
            Some("right") => (width, TabKind::End),
            _ => return None,
        };
        Some(TabStop {
            position: SignedTwips::new(position.cast_signed()),
            kind,
            leader: match node.w("leader") {
                Some("dot") => TabLeader::Dot,
                Some("hyphen") => TabLeader::Hyphen,
                Some("underscore") => TabLeader::Underscore,
                Some("middleDot") => TabLeader::MiddleDot,
                _ => TabLeader::None,
            },
        })
    }

    fn picture(&mut self, node: &Node<'_>, part: &StoryPart<'_>) -> Result<Picture, LikeLoss> {
        let blip = node
            .find(Ns::Picture, "pic")
            .and_then(|picture| picture.find(Ns::Drawing, "blip"))
            .ok_or(LikeLoss::HeaderShapeDropped)?;
        let id = blip.element.get(Ns::Relationships, "embed");
        let bytes = part
            .images
            .iter()
            .find(|(image, _)| Some(*image) == id)
            .map(|(_, bytes)| *bytes);
        let image = bytes.and_then(|bytes| Some((ImageFormat::detect(bytes)?, bytes)));
        let (format, bytes) = image.ok_or_else(|| LikeLoss::HeaderImageMissing {
            relationship: id.unwrap_or_default().to_owned(),
        })?;
        let known = self.media.iter().position(|media| media.bytes == bytes);
        let index = known.unwrap_or_else(|| {
            self.media.push(Media {
                format,
                bytes: bytes.to_vec(),
            });
            self.media.len() - 1
        });
        let extent = node.find(Ns::WordDrawing, "extent");
        let side = |name| {
            let side = extent.and_then(|extent| number(extent.element.get(Ns::None, name)));
            Emu::new(side.unwrap_or(0))
        };
        let properties = node.find(Ns::WordDrawing, "docPr");
        let description = properties.and_then(|node| node.element.get(Ns::None, "descr"));
        Ok(Picture {
            media: MediaIx(u32::try_from(index).unwrap_or(u32::MAX)),
            width: side("cx"),
            height: side("cy"),
            description: description.unwrap_or_default().to_owned(),
            placement: node
                .find(Ns::WordDrawing, "anchor")
                .map_or(Placement::Inline, |node| {
                    Placement::Anchor(Box::new(anchor(node)))
                }),
        })
    }

    fn table(&mut self, node: &Node<'_>, part: &StoryPart<'_>, role: Role) -> Table {
        let mut rows: Vec<Vec<RawCell>> = Vec::new();
        let mut looks = Vec::new();
        for row in &node.children {
            if row.element.local != "tr" {
                continue;
            }
            let properties = row.child("trPr");
            looks.push(Row {
                header: properties.and_then(|row| format::toggle(row, "tblHeader")) == Some(true),
                ..Row::default()
            });
            let before = properties.and_then(|row| number(row.value("gridBefore")));
            let mut column = before.unwrap_or(0_u16);
            let mut cells = Vec::new();
            for cell in &row.children {
                if cell.element.local != "tc" {
                    continue;
                }
                let properties = cell.child("tcPr");
                let columns = properties.and_then(|cell| number(cell.value("gridSpan")));
                let columns = columns.unwrap_or(1_u16).max(1);
                let merge = properties.and_then(|cell| cell.child("vMerge"));
                cells.push(RawCell {
                    column,
                    columns,
                    merge: merge.map(|merge| merge.w("val") == Some("restart")),
                    props: properties.map(format::cell).unwrap_or_default(),
                    blocks: self.blocks(cell, part, role),
                });
                column = column.saturating_add(columns);
            }
            rows.push(cells);
        }
        let properties = node.child("tblPr");
        let grid = node.child("tblGrid").map(|grid| {
            let widths = grid.children.iter();
            widths.filter_map(|column| length(column.w("w"))).collect()
        });
        Table {
            style: properties
                .and_then(|properties| properties.value("tblStyle"))
                .map(StyleId::new),
            props: properties.map(format::table).unwrap_or_default(),
            grid: Grid::Widths(grid.unwrap_or_default()),
            rows: merge_rows(rows, looks),
            ..Table::default()
        }
    }
}

/// A cell of a file, in which a merged cell has a part in each of its rows.
struct RawCell {
    column: u16,
    columns: u16,
    /// `true` for the first part of a merged cell and `false` for a later one.
    merge: Option<bool>,
    props: CellProps,
    blocks: Vec<Block>,
}

fn merge_rows(rows: Vec<Vec<RawCell>>, looks: Vec<Row>) -> Vec<Row> {
    let mut open = std::collections::BTreeMap::<(u16, u16), (usize, usize)>::new();
    let mut output = Vec::with_capacity(looks.len());
    for (row, mut look) in rows.into_iter().zip(looks) {
        let mut next = std::collections::BTreeMap::new();
        let missing = row.first().map_or(0, |cell| cell.column);
        let empty = std::iter::repeat_with(|| Cell::new(Vec::new()));
        look.cells.extend(empty.take(usize::from(missing.min(63))));
        for cell in row {
            let span = (cell.column, cell.columns);
            if cell.merge == Some(false)
                && let Some((r, c)) = open.remove(&span)
                && let Some(start) = output
                    .get_mut(r)
                    .and_then(|row: &mut Row| row.cells.get_mut(c))
                && let Some(height) = start.rows.checked_add(1)
            {
                start.rows = height;
                next.insert(span, (r, c));
                continue;
            }
            if cell.merge == Some(true) {
                next.insert(span, (output.len(), look.cells.len()));
            }
            look.cells.push(Cell {
                columns: cell.columns,
                rows: 1,
                props: cell.props,
                blocks: cell.blocks,
            });
        }
        open = next;
        output.push(look);
    }
    output
}

/// The field for a content control that shows a property of the document.
fn bound_field(control: &Node<'_>) -> Option<&'static str> {
    let binding = control.child("sdtPr")?.child("dataBinding")?;
    let path = binding.w("xpath")?;
    [
        ("title", "TITLE"),
        ("creator", "AUTHOR"),
        ("subject", "SUBJECT"),
    ]
    .into_iter()
    .find(|(property, _)| path.contains(property))
    .map(|(_, field)| field)
}

fn anchor(node: &Node<'_>) -> Anchor {
    let get = |name| node.element.get(Ns::None, name);
    let axis = |name| {
        let Some(position) = node.child_in(Ns::WordDrawing, name) else {
            return AnchorPosition::default();
        };
        let text = |name| {
            let child = position.child_in(Ns::WordDrawing, name)?;
            Some(child.text.trim())
        };
        AnchorPosition {
            from: match position.element.get(Ns::None, "relativeFrom") {
                Some("page") => AnchorBase::Page,
                Some("margin" | "leftMargin" | "topMargin") => AnchorBase::Margin,
                _ => AnchorBase::Text,
            },
            place: match text("align") {
                Some("center") => AnchorPlace::Center,
                Some("right" | "bottom" | "outside") => AnchorPlace::End,
                Some(_) => AnchorPlace::Start,
                None => AnchorPlace::Offset(SignedEmu::new(number(text("posOffset")).unwrap_or(0))),
            },
        }
    };
    let has = |name| node.child_in(Ns::WordDrawing, name).is_some();
    Anchor {
        horizontal: axis("positionH"),
        vertical: axis("positionV"),
        wrap: if has("wrapNone") {
            Wrap::None
        } else if has("wrapTopAndBottom") {
            Wrap::TopAndBottom
        } else {
            Wrap::Square
        },
        behind_text: matches!(get("behindDoc"), Some("1" | "true")),
        order: number(get("relativeHeight")).unwrap_or(0),
        distance: ["distT", "distB", "distL", "distR"]
            .map(|name| Emu::new(number(get(name)).unwrap_or(0))),
    }
}
