use std::collections::BTreeMap;
use std::num::NonZeroU32;

use crate::ast::join_text;
use crate::ast::json::{DEFAULT_MAX_DEPTH, JsonKind, JsonValue, parse_value};
use crate::formats::format_from_extension;
use crate::locator::{BlockNo, PageNo, Part, RowNo, parse_locator};
use crate::{FormatId, Limits};
use weavon_data::{concat_slices, concat3};
use weavon_docx::edit::{Attribution, DocxInsert, MissingKeyPolicy, TemplateValue};
use weavon_office::charts::{ChartKind, ChartSpec};
use weavon_office::edit::{CellTarget, CellValue, PptxEdit, TextTarget, XlsxEdit};

type ReadData = fn(&str) -> Found<Vec<u8>>;
type Found<T> = std::result::Result<T, String>;

macro_rules! ops_messages {
    ($($name:ident = $text:literal;)*) => {
        #[derive(Clone, Copy)]
        enum Msg { $($name,)* }
    };
}

include!("../../data/edit_ops_messages.rs");

#[cold]
#[inline(never)]
fn msg(id: Msg, args: &[&str]) -> String {
    crate::shield::tables::format_ops_msg(id as usize, args)
}

#[cold]
#[inline(never)]
fn err<T>(id: Msg, args: &[&str]) -> Found<T> {
    Err(msg(id, args))
}

#[derive(Clone, Copy, PartialEq, Eq)]
/// The Office package that the operations address.
pub enum Format {
    /// A Word document.
    Docx,
    /// An Excel workbook.
    Xlsx,
    /// A PowerPoint presentation.
    Pptx,
}

impl Format {
    /// Selects the operation grammar by file name.
    pub fn of(file: &str) -> Option<Self> {
        match format_from_extension(file).and_then(FormatId::from_name) {
            Some(FormatId::Docx) => Some(Format::Docx),
            Some(FormatId::Xlsx) => Some(Format::Xlsx),
            Some(FormatId::Pptx) => Some(Format::Pptx),
            _ => None,
        }
    }

    const fn as_str(self) -> &'static str {
        match self {
            Format::Docx => "DOCX",
            Format::Xlsx => "XLSX",
            Format::Pptx => "PPTX",
        }
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

use super::{CommentOn, DocxTarget, Op, Paragraph};

#[inline(never)]
/// Parses an ordered request. The caller supplies the clock and any local data reads.
pub fn parse(
    spec: &str,
    format: Format,
    timestamp: i64,
    read: ReadData,
) -> Found<(Vec<Op>, String)> {
    let tape = parse_value(spec, DEFAULT_MAX_DEPTH)
        .map_err(|error| msg(Msg::InvalidJson, &[&error.to_string()]))?;
    let root = tape.root();
    let items: Vec<JsonValue<'_>> = match root.kind() {
        JsonKind::Array => root.items().collect(),
        _ => vec![root],
    };
    if items.is_empty() {
        return err(Msg::NoOp, &[]);
    }
    let numbered = items.len() > 1;
    let mut identity = crate::ast::json::JsonWriter::new();
    identity.array(|w| {
        for item in &items {
            w.item(|w| {
                w.aeson_value(*item);
            });
        }
    });
    let mut identity = identity.into_string();
    let mut ops = Vec::with_capacity(items.len());
    for (at, item) in items.into_iter().enumerate() {
        match op(format, &Fields(item, timestamp, read), &mut identity) {
            Ok(parsed) => ops.push(parsed),
            Err(error) if numbered => return Err(join_text!("Operation ", at + 1, ": ", error)),
            Err(error) => return Err(error),
        }
    }
    Ok((ops, identity))
}

#[derive(Clone, Copy)]
enum OpKind {
    DocxReplace,
    DocxComment,
    DocxParagraph,
    DocxRow,
    DocxFill,
    XlsxCell,
    XlsxReplace,
    XlsxRow,
    XlsxChart,
    PptxReplace,
    PptxSlide,
    PptxChart,
}

