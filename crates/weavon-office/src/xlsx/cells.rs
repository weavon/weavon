//! The cells of one worksheet and the items of the shared strings.

use std::borrow::Cow;

use weavon_archive::xml::{XmlBudget, XmlElement, decode_utf8};

use super::stream::{NotPlain, Stream};
use super::*;
use crate::package::PartXml;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CellKind {
    Number,
    Shared,
    Inline,
    Bool,
    Formula,
    Error,
    Other,
}

impl CellKind {
    fn of(name: Option<&str>) -> Self {
        match name {
            None | Some("n") => Self::Number,
            Some("s") => Self::Shared,
            Some("inlineStr") => Self::Inline,
            Some("b") => Self::Bool,
            Some("str") => Self::Formula,
            Some("e") => Self::Error,
            Some(_) => Self::Other,
        }
    }
}

/// One `c` element with a valid place.
pub(super) struct SheetCell<'a> {
    pub(super) place: CellPos,
    pub(super) kind: CellKind,
    pub(super) style: Option<usize>,
    /// The text of `v`.
    pub(super) value: Cow<'a, str>,
    /// The `is` of a cell of the kind `Inline`.
    pub(super) item: Option<Box<StringItem<'a>>>,
}

/// A string item: `si` in the shared strings, or `is` in an inline string
/// cell. It ignores the phonetic runs `rPh`.
#[derive(Default)]
pub(super) struct StringItem<'a> {
    /// The text of the item without rich-text runs.
    pub(super) plain: Option<Cow<'a, str>>,
    /// The text of each rich-text run, and whether it is struck out.
    pub(super) runs: Vec<(Cow<'a, str>, bool)>,
}

impl StringItem<'_> {
    /// Returns the text of the item. It joins the runs with no separator, so
    /// that `Hel` and `lo` give `Hello`.
    pub(super) fn text(&self) -> String {
        match &self.plain {
            Some(text) => text.clone().into_owned(),
            None => self.runs.iter().map(|(text, _)| &**text).collect(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        match &self.plain {
            Some(text) => text.is_empty(),
            None => self.runs.iter().all(|(text, _)| text.is_empty()),
        }
    }
}

/// Reads a worksheet. Returns the part without its rows when the rows are
/// plain XML, and the cells in document order. The cells are `None` when the
/// part has no `sheetData`.
pub(super) fn read_sheet<'a>(
    package: &Package<'_>,
    bytes: &'a [u8],
    ns: &str,
) -> Result<(PartXml, Option<Vec<SheetCell<'a>>>)> {
    if let Some((part, cells)) = plain_part(&package.xml_budget, bytes, "sheetData", 1, plain_rows)
    {
        let has_data = part.root.child(ns, "sheetData").is_some();
        return Ok((part, has_data.then_some(cells)));
    }
    let part = package.parse(bytes)?;
    let cells = part.root.child(ns, "sheetData").map(|data| {
        data.children_ns(ns, "row")
            .flat_map(|row| row.children_ns(ns, "c"))
            .filter_map(|cell| tree_cell(cell, ns))
            .collect()
    });
    Ok((part, cells))
}

/// Reads each `si` of a shared strings part.
pub(super) fn read_strings<T>(
    package: &Package<'_>,
    bytes: &[u8],
    ns: &str,
    each: impl Fn(StringItem<'_>) -> T,
) -> Result<Vec<T>> {
    let read = |stream: &mut Stream<'_>| {
        let mut items = Vec::new();
        while let Some(name) = stream.child()? {
            if name == "si" {
                items.push(each(plain_item(stream)?));
            } else {
                stream.skip()?;
            }
        }
        Ok(items)
    };
    if let Some((part, items)) = plain_part(&package.xml_budget, bytes, "sst", 0, read) {
        return Ok(if part.root.name.ns.as_deref() == Some(ns) {
            items
        } else {
            Vec::new()
        });
    }
    let part = package.parse(bytes)?;
    Ok(part
        .root
        .children_ns(ns, "si")
        .map(|item| each(tree_item(item, ns)))
        .collect())
}

