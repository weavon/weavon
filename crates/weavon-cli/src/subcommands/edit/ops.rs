use crate::Result;
use crate::lists::CollectVec as _;
use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU32;
use std::path::Path;

use weavon::ast::json::{DEFAULT_MAX_DEPTH, JsonKind, JsonValue, parse_value};
use weavon::formats::format_from_extension;
use weavon::locator::{BlockNo, PageNo, Part, RowNo, parse_locator};
use weavon::shared::archive_timestamp;
use weavon::{Context, FormatId, Limits};
use weavon_docx::edit::{Attribution, DocxInsert, MissingKeyPolicy, TemplateValue};
use weavon_office::charts::{ChartKind, ChartSpec};
use weavon_office::edit::{CellTarget, CellValue, PptxEdit, TextTarget, XlsxEdit};

const MAX_DATA_BYTES: usize = 16 << 20;

type Found<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Docx,
    Xlsx,
    Pptx,
}

impl Format {
    pub(super) fn of(file: &str) -> Result<Self> {
        match format_from_extension(file).and_then(FormatId::from_name) {
            Some(FormatId::Docx) => Ok(Format::Docx),
            Some(FormatId::Xlsx) => Ok(Format::Xlsx),
            Some(FormatId::Pptx) => Ok(Format::Pptx),
            _ => Err(opt_err!("{} is not a .docx, .xlsx or .pptx file.", file)),
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Format::Docx => "DOCX",
            Format::Xlsx => "XLSX",
            Format::Pptx => "PPTX",
        })
    }
}

pub(super) use weavon::edit::{CommentOn, DocxTarget, Op, Paragraph};

#[inline(never)]
pub(super) fn parse(spec: &str, format: Format) -> Found<(Vec<Op>, String)> {
    let tape = parse_value(spec, DEFAULT_MAX_DEPTH)
        .map_err(|error| say!("The SPEC is not valid JSON: {}", display: error))?;
    let root = tape.root();
    let items: Vec<JsonValue<'_>> = match root.kind() {
        JsonKind::Array => root.items().collect_vec(),
        _ => vec![root],
    };
    if items.is_empty() {
        return Err(cold!("The SPEC has no operation.").into());
    }
    let numbered = items.len() > 1;
    let mut identity = weavon::ast::json::JsonWriter::new();
    identity.array(|w| {
        for item in &items {
            w.item(|w| {
                w.aeson_value(*item);
            });
        }
    });
    let mut identity = identity.into_string();
    let ops: Vec<Op> = items
        .into_iter()
        .enumerate()
        .map(|(at, item)| {
            op(format, &Fields(item), &mut identity).map_err(|error| {
                if numbered {
                    say!("Operation {}: {}", display: at + 1, error)
                } else {
                    error
                }
            })
        })
        .try_collect_vec()?;
    Ok((ops, identity))
}