const OP_SPECS: &[(Format, &str, OpKind, &str)] = &[
    (
        Format::Docx,
        "replace-text",
        OpKind::DocxReplace,
        "find replace all at para-id part track-changes author date",
    ),
    (
        Format::Docx,
        "text",
        OpKind::DocxReplace,
        "find replace all at para-id part track-changes author date",
    ),
    (
        Format::Docx,
        "comment",
        OpKind::DocxComment,
        "text author date find at para-id",
    ),
    (
        Format::Docx,
        "insert-paragraph",
        OpKind::DocxParagraph,
        "text at para-id",
    ),
    (
        Format::Docx,
        "insert-table-row",
        OpKind::DocxRow,
        "table after-row cell",
    ),
    (Format::Docx, "fill", OpKind::DocxFill, "data missing set"),
    (Format::Xlsx, "set-cell", OpKind::XlsxCell, "at value type"),
    (Format::Xlsx, "cell", OpKind::XlsxCell, "at value type"),
    (
        Format::Xlsx,
        "replace-text",
        OpKind::XlsxReplace,
        "at find replace all",
    ),
    (
        Format::Xlsx,
        "insert-row",
        OpKind::XlsxRow,
        "sheet row count",
    ),
    (
        Format::Xlsx,
        "delete-row",
        OpKind::XlsxRow,
        "sheet row count",
    ),
    (Format::Xlsx, "chart", OpKind::XlsxChart, "at type title"),
    (
        Format::Pptx,
        "replace-text",
        OpKind::PptxReplace,
        "find replace all at slide shape paragraph notes",
    ),
    (
        Format::Pptx,
        "text",
        OpKind::PptxReplace,
        "find replace all at slide shape paragraph notes",
    ),
    (
        Format::Pptx,
        "insert-slide",
        OpKind::PptxSlide,
        "slide title body",
    ),
    (Format::Pptx, "chart", OpKind::PptxChart, "slide spec"),
];

#[inline(never)]
fn op(format: Format, f: &Fields<'_>, identity: &mut String) -> Found<Op> {
    if !matches!(f.0.kind(), JsonKind::Object) {
        return err(Msg::OpObject, &[]);
    }
    let name = f.need("op")?;
    let Some(&(_, _, kind, keys)) = OP_SPECS
        .iter()
        .find(|&&(fmt, op_name, _, _)| fmt == format && op_name == name)
    else {
        return err(Msg::NoOperation, &[format.as_str(), name]);
    };
    f.only(keys)?;
    Ok(match kind {
        OpKind::DocxReplace => {
            let track = if f.flag("track-changes")? {
                Some(f.attribution()?)
            } else if f.one("author")?.is_some() || f.one("date")?.is_some() {
                return err(Msg::TrackOnly, &[]);
            } else {
                None
            };
            Op::DocxReplace {
                target: f.docx_target()?,
                find: f.owned("find")?,
                replace: f.owned("replace")?,
                all: f.flag("all")?,
                track,
            }
        }
        OpKind::DocxComment => {
            let on = match (f.text("find")?, f.paragraph()?) {
                (Some(find), paragraph) => CommentOn::Text {
                    target: paragraph.map_or(DocxTarget::Body, DocxTarget::Paragraph),
                    find: find.to_owned(),
                },
                (None, Some(paragraph)) => CommentOn::Paragraph(paragraph),
                (None, None) => return err(Msg::GiveCommentTarget, &[]),
            };
            Op::DocxComment {
                on,
                text: f.owned("text")?,
                by: f.attribution()?,
            }
        }
        OpKind::DocxParagraph => Op::DocxParagraph {
            after: f
                .paragraph()?
                .ok_or_else(|| msg(Msg::GiveAtOrParaId, &[]))?,
            text: f.owned("text")?,
        },
        OpKind::DocxRow => Op::DocxRow(DocxInsert::TableRow {
            table: f.positive("table")?,
            after_row: f
                .number("after-row")?
                .ok_or_else(|| msg(Msg::GiveAfterRow, &[]))?,
            cells: f.texts("cell")?,
        }),
        OpKind::DocxFill => {
            let missing = match f.text("missing")? {
                None | Some("error") => MissingKeyPolicy::Error,
                Some("keep") => MissingKeyPolicy::Keep,
                Some("empty") => MissingKeyPolicy::Empty,
                Some(other) => return err(Msg::BadMissing, &[other]),
            };
            Op::DocxFill {
                data: f.fill_data(identity)?,
                missing,
            }
        }
        OpKind::XlsxCell => Op::Xlsx(XlsxEdit::SetCells {
            target: f.cells()?,
            values: vec![vec![f.cell_value()?]],
        }),
        OpKind::XlsxReplace => Op::Xlsx(XlsxEdit::ReplaceText {
            target: f.cells()?,
            find: f.owned("find")?,
            replace: f.owned("replace")?,
            all: f.flag("all")?,
        }),
        OpKind::XlsxRow => {
            let sheet = f.owned("sheet")?;
            let at =
                RowNo::new(f.positive("row")?.get()).ok_or_else(|| msg(Msg::RowAfterLast, &[]))?;
            let count = f.number("count")?.map_or(Ok(NonZeroU32::MIN), |count| {
                NonZeroU32::new(count).ok_or_else(|| msg(Msg::CountZero, &[]))
            })?;
            Op::Xlsx(if name == "insert-row" {
                XlsxEdit::InsertRows { sheet, at, count }
            } else {
                XlsxEdit::DeleteRows { sheet, at, count }
            })
        }
        OpKind::XlsxChart => {
            let mut spec = ChartSpec::new(chart_kind(f.need("type")?)?);
            spec.title = f.text("title")?.map(str::to_owned);
            Op::XlsxChart {
                range: f.cells()?,
                spec,
            }
        }
        OpKind::PptxReplace => Op::Pptx(PptxEdit::ReplaceText {
            target: f.text_target()?,
            find: f.owned("find")?,
            replace: f.owned("replace")?,
            all: f.flag("all")?,
        }),
        OpKind::PptxSlide => Op::Pptx(PptxEdit::InsertSlide {
            to: f.slide()?,
            title: f.owned("title")?,
            body: f.texts("body")?,
        }),
        OpKind::PptxChart => Op::PptxChart {
            slide: f.slide()?,
            spec: ChartSpec::parse_block(f.need("spec")?, &Limits::default())
                .map_err(|error| error.to_string())?,
        },
    })
}

