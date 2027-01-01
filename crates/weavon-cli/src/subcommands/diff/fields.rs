use super::super::docx_parts::{is_wml_element, open_docx, read_xml_part};
use crate::Result;
use crate::lists::CollectVec as _;
use weavon::Context;
use weavon::ast::json::{JsonWriter, value_to_json};
use weavon::ast::{Block, Inline, MetaValue, Pandoc, SortCold as _, Text};
use weavon::shared::{IntoText, stringify_meta};
use weavon_archive::xml::{XmlBudget, XmlElement, XmlNode};
use weavon_office::{
    SheetValue, XlsxCellDiff, XlsxCellState, XlsxDefinedNameDiff, XlsxWorkbookDiff,
};

#[cfg(test)]
thread_local! {
    static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn record_work(n: usize) {
    WORK.with(|work| work.set(work.get().saturating_add(n as u64)));
}

#[cfg(not(test))]
#[inline(always)]
fn record_work(_n: usize) {}

pub(super) type Parts = Vec<(String, String, String)>;

fn unique_keys<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut keys = keys.collect_vec();
    keys.sort_cold();
    keys.dedup();
    keys
}

#[cold]
#[inline(never)]
pub(super) fn docx_parts(bytes: &[u8], context: &Context) -> Result<Parts> {
    let mut archive = open_docx(bytes, context)?;
    let budget = XmlBudget::for_document(context);
    let mut parts = Parts::new();
    let names = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect_vec();
    for name in names {
        let key = name.to_ascii_lowercase();
        let body = key == "word/document.xml";
        if !body
            && key != "word/comments.xml"
            && !(key.ends_with(".xml")
                && (key.starts_with("word/header") || key.starts_with("word/footer")))
        {
            continue;
        }
        context.check_deadline()?;
        let doc = read_xml_part(&mut archive, &name, &budget)?;
        let text = part_text(&doc.root, body);
        if !text.is_empty() {
            let label = if body {
                format!("{name} text box")
            } else {
                name
            };
            record_work(1);
            parts.push((key, label, text));
        }
    }
    record_work(parts.len());
    parts.reverse();
    parts.sort_cold_by(|a, b| {
        record_work(1);
        a.0.cmp(&b.0)
    });
    parts.dedup_by(|a, b| {
        record_work(1);
        a.0 == b.0
    });
    Ok(parts)
}

fn find_part<'a>(parts: &'a Parts, key: &str) -> Option<&'a (String, String, String)> {
    parts
        .binary_search_by(|(k, _, _)| {
            record_work(1);
            k.as_str().cmp(key)
        })
        .ok()
        .and_then(|pos| parts.get(pos))
}

#[cold]
#[inline(never)]
fn part_text(root: &XmlElement, boxes_only: bool) -> String {
    const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

    #[derive(Clone, Copy, PartialEq)]
    enum Reader {
        Body,
        Run,
        Drawing,
        Shape,
        Skipped,
    }

    let reader = if boxes_only {
        Reader::Body
    } else {
        Reader::Skipped
    };
    let mut text = String::new();
    let mut stack = vec![(root, reader, !boxes_only)];
    let mut first_box = false;
    while let Some((elem, reader, active)) = stack.pop() {
        if elem.name.local == "AlternateContent" && elem.name.ns.as_deref() == Some(MC) {
            let choice = elem.child(MC, "Choice");
            let fallback = elem.child(MC, "Fallback");
            let (branch, reader) = match (reader, fallback) {
                (Reader::Run, Some(run)) => (Some(run), Reader::Run),
                (Reader::Run, None) => (choice, Reader::Skipped),
                _ => (choice.or(fallback), reader),
            };
            if let Some(branch) = branch {
                for child in branch.children.iter().rev() {
                    if let XmlNode::Element(child) = child {
                        stack.push((child, reader, active));
                    }
                }
            }
            continue;
        }
        let content = is_wml_element(elem, "txbxContent");
        let reader = match reader {
            Reader::Body if is_wml_element(elem, "r") => Reader::Run,
            Reader::Run if is_wml_element(elem, "pict object") => continue,
            Reader::Run if is_wml_element(elem, "drawing") => Reader::Drawing,
            Reader::Drawing
                if matches!(elem.name.local.as_str(), "anchor" | "inline")
                    && matches!(
                        elem.name.ns.as_deref(),
                        Some(
                            "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                                | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"
                        )
                    ) =>
            {
                first_box = true;
                Reader::Shape
            }
            Reader::Shape if content && std::mem::take(&mut first_box) => continue,
            Reader::Run | Reader::Drawing => Reader::Skipped,
            _ => reader,
        };
        let active = active
            || content
            || elem.name.local == "txbx"
                && elem.name.ns.as_deref()
                    == Some("http://schemas.microsoft.com/office/word/2010/wordprocessingShape");
        if active {
            let drawing = matches!(
                elem.name.ns.as_deref(),
                Some(
                    "http://schemas.openxmlformats.org/drawingml/2006/main"
                        | "http://purl.oclc.org/ooxml/drawingml/main"
                )
            );
            if is_wml_element(elem, "t") || drawing && elem.name.local == "t" {
                text.push_str(&elem.text());
            } else if is_wml_element(elem, "tab") {
                text.push('\t');
            } else if is_wml_element(elem, "br cr")
                || drawing && elem.name.local == "br"
                || !text.is_empty()
                    && (is_wml_element(elem, "p") || drawing && elem.name.local == "p")
            {
                text.push('\n');
            }
        }
        for child in elem.children.iter().rev() {
            if let XmlNode::Element(child) = child {
                stack.push((child, reader, active));
            }
        }
    }
    text
}