#[inline(never)]
fn op(format: Format, f: &Fields<'_>, identity: &mut String) -> Found<Op> {
    if !matches!(f.0.kind(), JsonKind::Object) {
        return Err(cold!("Each operation is a JSON object.").into());
    }
    let name = f.need("op")?;
    Ok(match (format, name) {
        (Format::Docx, "replace-text") => {
            f.only(&[
                "find",
                "replace",
                "all",
                "at",
                "para-id",
                "part",
                "track-changes",
                "author",
                "date",
            ])?;
            let track = if f.flag("track-changes")? {
                Some(f.attribution()?)
            } else if f.one("author")?.is_some() || f.one("date")?.is_some() {
                return Err(cold!("Give author and date only with track-changes.").into());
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
        (Format::Docx, "comment") => {
            f.only(&["text", "author", "date", "find", "at", "para-id"])?;
            let on = match (f.text("find")?, f.paragraph()?) {
                (Some(find), paragraph) => CommentOn::Text {
                    target: paragraph.map_or(DocxTarget::Body, DocxTarget::Paragraph),
                    find: find.to_owned(),
                },
                (None, Some(paragraph)) => CommentOn::Paragraph(paragraph),
                (None, None) => return Err(cold!("Give find, at or para-id.").into()),
            };
            Op::DocxComment {
                on,
                text: f.owned("text")?,
                by: f.attribution()?,
            }
        }
        (Format::Docx, "insert-paragraph") => {
            f.only(&["text", "at", "para-id"])?;
            Op::DocxParagraph {
                after: f.paragraph()?.ok_or_else(|| cold!("Give at or para-id."))?,
                text: f.owned("text")?,
            }
        }
        (Format::Docx, "insert-table-row") => {
            f.only(&["table", "after-row", "cell"])?;
            Op::DocxRow(DocxInsert::TableRow {
                table: f.positive("table")?,
                after_row: f.number("after-row")?.ok_or("Give after-row.")?,
                cells: f.texts("cell")?,
            })
        }
        (Format::Docx, "fill") => {
            f.only(&["data", "missing", "set"])?;
            let missing = match f.text("missing")? {
                None | Some("error") => MissingKeyPolicy::Error,
                Some("keep") => MissingKeyPolicy::Keep,
                Some("empty") => MissingKeyPolicy::Empty,
                Some(other) => {
                    return Err(say!("missing is {}, not error, keep or empty.", other));
                }
            };
            Op::DocxFill {
                data: f.fill_data(identity)?,
                missing,
            }
        }
        (Format::Xlsx, "set-cell") => {
            f.only(&["at", "value", "type"])?;
            Op::Xlsx(XlsxEdit::SetCells {
                target: f.cells()?,
                values: vec![vec![f.cell_value()?]],
            })
        }
        (Format::Xlsx, "replace-text") => {
            f.only(&["at", "find", "replace", "all"])?;
            Op::Xlsx(XlsxEdit::ReplaceText {
                target: f.cells()?,
                find: f.owned("find")?,
                replace: f.owned("replace")?,
                all: f.flag("all")?,
            })
        }
        (Format::Xlsx, "insert-row" | "delete-row") => {
            f.only(&["sheet", "row", "count"])?;
            let sheet = f.owned("sheet")?;
            let at = RowNo::new(f.positive("row")?.get())
                .ok_or_else(|| cold!("The row is after the last row."))?;
            let count = f.number("count")?.map_or(Ok(NonZeroU32::MIN), |count| {
                NonZeroU32::new(count).ok_or("count is 0.")
            })?;
            Op::Xlsx(match name {
                "insert-row" => XlsxEdit::InsertRows { sheet, at, count },
                _ => XlsxEdit::DeleteRows { sheet, at, count },
            })
        }
        (Format::Xlsx, "chart") => {
            f.only(&["at", "type", "title"])?;
            let mut spec = ChartSpec::new(chart_kind(f.need("type")?)?);
            spec.title = f.text("title")?.map(str::to_owned);
            Op::XlsxChart {
                range: f.cells()?,
                spec,
            }
        }
        (Format::Pptx, "replace-text") => {
            f.only(&[
                "find",
                "replace",
                "all",
                "at",
                "slide",
                "shape",
                "paragraph",
                "notes",
            ])?;
            Op::Pptx(PptxEdit::ReplaceText {
                target: f.text_target()?,
                find: f.owned("find")?,
                replace: f.owned("replace")?,
                all: f.flag("all")?,
            })
        }
        (Format::Pptx, "insert-slide") => {
            f.only(&["slide", "title", "body"])?;
            Op::Pptx(PptxEdit::InsertSlide {
                to: f.slide()?,
                title: f.owned("title")?,
                body: f.texts("body")?,
            })
        }
        (Format::Pptx, "chart") => {
            f.only(&["slide", "spec"])?;
            Op::PptxChart {
                slide: f.slide()?,
                spec: ChartSpec::parse_block(f.need("spec")?, &Limits::default())
                    .map_err(|error| error.to_string())?,
            }
        }
        _ => return Err(say!("{} files have no operation {}.", display: format, name)),
    })
}

#[cold]
#[inline(never)]
fn chart_kind(name: &str) -> Found<ChartKind> {
    Ok(match name {
        "bar" | "column" => ChartKind::Column,
        "hbar" => ChartKind::Bar,
        "line" => ChartKind::Line,
        "area" => ChartKind::Area,
        "pie" => ChartKind::Pie,
        "scatter" => ChartKind::Scatter,
        _ => {
            return Err(say!(
                "type is {}, not bar, hbar, line, area, pie or scatter.",
                name
            ));
        }
    })
}

fn locator_part(text: &str) -> Found<Part> {
    parse_locator("-", Some(text))
        .and_then(|(_, part)| part.ok_or(weavon::locator::LocatorError::EmptyPart))
        .map_err(|error| format!("{text}: {error}"))
}

struct Fields<'t>(JsonValue<'t>);

impl<'t> Fields<'t> {
    #[inline(never)]
    fn only(&self, keys: &[&str]) -> Found<()> {
        match self
            .0
            .entries()
            .find(|(key, _)| *key != "op" && !keys.contains(key))
        {
            None => Ok(()),
            Some((key, _)) => Err(say!(
                "The operation has no field {}. Its fields are {}.",
                key,
                keys.join(", ")
            )),
        }
    }

    #[inline(never)]
    fn one(&self, key: &str) -> Found<Option<JsonValue<'t>>> {
        let mut found = self.0.entries().filter(|(name, _)| *name == key);
        let first = found.next().map(|(_, value)| value);
        match found.next() {
            None => Ok(first),
            Some(_) => Err(say!("Give {} once.", key)),
        }
    }

    #[inline(never)]
    fn text(&self, key: &str) -> Found<Option<&'t str>> {
        self.one(key)?
            .map(|value| value.as_str().ok_or_else(|| say!("{} is not text.", key)))
            .transpose()
    }

    #[inline(never)]
    fn need(&self, key: &str) -> Found<&'t str> {
        self.text(key)?.ok_or_else(|| say!("Give {}.", key))
    }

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
        .ok_or_else(|| say!("{} is not a whole number.", key))
    }

    fn positive(&self, key: &str) -> Found<NonZeroU32> {
        let number = self.number(key)?.ok_or_else(|| say!("Give {}.", key))?;
        NonZeroU32::new(number).ok_or_else(|| say!("{} is 0, and it counts from 1.", key))
    }

    fn flag(&self, key: &str) -> Found<bool> {
        match self.one(key)?.map(|value| value.kind()) {
            None => Ok(false),
            Some(JsonKind::Bool(flag)) => Ok(flag),
            Some(_) => Err(say!("{} is not true or false.", key)),
        }
    }

    fn texts(&self, key: &str) -> Found<Vec<String>> {
        let mut texts = Vec::new();
        for (_, value) in self.0.entries().filter(|(name, _)| *name == key) {
            let items: Vec<JsonValue<'t>> = match value.kind() {
                JsonKind::Array => value.items().collect_vec(),
                _ => vec![value],
            };
            for item in items {
                let text = item.as_str().ok_or_else(|| say!("{} is not text.", key))?;
                texts.push(text.to_owned());
            }
        }
        Ok(texts)
    }

    fn slide(&self) -> Found<PageNo> {
        let number = self.number("slide")?.ok_or("Give slide.")?;
        PageNo::new(number).ok_or_else(|| cold!("slide is 0, and it counts from 1.").into())
    }

    fn docx_target(&self) -> Found<DocxTarget> {
        Ok(match (self.paragraph()?, self.text("part")?) {
            (Some(_), Some(_)) => return Err(cold!("Give one of at, para-id and part.").into()),
            (Some(paragraph), None) => DocxTarget::Paragraph(paragraph),
            (None, Some(part)) => DocxTarget::Part(part.to_owned()),
            (None, None) => DocxTarget::Body,
        })
    }

    fn attribution(&self) -> Found<Attribution> {
        let author = self.need("author")?;
        match self.text("date")? {
            Some(date) => Attribution::new(author, date),
            None => Attribution::at_unix_time(author, archive_timestamp(&mut Context::native())),
        }
        .map_err(|error| error.to_string())
    }

    fn paragraph(&self) -> Found<Option<Paragraph>> {
        match (self.text("at")?, self.text("para-id")?) {
            (Some(_), Some(_)) => Err(cold!("Give at or para-id, not both.").into()),
            (Some(at), None) => match locator_part(at)? {
                Part::DocBlock { block } => Ok(NonZeroU32::new(block.get()).map(Paragraph::Block)),
                part @ Part::Heading { .. } => Ok(Some(Paragraph::Section(part))),
                _ => Err(say!("{} is not a paragraph block such as b12.", at)),
            },
            (None, Some(id)) => u32::from_str_radix(id, 16)
                .map(|id| Some(Paragraph::ParaId(id)))
                .map_err(|_| say!("{} is not a w14:paraId of hex digits.", id)),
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
                    weavon_data::concat3(&sheet, "/", cells)
                } else {
                    weavon_data::concat4(&sheet, "/", cells, &weavon_data::concat2(":", cells))
                }
            }
            None => at.to_owned(),
        };
        match locator_part(&range)? {
            part @ Part::Range { .. } => Ok(CellTarget::Part(part)),
            _ => Err(say!(
                "{} is not a cell or a range such as Data/B2 or Data/A1:C9.",
                at
            )),
        }
    }

    #[cold]
    #[inline(never)]
    fn text_target(&self) -> Found<TextTarget> {
        let shape_given = ["slide", "shape", "paragraph", "notes"]
            .iter()
            .any(|key| self.0.entries().any(|(name, _)| name == *key));
        match self.text("at")? {
            Some(_) if shape_given => Err(cold!("Give at, or slide and shape, not both.").into()),
            Some(at) => locator_part(at).map(TextTarget::Part),
            None => Ok(TextTarget::Shape {
                slide: self.slide()?,
                shape: self
                    .number("shape")?
                    .ok_or_else(|| cold!("Give at, or slide and shape."))?,
                paragraph: self
                    .number("paragraph")?
                    .map(|number| {
                        BlockNo::new(number)
                            .ok_or_else(|| cold!("paragraph is 0, and it counts from 1."))
                    })
                    .transpose()?,
                notes: self.flag("notes")?,
            }),
        }
    }

    #[cold]
    #[inline(never)]
    fn cell_value(&self) -> Found<CellValue> {
        let value = self.one("value")?.map(|value| value.kind());
        Ok(match (self.text("type")?, value) {
            (Some("empty"), None) | (None, Some(JsonKind::Null)) => CellValue::Empty,
            (_, None) => return Err("Give value.".into()),
            (Some("text") | None, Some(JsonKind::String(text)))
            | (Some("text"), Some(JsonKind::Number(text))) => CellValue::Text(text.to_owned()),
            (Some("number") | None, Some(JsonKind::Number(text)))
            | (Some("number"), Some(JsonKind::String(text))) => CellValue::Number(
                text.parse()
                    .map_err(|_| say!("value {} is not a number.", text))?,
            ),
            (Some("bool") | None, Some(JsonKind::Bool(flag))) => CellValue::Bool(flag),
            (Some("bool"), Some(JsonKind::String("true"))) => CellValue::Bool(true),
            (Some("bool"), Some(JsonKind::String("false"))) => CellValue::Bool(false),
            (Some("formula"), Some(JsonKind::String(text))) => CellValue::Formula(text.to_owned()),
            (Some(kind), _) => return Err(say!("The value is not of type {}.", kind)),
            (None, Some(_)) => {
                return Err(cold!("value is not text, a number, true, false or null.").into());
            }
        })
    }

    #[cold]
    #[inline(never)]
    fn fill_data(&self, identity: &mut String) -> Found<BTreeMap<String, TemplateValue>> {
        let data = self.one("data")?;
        let mut map = match data {
            Some(value) => match value.kind() {
                JsonKind::String(path) => {
                    let bytes = super::read(Path::new(path), MAX_DATA_BYTES)
                        .map_err(|error| error.to_string())?;
                    let text = std::str::from_utf8(&bytes)
                        .map_err(|_| say!("{} is not UTF-8 text.", path))?;
                    let tape = parse_value(text, DEFAULT_MAX_DEPTH)
                        .map_err(|error| say!("{} is not valid JSON: {}", display: path, error))?;
                    let mut json = weavon::ast::json::JsonWriter::new();
                    json.aeson_value(tape.root());
                    identity.push_str(&weavon::shared::sha256_hex(json.into_string().as_bytes()));
                    template_map(tape.root(), "")?
                }
                _ => template_map(value, "")?,
            },
            None => BTreeMap::new(),
        };
        let sets = self.texts("set")?;
        if data.is_none() && sets.is_empty() {
            return Err("Give data.".into());
        }
        for pair in sets {
            let Some((key, value)) = pair.split_once('=').filter(|(key, _)| !key.is_empty()) else {
                return Err("Use --set NAME=VALUE.".into());
            };
            map.insert(key.to_owned(), TemplateValue::Text(value.to_owned()));
        }
        Ok(map)
    }
}