fn chart_kind(name: &str) -> Found<ChartKind> {
    Ok(match name {
        "bar" | "column" => ChartKind::Column,
        "hbar" => ChartKind::Bar,
        "line" => ChartKind::Line,
        "area" => ChartKind::Area,
        "pie" => ChartKind::Pie,
        "scatter" => ChartKind::Scatter,
        _ => return err(Msg::BadChartType, &[name]),
    })
}

#[inline(never)]
fn locator_part(text: &str) -> Found<Part> {
    parse_locator("-", Some(text))
        .and_then(|(_, part)| part.ok_or(crate::locator::LocatorError::EmptyPart))
        .map_err(|error| concat3(text, ": ", &error.to_string()))
}

struct Fields<'t>(JsonValue<'t>, i64, ReadData);

impl<'t> Fields<'t> {
    #[inline(never)]
    fn only(&self, keys: &str) -> Found<()> {
        match self
            .0
            .entries()
            .find(|(key, _)| *key != "op" && !keys.split(' ').any(|k| k == *key))
        {
            None => Ok(()),
            Some((key, _)) => err(Msg::UnknownField, &[key, &keys.replace(' ', ", ")]),
        }
    }

    #[inline(never)]
    fn one(&self, key: &str) -> Found<Option<JsonValue<'t>>> {
        let mut found = self.0.entries().filter(|(name, _)| *name == key);
        let first = found.next().map(|(_, value)| value);
        match found.next() {
            None => Ok(first),
            Some(_) => err(Msg::GiveOnce, &[key]),
        }
    }

    #[inline(never)]
    fn text(&self, key: &str) -> Found<Option<&'t str>> {
        self.one(key)?
            .map(|value| value.as_str().ok_or_else(|| msg(Msg::NotText, &[key])))
            .transpose()
    }

    #[inline(never)]
    fn need(&self, key: &str) -> Found<&'t str> {
        self.text(key)?.ok_or_else(|| msg(Msg::GiveField, &[key]))
    }

    #[inline(never)]
    fn owned(&self, key: &str) -> Found<String> {
        self.need(key).map(str::to_owned)
    }

    #[inline(never)]
    fn number(&self, key: &str) -> Found<Option<u32>> {
        let Some(value) = self.one(key)? else {
            return Ok(None);
        };
        match value.kind() {
            JsonKind::Number(raw) | JsonKind::String(raw) => raw.parse().map(Some).ok(),
            _ => None,
        }
        .ok_or_else(|| msg(Msg::NotWholeNumber, &[key]))
    }

    #[inline(never)]
    fn positive(&self, key: &str) -> Found<NonZeroU32> {
        let number = self
            .number(key)?
            .ok_or_else(|| msg(Msg::GiveField, &[key]))?;
        NonZeroU32::new(number).ok_or_else(|| msg(Msg::CountsFromOne, &[key]))
    }

    #[inline(never)]
    fn flag(&self, key: &str) -> Found<bool> {
        match self.one(key)?.map(|value| value.kind()) {
            None => Ok(false),
            Some(JsonKind::Bool(flag)) => Ok(flag),
            Some(_) => err(Msg::NotBool, &[key]),
        }
    }

    #[inline(never)]
    fn texts(&self, key: &str) -> Found<Vec<String>> {
        let mut texts = Vec::new();
        for (_, value) in self.0.entries().filter(|(name, _)| *name == key) {
            if matches!(value.kind(), JsonKind::Array) {
                for item in value.items() {
                    let text = item.as_str().ok_or_else(|| msg(Msg::NotText, &[key]))?;
                    texts.push(text.to_owned());
                }
            } else {
                let text = value.as_str().ok_or_else(|| msg(Msg::NotText, &[key]))?;
                texts.push(text.to_owned());
            }
        }
        Ok(texts)
    }

    #[inline(never)]
    fn slide(&self) -> Found<PageNo> {
        let number = self.positive("slide")?.get();
        PageNo::new(number).ok_or_else(|| msg(Msg::CountsFromOne, &["slide"]))
    }

    #[inline(never)]
    fn docx_target(&self) -> Found<DocxTarget> {
        Ok(match (self.paragraph()?, self.text("part")?) {
            (Some(_), Some(_)) => return err(Msg::OneTarget, &[]),
            (Some(paragraph), None) => DocxTarget::Paragraph(paragraph),
            (None, Some(part)) => DocxTarget::Part(part.to_owned()),
            (None, None) => DocxTarget::Body,
        })
    }

    #[inline(never)]
    fn attribution(&self) -> Found<Attribution> {
        let author = self.need("author")?;
        match self.text("date")? {
            Some(date) => Attribution::new(author, date),
            None => Attribution::at_unix_time(author, self.1),
        }
        .map_err(|error| error.to_string())
    }

    #[inline(never)]
    fn paragraph(&self) -> Found<Option<Paragraph>> {
        match (self.text("at")?, self.text("para-id")?) {
            (Some(_), Some(_)) => err(Msg::NotBothAtPara, &[]),
            (Some(at), None) => match locator_part(at)? {
                Part::DocBlock { block } => Ok(NonZeroU32::new(block.get()).map(Paragraph::Block)),
                part @ Part::Heading { .. } => Ok(Some(Paragraph::Section(part))),
                _ => err(Msg::NotParaBlock, &[at]),
            },
            (None, Some(id)) => u32::from_str_radix(id, 16)
                .map(|id| Some(Paragraph::ParaId(id)))
                .map_err(|_| msg(Msg::NotParaId, &[id])),
            (None, None) => Ok(None),
        }
    }

    #[inline(never)]
    fn cells(&self) -> Found<CellTarget> {
        let at = self.need("at")?;
        let range = match at.rsplit_once('/') {
            Some((sheet, cells)) => {
                let sheet = sheet.replace('#', "%23");
                if cells.contains(':') {
                    concat3(&sheet, "/", cells)
                } else {
                    concat_slices(&[&sheet, "/", cells, ":", cells])
                }
            }
            None => at.to_owned(),
        };
        match locator_part(&range)? {
            part @ Part::Range { .. } => Ok(CellTarget::Part(part)),
            _ => err(Msg::NotCellRange, &[at]),
        }
    }

    #[inline(never)]
    fn text_target(&self) -> Found<TextTarget> {
        let shape_given = self
            .0
            .entries()
            .any(|(name, _)| matches!(name, "slide" | "shape" | "paragraph" | "notes"));
        match self.text("at")? {
            Some(_) if shape_given => err(Msg::NotBothAtShape, &[]),
            Some(at) => locator_part(at).map(TextTarget::Part),
            None => Ok(TextTarget::Shape {
                slide: self.slide()?,
                shape: self
                    .number("shape")?
                    .ok_or_else(|| msg(Msg::GiveAtOrShape, &[]))?,
                paragraph: self
                    .number("paragraph")?
                    .map(|number| {
                        BlockNo::new(number).ok_or_else(|| msg(Msg::CountsFromOne, &["paragraph"]))
                    })
                    .transpose()?,
                notes: self.flag("notes")?,
            }),
        }
    }

    #[inline(never)]
    fn cell_value(&self) -> Found<CellValue> {
        let value = self.one("value")?.map(|value| value.kind());
        Ok(match (self.text("type")?, value) {
            (Some("empty"), None) | (None, Some(JsonKind::Null)) => CellValue::Empty,
            (_, None) => return err(Msg::GiveField, &["value"]),
            (Some("text") | None, Some(JsonKind::String(text)))
            | (Some("text"), Some(JsonKind::Number(text))) => CellValue::Text(text.to_owned()),
            (Some("number") | None, Some(JsonKind::Number(text)))
            | (Some("number"), Some(JsonKind::String(text))) => {
                CellValue::Number(text.parse().map_err(|_| msg(Msg::NotNumber, &[text]))?)
            }
            (Some("bool") | None, Some(JsonKind::Bool(flag))) => CellValue::Bool(flag),
            (Some("bool"), Some(JsonKind::String("true"))) => CellValue::Bool(true),
            (Some("bool"), Some(JsonKind::String("false"))) => CellValue::Bool(false),
            (Some("formula"), Some(JsonKind::String(text))) => CellValue::Formula(text.to_owned()),
            (Some(kind), _) => return err(Msg::WrongType, &[kind]),
            (None, Some(_)) => return err(Msg::BadValueKind, &[]),
        })
    }

    #[inline(never)]
    fn fill_data(&self, identity: &mut String) -> Found<BTreeMap<String, TemplateValue>> {
        let data = self.one("data")?;
        let mut map = match data {
            Some(value) => match value.kind() {
                JsonKind::String(path) => {
                    let bytes = (self.2)(path)?;
                    let text =
                        std::str::from_utf8(&bytes).map_err(|_| msg(Msg::NotUtf8, &[path]))?;
                    let tape = parse_value(text, DEFAULT_MAX_DEPTH)
                        .map_err(|error| msg(Msg::FileInvalidJson, &[path, &error.to_string()]))?;
                    let mut json = crate::ast::json::JsonWriter::new();
                    json.aeson_value(tape.root());
                    identity.push_str(&crate::shared::sha256_hex(json.into_string().as_bytes()));
                    template_map(tape.root(), "")?
                }
                _ => template_map(value, "")?,
            },
            None => BTreeMap::new(),
        };
        let sets = self.texts("set")?;
        if data.is_none() && sets.is_empty() {
            return err(Msg::GiveField, &["data"]);
        }
        for pair in sets {
            let Some((key, value)) = pair.split_once('=').filter(|(key, _)| !key.is_empty()) else {
                return err(Msg::UseSetPair, &[]);
            };
            map.insert(key.to_owned(), TemplateValue::Text(value.to_owned()));
        }
        Ok(map)
    }
}

