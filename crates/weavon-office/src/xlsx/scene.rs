//! The layout model of a workbook. It holds the parts of a sheet that the
//! document tree does not show, for example the page setup and the styles.

use weavon_core::shared::{text_from, text_owned};
use weavon_scene::tree::{PandocCell, TreePath};
use weavon_scene::{
    Attach, Band, Bands, Breaks, CellPos, CellRange, CellRun, CellText, CellValue, ColIx,
    ColumnWidth, ConditionalFormat, DigitWidths, DocSettings, Family, GridIndex, Length, NonEmpty,
    ParaFormat, RowHeight, RowIx, RunFormatId, SceneBuilder, SceneDoc, SceneError, Section,
    SectionKind, SheetCell, SheetGrid, SheetSection, Span,
};

use super::*;
use crate::gather::Gather as _;
use styles::{Change, Styles};

mod number;
mod page;
mod rules;
mod styles;

type Result<T> = std::result::Result<T, SceneError>;

/// The parts of a workbook that all sheets share.
pub(super) struct Parts<'a> {
    pub(super) workbook: &'a XmlElement,
    pub(super) strings: Option<&'a XmlElement>,
    pub(super) styles: Option<PartXml>,
    pub(super) theme: Option<&'a XmlElement>,
    pub(super) ns: &'a str,
    pub(super) date1904: bool,
}

pub(super) struct Sheet<'a> {
    pub(super) index: usize,
    pub(super) name: &'a str,
    pub(super) hidden: bool,
    pub(super) root: &'a XmlElement,
    /// The index of the table in the blocks of the document, and the place of
    /// each of its cells.
    pub(super) table: Option<(usize, Vec<Place>)>,
}

/// The place of a cell in a table of the tree and in its sheet.
pub(super) type Place = (PandocCell, super::CellPos);

pub(super) struct SceneFill {
    b: SceneBuilder,
    budget: Budget,
    ns: String,
    date1904: bool,
    strings: Vec<Runs>,
    styles: Styles,
    names: Vec<DefinedName>,
}

const LAST_ROW: u32 = 1_048_575;
const LAST_COL: u32 = 16_383;
/// Excel limits a row and a column to these sizes.
const MAX_ROW_POINTS: f64 = 409.5;
const MAX_COLUMN_CHARS: f64 = 255.0;

/// The work of the conditional formats of a workbook, as cells and as bytes
/// of their text.
const MAX_TESTS: usize = 1 << 28;

struct Budget {
    left: u64,
    max: u64,
    tests: usize,
}

impl Budget {
    fn take(&mut self, count: usize, size: usize) -> Result<()> {
        let bytes = (count as u64).saturating_mul(size as u64);
        self.left = self.left.checked_sub(bytes).ok_or(self.used_up())?;
        Ok(())
    }

    fn test(&mut self, count: usize) -> Result<()> {
        self.tests = self.tests.checked_sub(count).ok_or(self.used_up())?;
        Ok(())
    }

    fn used_up(&self) -> SceneError {
        SceneError::Budget {
            max_bytes: self.max,
        }
    }
}

struct DefinedName {
    sheet: usize,
    is_titles: bool,
    text: weavon_ast::Text,
}

/// The parts of a string item. A part with no format has the font of its
/// cell.
type Runs = Vec<(weavon_ast::Text, Option<RunFormatId>)>;

/// A cell before the conditional formats.
struct Source {
    pos: CellPos,
    value: CellValue,
    runs: Runs,
    style: usize,
}

impl Source {
    fn text(&self) -> String {
        match self.value {
            CellValue::Number { value } => number::number(None, value, false).text,
            _ => self.runs.iter().map(|(text, _)| text.as_str()).collect(),
        }
    }
}

