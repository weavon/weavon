//! Writes `word/numbering.xml`.

use super::story::WORD;
use super::{EmitError, EmitOptions, finish, format, ids};
use crate::model::{
    Align, LevelDef, List, ListDef, NumberFormat, ParaProps, SceneDoc, StyleId, StyleKind,
};
use crate::units::ListLevel;
use crate::xml_write::{Attr, XmlWriter};

/// The levels of a list, when it has a definition with levels.
pub(super) fn levels<'a>(scene: &'a SceneDoc, list: &List) -> Option<&'a [LevelDef]> {
    let levels = &scene.list_defs.get(list.def as usize)?.levels;
    let levels = levels.get(..levels.len().min(9))?;
    (!levels.is_empty()).then_some(levels)
}

pub(super) fn part(scene: &SceneDoc, options: &EmitOptions) -> Result<Option<Vec<u8>>, EmitError> {
    if !scene.lists.iter().any(|list| levels(scene, list).is_some()) {
        return Ok(None);
    }
    let mut xml = XmlWriter::new(options.max_part_bytes);
    xml.start("w:numbering", &[("xmlns:w", Attr::Str(WORD))]);
    for (id, def) in scene.list_defs.iter().enumerate() {
        definition(&mut xml, scene, id, def);
    }
    for (at, list) in scene.lists.iter().enumerate() {
        let Some(levels) = levels(scene, list) else {
            continue;
        };
        xml.start("w:num", &[("w:numId", Attr::Uint((at + 1) as u64))]);
        xml.value("w:abstractNumId", Attr::Uint(u64::from(list.def)));
        let mut earlier = scene.lists.iter().take(at);
        let shared = earlier.any(|other| other.def == list.def);
        for (level, def) in ListLevel::all().zip(levels) {
            let own = list.starts.get(&level).copied();
            if let Some(start) = own.or(shared.then_some(def.start)) {
                xml.start(
                    "w:lvlOverride",
                    &[("w:ilvl", Attr::Uint(u64::from(level.get())))],
                );
                xml.value(
                    "w:startOverride",
                    Attr::Uint(u64::from(start.min(i32::MAX.unsigned_abs()))),
                );
                xml.end();
            }
        }
        xml.end();
    }
    xml.end();
    finish(xml, "word/numbering.xml").map(Some)
}

fn definition(xml: &mut XmlWriter, scene: &SceneDoc, id: usize, def: &ListDef) {
    xml.start(
        "w:abstractNum",
        &[("w:abstractNumId", Attr::Uint(id as u64))],
    );
    let mut key = format!("{id}");
    for level in &def.levels {
        key.push('\u{0}');
        key.push_str(level.format.name());
        key.push_str(&level.text);
    }
    xml.value("w:nsid", Attr::Hex8((ids::hash(&key) >> 32) as u32));
    xml.value("w:multiLevelType", Attr::Str("multilevel"));
    for (at, level) in ListLevel::all().zip(&def.levels) {
        list_level(xml, at, level, linked_style(scene, id, at));
    }
    xml.end();
}

/// The style whose paragraphs are items of a level. Word reads the level of a
/// numbered style from here, not from the style (ECMA-376 part 1, 17.9.3).
fn linked_style(scene: &SceneDoc, def: usize, level: ListLevel) -> Option<&StyleId> {
    let mut styles = scene.styles.styles.iter();
    let found = styles.find(|style| match style.kind {
        StyleKind::Paragraph { list: Some(item) } => {
            let list = scene.lists.get(item.list.0 as usize);
            item.level == level && list.is_some_and(|list| list.def as usize == def)
        }
        _ => false,
    });
    found.map(|style| &style.id)
}

fn list_level(xml: &mut XmlWriter, at: ListLevel, level: &LevelDef, style: Option<&StyleId>) {
    xml.start("w:lvl", &[("w:ilvl", Attr::Uint(u64::from(at.get())))]);
    xml.value(
        "w:start",
        Attr::Uint(u64::from(level.start.min(i32::MAX.unsigned_abs()))),
    );
    xml.value("w:numFmt", Attr::Str(level.format.name()));
    if let Some(after) = level.restart_after {
        xml.value("w:lvlRestart", Attr::Uint(u64::from(after.get() + 1)));
    }
    if let Some(style) = style {
        xml.value("w:pStyle", Attr::Str(style.as_str()));
    }
    if level.legal {
        xml.empty("w:isLgl", &[]);
    }
    xml.value("w:suff", Attr::Str(level.suffix.name()));
    let text = match level.format {
        NumberFormat::None => "",
        _ => level.text.as_str(),
    };
    xml.value("w:lvlText", Attr::Str(text));
    xml.value("w:lvlJc", Attr::Str("left"));
    let para = ParaProps {
        align: level.para.align.filter(|align| *align != Align::Start),
        ..level.para.clone()
    };
    xml.group("w:pPr", |xml| format::paragraph(xml, None, None, &para));
    xml.group("w:rPr", |xml| format::run(xml, None, &level.run));
    xml.end();
}