fn plain_part<'a, T>(
    budget: &XmlBudget,
    bytes: &'a [u8],
    container: &'static str,
    depth: usize,
    read: impl FnOnce(&mut Stream<'a>) -> std::result::Result<T, NotPlain>,
) -> Option<(PartXml, T)> {
    let mut stream = Stream::open(decode_utf8(bytes).ok()?, container, budget)?;
    let content = read(&mut stream).ok()?;
    Some((stream.finish(container, depth)?, content))
}

fn plain_rows<'a>(stream: &mut Stream<'a>) -> std::result::Result<Vec<SheetCell<'a>>, NotPlain> {
    let mut cells = Vec::new();
    while let Some(name) = stream.child()? {
        if name != "row" {
            stream.skip()?;
            continue;
        }
        while let Some(name) = stream.child()? {
            match stream.attr("r").and_then(coordinate) {
                Some(place) if name == "c" => cells.push(plain_cell(stream, place)?),
                _ => stream.skip()?,
            }
        }
    }
    Ok(cells)
}

fn plain_cell<'a>(
    stream: &mut Stream<'a>,
    place: CellPos,
) -> std::result::Result<SheetCell<'a>, NotPlain> {
    let kind = CellKind::of(stream.attr("t"));
    let style = stream.attr("s").and_then(weavon_data::parse_usize);
    let mut value = None;
    let mut item = None;
    while let Some(name) = stream.child()? {
        match name {
            "v" if value.is_none() => value = Some(stream.text()?),
            "is" if kind == CellKind::Inline && item.is_none() => {
                item = Some(Box::new(plain_item(stream)?));
            }
            _ => stream.skip()?,
        }
    }
    Ok(SheetCell {
        place,
        kind,
        style,
        value: value.unwrap_or_default(),
        item,
    })
}

fn plain_item<'a>(stream: &mut Stream<'a>) -> std::result::Result<StringItem<'a>, NotPlain> {
    let mut item = StringItem::default();
    while let Some(name) = stream.child()? {
        match name {
            "t" if item.plain.is_none() => item.plain = Some(stream.text()?),
            "r" => {
                let mut text = None;
                let mut struck = None;
                while let Some(name) = stream.child()? {
                    match name {
                        "t" if text.is_none() => text = Some(stream.text()?),
                        "rPr" if struck.is_none() => struck = Some(plain_strike(stream)?),
                        _ => stream.skip()?,
                    }
                }
                item.runs
                    .push((text.unwrap_or_default(), struck.unwrap_or_default()));
            }
            _ => stream.skip()?,
        }
    }
    Ok(item)
}

fn plain_strike(stream: &mut Stream<'_>) -> std::result::Result<bool, NotPlain> {
    let mut struck = None;
    while let Some(name) = stream.child()? {
        if name == "strike" && struck.is_none() {
            struck = Some(is_struck(stream.attr("val")));
        }
        stream.skip()?;
    }
    Ok(struck.unwrap_or_default())
}

fn is_struck(value: Option<&str>) -> bool {
    value.is_none_or(|value| parse_excel_bool(value) == Some(true))
}

fn tree_cell(cell: &XmlElement, ns: &str) -> Option<SheetCell<'static>> {
    let kind = CellKind::of(cell.attr_unqualified("t"));
    Some(SheetCell {
        place: cell.attr_unqualified("r").and_then(coordinate)?,
        kind,
        style: index(cell, "s"),
        value: child_text(cell, ns, "v").unwrap_or_default(),
        item: cell
            .child(ns, "is")
            .filter(|_| kind == CellKind::Inline)
            .map(|item| Box::new(tree_item(item, ns))),
    })
}