impl SceneFill {
    #[cold]
    #[inline(never)]
    pub(super) fn new(parts: Parts<'_>, max_bytes: u64) -> Result<Self> {
        let ns = parts.ns;
        let mut b = SceneBuilder::new(Family::Xlsx, DocSettings::default(), max_bytes);
        let mut budget = Budget {
            left: max_bytes,
            max: max_bytes,
            tests: MAX_TESTS,
        };
        let styles = Styles::new(&mut b, &mut budget, parts.styles, parts.theme, ns)?;
        b.defaults(ParaFormat::default(), styles.base_font().clone())?;
        let mut strings = Vec::new();
        for item in children(parts.strings, ns, "si") {
            strings.push(runs(&mut b, &mut budget, &styles, item, ns)?);
        }
        let mut names = Vec::new();
        for name in items(Some(parts.workbook), ns, "definedNames", "definedName") {
            let is_titles = match name.attr_unqualified("name") {
                Some("_xlnm.Print_Area") => false,
                Some("_xlnm.Print_Titles") => true,
                _ => continue,
            };
            if let Some(sheet) = index(name, "localSheetId") {
                names.push(DefinedName {
                    sheet,
                    is_titles,
                    text: name.text(),
                });
            }
        }
        Ok(Self {
            b,
            budget,
            ns: ns.to_owned(),
            date1904: parts.date1904,
            strings,
            styles,
            names,
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn sheet(&mut self, sheet: Sheet<'_>) -> Result<()> {
        let mut section = SheetSection::default();
        section.name = text_from(sheet.name);
        section.hidden = sheet.hidden;
        self.page(&sheet, &mut section)?;
        self.sizes(sheet.root, &mut section)?;
        section.row_breaks = self.breaks(sheet.root, "rowBreaks")?;
        section.col_breaks = self.breaks(sheet.root, "colBreaks")?;
        section.grid = self.grid(sheet.root)?;
        let places = sheet.table.map(|(at, places)| {
            let indexes: Vec<_> = places
                .into_iter()
                .filter_map(|(cell, (row, col))| {
                    Some((cell, section.grid.index_of(cell_pos(row, col)?)?))
                })
                .gather();
            (TreePath::top(at as u32), indexes)
        });
        let section = self
            .b
            .end_section(Section::new(SectionKind::Sheet { sheet: section }))?;
        if let Some((path, indexes)) = places {
            self.b.attach(path.clone(), Attach::Sheet { section })?;
            for (cell, index) in indexes {
                self.b.attach_cell(path.clone(), cell, index)?;
            }
        }
        Ok(())
    }

    pub(super) fn finish(self, doc: &Pandoc) -> SceneDoc {
        self.b.finish(doc).scene
    }

    #[cold]
    #[inline(never)]
    fn sizes(&mut self, root: &XmlElement, section: &mut SheetSection) -> Result<()> {
        if let Some(format) = root.child(&self.ns, "sheetFormatPr") {
            section.default_width = width(format, "defaultColWidth")
                .or_else(|| {
                    // ECMA-376 18.3.1.81, with the 7 pixel digit of Calibri 11.
                    let base = attr_u32(format, "baseColWidth")?.min(255);
                    Some(ColumnWidth::Chars {
                        width: DigitWidths::new((base * 7 + 5) * 256 / 7),
                    })
                })
                .unwrap_or_default();
            section.default_height = if flag(format, "zeroHeight") {
                RowHeight::Exact {
                    length: Length::ZERO,
                }
            } else {
                height(format, "defaultRowHeight").unwrap_or_default()
            };
        }
        let mut columns = Vec::new();
        for col in items(Some(root), &self.ns, "cols", "col") {
            let first = attr_u32(col, "min").and_then(|n| ColIx::new(n.checked_sub(1)?));
            let Some(first) = first else { continue };
            let last = attr_u32(col, "max").map(|n| n.saturating_sub(1).min(LAST_COL));
            let last = last.and_then(ColIx::new).unwrap_or(first);
            self.budget.take(1, size_of::<Band<ColIx, ColumnWidth>>())?;
            let size = width(col, "width").unwrap_or(section.default_width);
            let mut band = Band::new(Span::new(first, last), size);
            band.hidden = flag(col, "hidden");
            band.style = index(col, "style").map(|xf| self.styles.id(xf));
            columns.push(band);
        }
        section.columns = Bands::from_source(columns);
        let mut rows: Vec<Band<RowIx, RowHeight>> = Vec::new();
        let mut next = 0;
        for row in items(Some(root), &self.ns, "sheetData", "row") {
            let at = attr_u32(row, "r").map_or(next, |n| n.saturating_sub(1));
            next = at.saturating_add(1);
            let size = height(row, "ht");
            let hidden = flag(row, "hidden");
            let style = index(row, "s")
                .filter(|_| flag(row, "customFormat"))
                .map(|xf| self.styles.id(xf));
            if size.is_none() && !hidden && style.is_none() {
                continue;
            }
            let Some(at) = RowIx::new(at) else { continue };
            let mut band = Band::new(Span::new(at, at), size.unwrap_or(section.default_height));
            band.hidden = hidden;
            band.style = style;
            if let Some(last) = rows.last_mut()
                && last.span.last().get() + 1 == at.get()
                && (last.size, last.hidden, last.style) == (band.size, hidden, style)
            {
                last.span = Span::new(last.span.first(), at);
                continue;
            }
            self.budget.take(1, size_of::<Band<RowIx, RowHeight>>())?;
            rows.push(band);
        }
        section.rows = Bands::from_source(rows);
        Ok(())
    }

    fn breaks<I: GridIndex>(&mut self, root: &XmlElement, name: &str) -> Result<Breaks<I>> {
        let mut starts = Vec::new();
        for item in items(Some(root), &self.ns, name, "brk") {
            if flag(item, "man")
                && let Some(start) = attr_u32(item, "id").and_then(I::new)
            {
                self.budget.take(1, size_of::<I>())?;
                starts.push(start);
            }
        }
        Ok(Breaks::from_source(starts))
    }

    #[cold]
    #[inline(never)]
    fn grid(&mut self, root: &XmlElement) -> Result<SheetGrid> {
        let mut sources = Vec::new();
        if let Some(data) = root.child(&self.ns, "sheetData") {
            let mut occupied = Vec::new();
            for row in data.children_ns(&self.ns, "row") {
                for cell in row.children_ns(&self.ns, "c") {
                    if let Some(place) = cell.attr_unqualified("r").and_then(coordinate) {
                        occupied.push((place, cell));
                    }
                }
            }
            sort_keep_last(&mut occupied, |&(place, _)| place);
            for ((row, col), cell) in occupied {
                if let Some(pos) = cell_pos(row, col) {
                    sources.push(self.source(cell, pos)?);
                }
            }
        }
        let changes = rules::changes(root, &self.ns, &sources, &self.styles, &mut self.budget)?;
        self.budget.take(sources.len(), size_of::<SheetCell>())?;
        let mut cells = Vec::with_capacity(sources.len());
        for (source, change) in sources.into_iter().zip(changes) {
            cells.push(self.cell(source, change)?);
        }
        let mut merges = Vec::new();
        for merge in items(Some(root), &self.ns, "mergeCells", "mergeCell") {
            if let Some(range) = merge.attr_unqualified("ref").and_then(range) {
                self.budget.take(1, size_of::<CellRange>())?;
                merges.push(range);
            }
        }
        Ok(SheetGrid::from_source(cells, merges))
    }

    #[cold]
    #[inline(never)]
    fn source(&mut self, cell: &XmlElement, pos: CellPos) -> Result<Source> {
        self.budget.take(1, size_of::<Source>())?;
        let raw = cell
            .child(&self.ns, "v")
            .map(XmlElement::text)
            .unwrap_or_default();
        let (value, runs) = match cell.attr_unqualified("t") {
            Some("s") => {
                let item = lookup_shared_string(&raw, &self.strings);
                (CellValue::Text, item.cloned().unwrap_or_default())
            }
            Some("inlineStr") => {
                let item = cell.child(&self.ns, "is");
                let runs = item
                    .map(|item| runs(&mut self.b, &mut self.budget, &self.styles, item, &self.ns));
                (CellValue::Text, runs.transpose()?.unwrap_or_default())
            }
            _ if raw.is_empty() => (CellValue::Blank, Vec::new()),
            kind => {
                let shown = match (kind, parse_excel_bool(&raw)) {
                    (Some("b"), Some(true)) => text_from("TRUE"),
                    (Some("b"), Some(false)) => text_from("FALSE"),
                    _ => raw.clone(),
                };
                let value = match kind {
                    Some("b") => CellValue::Bool {
                        value: shown == "TRUE",
                    },
                    Some("e") => CellValue::Error,
                    None | Some("n") => read_double(&raw)
                        .filter(|value| value.is_finite())
                        .map_or(CellValue::Text, |value| CellValue::Number { value }),
                    _ => CellValue::Text,
                };
                (value, vec![(shown, None)])
            }
        };
        let text: usize = runs.iter().map(|(text, _)| text.len()).sum();
        self.budget.take(1, text + size_of_val(runs.as_slice()))?;
        Ok(Source {
            pos,
            value,
            runs,
            style: index(cell, "s").unwrap_or(0),
        })
    }

    #[cold]
    #[inline(never)]
    fn cell(&mut self, source: Source, change: Option<Box<Change>>) -> Result<SheetCell> {
        let mut change = change.map(|change| *change).unwrap_or_default();
        let code = self.styles.code(source.style, &change.formats);
        let shown = match source.value {
            CellValue::Number { value } => {
                Some(number::number(code.as_deref(), value, self.date1904))
            }
            CellValue::Text if source.runs.len() == 1 => source
                .runs
                .first()
                .and_then(|(text, _)| number::text(code.as_deref(), text)),
            _ => None,
        };
        if let Some(shown) = &shown {
            self.budget.take(1, shown.text.len())?;
            change.number_color = shown.color;
        }
        let mut cell = SheetCell::new(source.pos, source.value, Default::default());
        let font = self.styles.font(source.style);
        cell.style = Some(self.styles.id(source.style));
        let formatted = source.runs.iter().any(|(_, format)| format.is_some());
        if formatted {
            let runs = source
                .runs
                .into_iter()
                .map(|(text, format)| CellRun::new(text, format.unwrap_or(font)))
                .gather();
            if let Some(runs) = NonEmpty::new(runs) {
                cell.text = CellText::Rich { runs };
            }
        } else {
            let text = match shown {
                Some(shown) => text_owned(shown.text),
                None => source
                    .runs
                    .into_iter()
                    .next()
                    .map(|(text, _)| text)
                    .unwrap_or_default(),
            };
            cell.text = CellText::Plain { text };
        }
        if change.is_some() {
            let mut result = ConditionalFormat::default();
            result.style =
                self.styles
                    .changed(&mut self.b, &mut self.budget, source.style, &change)?;
            result.bar = change.bar;
            result.icon = change.icon;
            result.hide_text = change.hide_text;
            cell.conditional = Some(Box::new(result));
        }
        Ok(cell)
    }
}

#[cold]
#[inline(never)]
fn runs(
    b: &mut SceneBuilder,
    budget: &mut Budget,
    styles: &Styles,
    item: &XmlElement,
    ns: &str,
) -> Result<Runs> {
    let mut runs = Vec::new();
    if let Some(text) = item.child(ns, "t") {
        runs.push((text.text(), None));
    } else {
        for run in children(Some(item), ns, "r") {
            let Some(text) = run.child(ns, "t") else {
                continue;
            };
            let format = match run.child(ns, "rPr") {
                Some(properties) => Some(styles.run_format(b, properties)?),
                None => None,
            };
            runs.push((text.text(), format));
        }
        if runs.len() > 1 && runs.iter().all(|(_, format)| format.is_none()) {
            let text: String = runs.iter().map(|(text, _)| text.as_str()).collect();
            runs = vec![(text_owned(text), None)];
        }
    }
    let text: usize = runs.iter().map(|(text, _)| text.len()).sum();
    budget.take(1, text + size_of_val(runs.as_slice()))?;
    Ok(runs)
}

fn children<'a>(parent: Option<&'a XmlElement>, ns: &str, name: &str) -> Vec<&'a XmlElement> {
    match parent {
        Some(parent) => parent.children_ns(ns, name).gather(),
        None => Vec::new(),
    }
}

fn items<'a>(
    root: Option<&'a XmlElement>,
    ns: &str,
    parent: &str,
    name: &str,
) -> Vec<&'a XmlElement> {
    children(root.and_then(|root| root.child(ns, parent)), ns, name)
}

