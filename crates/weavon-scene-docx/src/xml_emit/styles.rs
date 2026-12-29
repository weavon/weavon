//! Writes `word/styles.xml`.

use super::story::{WORD, list_mark};
use super::{EmitError, EmitOptions, finish, format};
use crate::model::{SceneDoc, Style, StyleKind, TablePart, TableStyle};
use crate::xml_write::{Attr, XmlWriter};

pub(super) fn part(scene: &SceneDoc, options: &EmitOptions) -> Result<Vec<u8>, EmitError> {
    let sheet = &scene.styles;
    let mut xml = XmlWriter::new(options.max_part_bytes);
    xml.start("w:styles", &[("xmlns:w", Attr::Str(WORD))]);
    xml.start("w:docDefaults", &[]);
    xml.start("w:rPrDefault", &[]);
    xml.start("w:rPr", &[]);
    format::run(&mut xml, None, &sheet.defaults.run);
    xml.end();
    xml.end();
    xml.start("w:pPrDefault", &[]);
    xml.start("w:pPr", &[]);
    format::paragraph(&mut xml, None, None, &sheet.defaults.para);
    xml.end();
    xml.end();
    xml.end();
    for (at, entry) in sheet.styles.iter().enumerate() {
        let before = sheet.styles.iter().take(at);
        if before.clone().all(|other| other.id != entry.id) {
            let default = entry.default
                && !before
                    .clone()
                    .any(|other| other.default && other.kind.same(&entry.kind));
            style(&mut xml, scene, entry, default);
        }
    }
    xml.end();
    finish(xml, "word/styles.xml")
}

fn style(xml: &mut XmlWriter, scene: &SceneDoc, style: &Style, default: bool) {
    let kind = match &style.kind {
        StyleKind::Paragraph { .. } => "paragraph",
        StyleKind::Character => "character",
        StyleKind::Table(_) => "table",
    };
    xml.open_tag("w:style");
    xml.attr("w:type", Attr::Str(kind));
    if default {
        xml.attr("w:default", Attr::Uint(1));
    }
    if style.custom {
        xml.attr("w:customStyle", Attr::Uint(1));
    }
    xml.attr("w:styleId", Attr::Str(style.id.as_str()));
    xml.close_start("w:style");
    xml.value("w:name", Attr::Str(&style.name));
    let sheet = &scene.styles;
    if let Some(parent) = sheet.parent(style) {
        xml.value("w:basedOn", Attr::Str(parent.id.as_str()));
    }
    if let Some(next) = style.next.as_ref().filter(|next| sheet.get(next).is_some()) {
        xml.value("w:next", Attr::Str(next.as_str()));
    }
    if style.quick {
        xml.empty("w:qFormat", &[]);
    }
    let list = match &style.kind {
        StyleKind::Paragraph { list } => list.and_then(|list| list_mark(scene, list)),
        StyleKind::Character | StyleKind::Table(_) => None,
    };
    if !matches!(style.kind, StyleKind::Character) {
        xml.group("w:pPr", |xml| {
            format::paragraph(xml, None, list, &style.para)
        });
    }
    xml.group("w:rPr", |xml| format::run(xml, None, &style.run));
    if let StyleKind::Table(table) = &style.kind {
        table_style(xml, table);
    }
    xml.end();
}

fn table_style(xml: &mut XmlWriter, style: &TableStyle) {
    let banded = [TablePart::OddRows, TablePart::EvenRows]
        .iter()
        .any(|part| style.parts.contains_key(part));
    xml.group("w:tblPr", |xml| {
        if banded {
            xml.value("w:tblStyleRowBandSize", Attr::Uint(1));
        }
        format::table(xml, &style.table, None);
    });
    xml.group("w:tcPr", |xml| format::cell(xml, &style.cell));
    for (part, look) in &style.parts {
        let name = match part {
            TablePart::FirstRow => "firstRow",
            TablePart::LastRow => "lastRow",
            TablePart::FirstColumn => "firstCol",
            TablePart::LastColumn => "lastCol",
            TablePart::OddRows => "band1Horz",
            TablePart::EvenRows => "band2Horz",
        };
        xml.start("w:tblStylePr", &[("w:type", Attr::Str(name))]);
        xml.group("w:pPr", |xml| {
            format::paragraph(xml, None, None, &look.para)
        });
        xml.group("w:rPr", |xml| format::run(xml, None, &look.run));
        xml.group("w:tcPr", |xml| format::cell(xml, &look.cell));
        xml.end();
    }
}