#[cold]
#[inline(never)]
pub(super) fn append_changes(
    old: &mut Pandoc,
    new: &mut Pandoc,
    old_parts: Option<Parts>,
    new_parts: Option<Parts>,
) -> Vec<String> {
    let mut labels = Vec::new();
    let mut append = |label: String, before: Option<&str>, after: Option<&str>| {
        for (blocks, value) in [(&mut old.blocks, before), (&mut new.blocks, after)] {
            if let Some(value) = value {
                push_labeled_para(blocks, &label, value);
            }
        }
        labels.push(label);
    };
    if old.meta != new.meta {
        let keys = unique_keys(old.meta.0.keys().chain(new.meta.0.keys()).map(Text::as_str));
        let mut changed = false;
        for key in keys {
            let before = old.meta.get(key);
            let after = new.meta.get(key);
            if before == after {
                continue;
            }
            changed = true;
            let mut values = [before, after].map(|value| {
                value.map(|v| match v {
                    MetaValue::MetaList(_) | MetaValue::MetaMap(_) => Text::from(value_to_json(v)),
                    _ => stringify_meta(v),
                })
            });
            if values[0] == values[1] {
                values = [before, after].map(|value| value.map(|v| Text::from(value_to_json(v))));
            }
            append(
                format!("Metadata {key}"),
                values[0].as_deref(),
                values[1].as_deref(),
            );
        }
        if !changed {
            let order =
                |meta: &weavon::ast::Meta| meta.0.keys().map(Text::as_str).collect_vec().join(", ");
            append(
                "Metadata order".to_owned(),
                Some(&order(&old.meta)),
                Some(&order(&new.meta)),
            );
        }
    }
    if let (Some(before), Some(after)) = (old_parts, new_parts) {
        let keys = unique_keys(
            before
                .iter()
                .chain(after.iter())
                .map(|(k, _, _)| k.as_str()),
        );
        for key in keys {
            let a = find_part(&before, key);
            let b = find_part(&after, key);
            let [left, right] = [a, b].map(|part| part.map(|(_, _, text)| text.as_str()));
            if left != right
                && let Some((_, name, _)) = b.or(a)
            {
                append(name.clone(), left, right);
            }
        }
    }
    labels
}

#[cold]
#[inline(never)]
fn push_sheet_value(out: &mut String, value: &SheetValue) {
    match value {
        SheetValue::Empty => out.push_str("none"),
        SheetValue::Bool(true) => out.push_str("bool TRUE"),
        SheetValue::Bool(false) => out.push_str("bool FALSE"),
        SheetValue::Number(n) => {
            out.push_str("number ");
            out.push_str(n);
        }
        SheetValue::String(s) => {
            out.push_str("string ");
            out.push_str(s);
        }
        SheetValue::Error(e) => {
            out.push_str("error ");
            out.push_str(e);
        }
    }
}