fn flag(element: &XmlElement, name: &str) -> bool {
    element.attr_unqualified(name).and_then(parse_excel_bool) == Some(true)
}

fn attr_u32(element: &XmlElement, name: &str) -> Option<u32> {
    weavon_data::parse_u32(element.attr_unqualified(name)?)
}

fn attr_f64(element: &XmlElement, name: &str) -> Option<f64> {
    weavon_data::parse_f64(element.attr_unqualified(name)?).filter(|n| n.is_finite())
}

fn points(n: f64) -> Length {
    Length::hundredth_points((n * 100.0).round() as u32)
}

fn width(element: &XmlElement, name: &str) -> Option<ColumnWidth> {
    let width = attr_f64(element, name)?.min(MAX_COLUMN_CHARS);
    Some(ColumnWidth::Chars {
        width: DigitWidths::new((width * 256.0).round() as u32),
    })
}

fn height(element: &XmlElement, name: &str) -> Option<RowHeight> {
    let length = points(attr_f64(element, name)?.min(MAX_ROW_POINTS));
    Some(if flag(element, "customHeight") {
        RowHeight::Exact { length }
    } else {
        RowHeight::AtLeast { length }
    })
}

/// The place of a cell from a row and a column that start at 1.
fn cell_pos(row: usize, col: usize) -> Option<CellPos> {
    let index = |n: usize| u32::try_from(n.checked_sub(1)?).ok();
    Some(CellPos::new(
        RowIx::new(index(row)?)?,
        ColIx::new(index(col)?)?,
    ))
}

