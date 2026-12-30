use super::super::docx_parts::{is_wml_element, open_docx, read_xml_part};
use crate::Result;
use crate::lists::CollectVec as _;
use weavon::Context;
use weavon::ast::json::value_to_json;
use weavon::ast::{Block, Inline, MetaValue, Pandoc, SortCold as _, Text};
use weavon::shared::{IntoText, stringify_meta};
use weavon_archive::xml::{XmlBudget, XmlElement, XmlNode};

pub(super) type Parts = Vec<(String, String, String)>;

fn unique_keys<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut keys = keys.collect_vec();
    keys.sort_cold();
    keys.dedup();
    keys
}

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
            if let Some(existing) = parts.iter_mut().find(|(k, _, _)| *k == key) {
                existing.1 = label;
                existing.2 = text;
            } else {
                parts.push((key, label, text));
            }
        }
    }
    Ok(parts)
}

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
                let mut inlines = Vec::new();
                for field in [label.as_str(), value] {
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
            let a = before.iter().find(|(k, _, _)| k == key);
            let b = after.iter().find(|(k, _, _)| k == key);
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