/// Reads a JSON object of the fill data. `at` names the object in an error,
/// for example `tags[0]`, and is empty for the whole data.
#[inline(never)]
fn template_map(value: JsonValue<'_>, at: &str) -> Found<BTreeMap<String, TemplateValue>> {
    if !matches!(value.kind(), JsonKind::Object) {
        return if at.is_empty() {
            err(Msg::FillNotObject, &[])
        } else {
            err(Msg::PathFillNotObject, &[at])
        };
    }
    let mut map = BTreeMap::new();
    for (key, value) in value.entries() {
        let next = if at.is_empty() {
            key.to_owned()
        } else {
            concat3(at, ".", key)
        };
        map.insert(key.to_owned(), template_value(value, &next)?);
    }
    Ok(map)
}

#[inline(never)]
fn template_value(value: JsonValue<'_>, at: &str) -> Found<TemplateValue> {
    Ok(match value.kind() {
        JsonKind::Null => TemplateValue::Null,
        JsonKind::Bool(flag) => TemplateValue::Bool(flag),
        JsonKind::Number(text) | JsonKind::String(text) => TemplateValue::Text(text.to_owned()),
        JsonKind::Array => {
            let mut list = Vec::new();
            for (index, item) in value.items().enumerate() {
                let path = join_text!(at, "[", index, "]");
                list.push(template_map(item, &path)?);
            }
            TemplateValue::List(list)
        }
        JsonKind::Object => TemplateValue::Map(template_map(value, at)?),
    })
}