/// Reads a range such as `A1:C3`, `$A:$C`, `$1:$3` or `B2`.
#[cold]
#[inline(never)]
fn range(text: &str) -> Option<CellRange> {
    let text = text.replace('$', "");
    let (start, end) = text.split_once(':').unwrap_or((&text, &text));
    let corner = |text: &str, row: &str, col: &str| {
        let (row, col) = if text.bytes().all(|b| b.is_ascii_alphabetic()) {
            coordinate(&weavon_data::concat2(text, row))?
        } else if text.bytes().all(|b| b.is_ascii_digit()) {
            coordinate(&weavon_data::concat2(col, text))?
        } else {
            coordinate(text)?
        };
        cell_pos(row, col)
    };
    if start.len() == text.len() && coordinate(&text).is_none() {
        return None;
    }
    Some(CellRange::new(
        corner(start, "1", "A")?,
        corner(end, "1048576", "XFD")?,
    ))
}

/// The ranges of a defined name, with no sheet names.
fn areas(text: &str) -> impl Iterator<Item = Option<CellRange>> + '_ {
    let mut quoted = false;
    text.split(move |c| {
        quoted ^= c == '\'';
        c == ',' && !quoted
    })
    .map(|area| {
        let after = area.rfind('!').map_or(0, |at| at + 1);
        range(area.at(after..).trim())
    })
}