fn tree_item(item: &XmlElement, ns: &str) -> StringItem<'static> {
    StringItem {
        plain: child_text(item, ns, "t"),
        runs: item
            .children_ns(ns, "r")
            .map(|run| {
                let struck = run
                    .child(ns, "rPr")
                    .and_then(|props| props.child(ns, "strike"))
                    .is_some_and(|strike| is_struck(strike.attr_unqualified("val")));
                (child_text(run, ns, "t").unwrap_or_default(), struck)
            })
            .collect(),
    }
}

fn child_text(element: &XmlElement, ns: &str, name: &str) -> Option<Cow<'static, str>> {
    element
        .child(ns, name)
        .map(|child| Cow::Owned(child.text().into_string()))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{S, build_workbook, read_xlsx_table};
    use super::*;

    const ROWS: &str = r#"
<row r="2"><c r="B2" t="str" s='0'><f>A &amp; B</f><v>One &lt; two</v></c><c r="D2"><v>0.10</v></c><c/></row>
<row r="3" x:d="1"><c r="B3" t="b"><v>1</v><v>0</v></c><c r="C3" t="inlineStr"><is><r><rPr><strike/></rPr><t xml:space="preserve">Old </t></r><r><t>new</t></r><rPh><t>no</t></rPh></is></c></row>
<row><c r="B3" t="e"><v>#N/A</v></c><other r="Z9"/>text</row>"#;

    fn workbook(rows: &str) -> Vec<u8> {
        build_workbook(&format!(
            r#"<worksheet xmlns="{S}" xmlns:x="urn:x"><sheetData>{rows}</sheetData></worksheet>"#
        ))
    }

    fn read(rows: &str, max_xml_memory: u64) -> std::result::Result<String, String> {
        let mut context = Context::pure().with_compat(weavon_core::CompatMode::Native);
        let limits = context.conversion_limits();
        context.set_conversion_limits(limits.with_max_xml_memory(max_xml_memory));
        read_xlsx_table(&workbook(rows), &mut context)
            .map(|table| format!("{table:?}"))
            .map_err(|error| error.to_string())
    }

    #[test]
    fn each_form_of_the_same_rows_gives_the_same_table_and_uses_the_same_memory() {
        // The space in the end tag needs the tree parser.
        let tree_rows = ROWS.replacen("</row>", "</row >", 1);
        let expected = read(&tree_rows, u64::MAX).unwrap();
        for part in ["One", "0.1", "#N/A", "Strikeout", "new"] {
            assert!(expected.contains(part), "{part} is not in {expected}");
        }
        assert_eq!(read(ROWS, u64::MAX).unwrap(), expected);

        let (mut refused, mut enough) = (0, 1 << 20);
        while enough - refused > 1 {
            let limit = refused + (enough - refused) / 2;
            if read(&tree_rows, limit).is_ok() {
                enough = limit;
            } else {
                refused = limit;
            }
        }
        assert_eq!(read(ROWS, enough).unwrap(), expected);
        assert_eq!(read(ROWS, refused), read(&tree_rows, refused));
        assert!(read(ROWS, refused).is_err());
    }

    #[test]
    fn invalid_xml_in_a_row_is_an_error() {
        for row in [
            r#"<row><c r="A1"><v>1</c></row>"#,
            r#"<row><c r="A1" r="A2"><v>1</v></c></row>"#,
            r#"<row><c r="A1" q:t="s"><v>1</v></c></row>"#,
            r#"<row><c r="A1"><v>&none;</v></c></row>"#,
            r#"<row><c r=A1><v>1</v></c></row>"#,
            r#"<row></row></sheetData><sheetData>"#,
            "<row>",
        ] {
            let result = read(row, u64::MAX);
            let same = read(&format!("<row ></row ><!-- -->{row}"), u64::MAX);
            assert_eq!(result.is_err(), same.is_err(), "{row}");
        }
        assert!(read(r#"<row><c r="A1"><v>1</c></row>"#, u64::MAX).is_err());
    }
}