#[cold]
#[inline(never)]
fn format_cell_state(state: &XlsxCellState) -> String {
    let mut out = String::from("formula: ");
    out.push_str(state.formula.as_deref().unwrap_or("none"));
    out.push_str(", value: ");
    push_sheet_value(&mut out, &state.value);
    out.push_str(", cached: ");
    match &state.cached {
        Some(v) => push_sheet_value(&mut out, v),
        None if state.uncached => out.push_str("uncached"),
        None => out.push_str("none"),
    }
    if let Some(range_ref) = &state.formula_ref {
        out.push_str(", ref: ");
        out.push_str(range_ref);
    }
    if !state.defined_names.is_empty() {
        out.push_str(", names: ");
        for (i, (name, target)) in state.defined_names.iter().enumerate() {
            if i > 0 {
                out.push_str("; ");
            }
            out.push_str(name);
            out.push('=');
            out.push_str(target);
        }
    }
    out
}

#[cold]
#[inline(never)]
fn push_labeled_para(blocks: &mut Vec<Block>, label: &str, text: &str) {
    let mut inlines = Vec::new();
    for field in [label, text] {
        if !inlines.is_empty() {
            inlines.push(Inline::Space);
        }
        for chunk in field.split_inclusive(char::is_whitespace) {
            let word = chunk.trim_end();
            if !word.is_empty() {
                inlines.push(Inline::Str(word.into_text()));
            }
            if chunk.ends_with(['\n', '\r']) {
                inlines.push(Inline::SoftBreak);
            } else if word.len() != chunk.len() {
                inlines.push(Inline::Space);
            }
        }
    }
    blocks.push(Block::Para(inlines));
}

#[cold]
#[inline(never)]
pub(super) fn append_xlsx_changes(
    old: &mut Pandoc,
    new: &mut Pandoc,
    diff: &XlsxWorkbookDiff,
) -> Vec<String> {
    let mut labels = Vec::new();
    for cell in &diff.cells {
        if !cell.has_formula_or_type_change() {
            continue;
        }
        let label = weavon_data::concat3(&cell.sheet, "!", &cell.cell);
        if let Some(state) = &cell.old {
            push_labeled_para(&mut old.blocks, &label, &format_cell_state(state));
        }
        if let Some(state) = &cell.new {
            push_labeled_para(&mut new.blocks, &label, &format_cell_state(state));
        }
        labels.push(label);
    }
    for name in &diff.defined_names {
        let label = match &name.sheet {
            Some(sheet) => weavon_data::concat4("Defined name ", sheet, "!", &name.name),
            None => weavon_data::concat2("Defined name ", &name.name),
        };
        if let Some(before) = &name.old {
            push_labeled_para(&mut old.blocks, &label, before);
        }
        if let Some(after) = &name.new {
            push_labeled_para(&mut new.blocks, &label, after);
        }
        labels.push(label);
    }
    labels
}

#[cold]
#[inline(never)]
fn write_opt_sheet_value(out: &mut JsonWriter, value: Option<&SheetValue>) {
    match value {
        None | Some(SheetValue::Empty) => {
            out.null();
        }
        Some(SheetValue::Bool(flag)) => {
            out.object(|out| {
                out.field_str("type", "bool").field_bool("value", *flag);
            });
        }
        Some(SheetValue::Number(text) | SheetValue::String(text) | SheetValue::Error(text)) => {
            let kind = match value {
                Some(SheetValue::Number(_)) => "number",
                Some(SheetValue::Error(_)) => "error",
                _ => "string",
            };
            out.object(|out| {
                out.field_str("type", kind).field_str("value", text);
            });
        }
    }
}

fn write_defined_name_map(out: &mut JsonWriter, names: &[(String, String)]) {
    out.object(|out| {
        for (name, target) in names {
            out.field_str(name, target);
        }
    });
}

