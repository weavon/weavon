use std::collections::{BTreeMap, BTreeSet};

use super::super::docx_parts::{is_wml_element, open_docx, read_xml_part};
use crate::Result;
use crate::lists::CollectVec as _;
use weavon::Context;
use weavon::ast::json::value_to_json;
use weavon::ast::{Block, Inline, MetaValue, Pandoc, Text};
use weavon::shared::{IntoText, stringify_meta};
use weavon_archive::xml::{XmlBudget, XmlElement, XmlNode};

pub(super) type Parts = BTreeMap<String, (String, String)>;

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
            parts.insert(key, (label, text));
        }
    }
    Ok(parts)
}

fn part_text(root: &XmlElement, boxes_only: bool) -> String {
    let mut text = String::new();
    let mut stack = vec![(root, !boxes_only)];
    while let Some((elem, active)) = stack.pop() {
        let active = active
            || is_wml_element(elem, "txbxContent")
            || elem.name.local == "txbx"
                && elem.name.ns.as_deref()
                    == Some("http://schemas.microsoft.com/office/word/2010/wordprocessingShape");
        if active {
            if is_wml_element(elem, "t")
                || elem.name.local == "t"
                    && matches!(
                        elem.name.ns.as_deref(),
                        Some(
                            "http://schemas.openxmlformats.org/drawingml/2006/main"
                                | "http://purl.oclc.org/ooxml/drawingml/main"
                        )
                    )
            {
                text.push_str(&elem.text());
            } else if is_wml_element(elem, "tab") {
                text.push('\t');
            } else if is_wml_element(elem, "br cr") || !text.is_empty() && is_wml_element(elem, "p")
            {
                text.push('\n');
            }
        }
        for child in elem.children.iter().rev() {
            if let XmlNode::Element(child) = child {
                stack.push((child, active));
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
                let mut inlines = vec![Inline::Str(label.as_str().into_text())];
                for word in value.split(' ') {
                    inlines.push(Inline::Space);
                    if !word.is_empty() {
                        inlines.push(Inline::Str(word.into_text()));
                    }
                }
                blocks.push(Block::Para(inlines));
            }
        }
        labels.push(label);
    };
    if old.meta != new.meta {
        let keys: BTreeSet<_> = old.meta.0.keys().chain(new.meta.0.keys()).collect();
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
        let keys: BTreeSet<_> = before.keys().chain(after.keys()).collect();
        for key in keys {
            let a = before.get(key);
            let b = after.get(key);
            let [left, right] = [a, b].map(|part| part.map(|(_, text)| text.as_str()));
            if left != right
                && let Some((name, _)) = b.or(a)
            {
                append(name.clone(), left, right);
            }
        }
    }
    labels
}