/// Reads a JSON object of the fill data. `at` names the object in an error,
/// for example `tags[0]`, and is empty for the whole data.
#[cold]
#[inline(never)]
fn template_map(value: JsonValue<'_>, at: &str) -> Found<BTreeMap<String, TemplateValue>> {
    if !matches!(value.kind(), JsonKind::Object) {
        return Err(if at.is_empty() {
            cold!("The fill data is not a JSON object.").into()
        } else {
            say!("{} in the fill data is not a JSON object.", at)
        });
    }
    let mut map = BTreeMap::new();
    for (key, value) in value.entries() {
        let at = if at.is_empty() {
            key.to_owned()
        } else {
            format!("{at}.{key}")
        };
        map.insert(key.to_owned(), template_value(value, &at)?);
    }
    Ok(map)
}

fn template_value(value: JsonValue<'_>, at: &str) -> Found<TemplateValue> {
    Ok(match value.kind() {
        JsonKind::Null => TemplateValue::Null,
        JsonKind::Bool(flag) => TemplateValue::Bool(flag),
        JsonKind::Number(text) | JsonKind::String(text) => TemplateValue::Text(text.to_owned()),
        JsonKind::Array => {
            let item = |(index, item)| template_map(item, &format!("{at}[{index}]"));
            TemplateValue::List(value.items().enumerate().map(item).try_collect_vec()?)
        }
        JsonKind::Object => TemplateValue::Map(template_map(value, at)?),
    })
}