#[cold]
#[inline(never)]
pub(super) fn xlsx_cells_json(diffs: &[XlsxCellDiff]) -> String {
    let mut json = JsonWriter::new();
    json.array(|out| {
        for diff in diffs {
            out.item(|out| {
                out.object(|out| {
                    out.field_str("sheet", &diff.sheet)
                        .field_str("cell", &diff.cell)
                        .field_opt_str("old_formula", diff.old_formula())
                        .field_opt_str("new_formula", diff.new_formula());
                    if diff.old_formula_ref().is_some() || diff.new_formula_ref().is_some() {
                        out.field_opt_str("old_formula_ref", diff.old_formula_ref())
                            .field_opt_str("new_formula_ref", diff.new_formula_ref());
                    }
                    if !diff.old_defined_names().is_empty() || !diff.new_defined_names().is_empty()
                    {
                        out.field("old_defined_names", |out| {
                            write_defined_name_map(out, diff.old_defined_names());
                        })
                        .field("new_defined_names", |out| {
                            write_defined_name_map(out, diff.new_defined_names());
                        });
                    }
                    out.field("old_value", |out| {
                        write_opt_sheet_value(out, diff.old.as_ref().map(|s| &s.value));
                    })
                    .field("new_value", |out| {
                        write_opt_sheet_value(out, diff.new.as_ref().map(|s| &s.value));
                    })
                    .field("old_cached", |out| {
                        write_opt_sheet_value(
                            out,
                            diff.old.as_ref().and_then(|s| s.cached.as_ref()),
                        );
                    })
                    .field("new_cached", |out| {
                        write_opt_sheet_value(
                            out,
                            diff.new.as_ref().and_then(|s| s.cached.as_ref()),
                        );
                    })
                    .field_bool(
                        "old_uncached",
                        diff.old.as_ref().is_some_and(|s| s.uncached),
                    )
                    .field_bool(
                        "new_uncached",
                        diff.new.as_ref().is_some_and(|s| s.uncached),
                    )
                    .field_bool("formula_changed", diff.formula_changed())
                    .field_bool("value_changed", diff.value_changed())
                    .field_bool("cached_changed", diff.cached_changed());
                });
            });
        }
    });
    json.into_string()
}

#[cold]
#[inline(never)]
pub(super) fn xlsx_defined_names_json(diffs: &[XlsxDefinedNameDiff]) -> String {
    let mut json = JsonWriter::new();
    json.array(|out| {
        for diff in diffs {
            out.item(|out| {
                out.object(|out| {
                    out.field_str("name", &diff.name)
                        .field_opt_str("sheet", diff.sheet.as_deref())
                        .field_opt_str("old", diff.old.as_deref())
                        .field_opt_str("new", diff.new.as_deref());
                });
            });
        }
    });
    json.into_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_archive::zip::ArchiveWriter;

    fn docx_with_headers(count: usize, changed_value: &str, dup_value: &str) -> Vec<u8> {
        let mut zip = ArchiveWriter::new();
        for index in 0..count {
            let text = if index == count - 1 {
                changed_value.to_owned()
            } else {
                format!("Header {index}")
            };
            let xml = format!(
                r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:hdr>"#
            );
            let _ = zip.write_stored(&format!("word/header{index:05}.xml"), xml.as_bytes());
        }
        let dup_xml = format!(
            r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>{dup_value}</w:t></w:r></w:p></w:hdr>"#
        );
        let _ = zip.write_stored("word/Header00000.xml", dup_xml.as_bytes());
        zip.finish().unwrap_or_default()
    }

    fn measure_diff_parts_work(count: usize) -> (u64, Vec<String>, Pandoc, Pandoc) {
        let old_bytes = docx_with_headers(count, "Before", "DupOld");
        let new_bytes = docx_with_headers(count, "After", "DupNew");
        let context = Context::pure();
        WORK.with(|work| work.set(0));
        let old_parts = docx_parts(&old_bytes, &context).ok();
        let new_parts = docx_parts(&new_bytes, &context).ok();
        let mut old = Pandoc::default();
        let mut new = Pandoc::default();
        let labels = append_changes(&mut old, &mut new, old_parts, new_parts);
        (WORK.with(std::cell::Cell::get), labels, old, new)
    }

    #[test]
    fn many_docx_header_parts_scale_linearly_and_keep_last_write() {
        let (small, labels, old_doc, new_doc) = measure_diff_parts_work(250);
        let (large, _, _, _) = measure_diff_parts_work(1000);
        assert!(small > 0, "expected work steps for small header set");
        assert_eq!(labels, ["word/Header00000.xml", "word/header00249.xml"]);
        assert_eq!(
            weavon::shared::stringify_blocks(&old_doc.blocks),
            "word/Header00000.xml DupOldword/header00249.xml Before"
        );
        assert_eq!(
            weavon::shared::stringify_blocks(&new_doc.blocks),
            "word/Header00000.xml DupNewword/header00249.xml After"
        );
        assert!(
            large <= small.saturating_mul(6),
            "docx header part diff grew faster than linear: {small} then {large}"
        );
    }
}
