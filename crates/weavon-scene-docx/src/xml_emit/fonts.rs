//! Writes `word/fontTable.xml`.

use super::story::WORD;
use super::{EmitError, EmitOptions, finish};
use crate::model::{SceneDoc, StyleKind, for_each_inline};
use crate::xml_write::{Attr, XmlWriter};

/// Writes the fonts that the document uses. A font that no style and no text uses
/// is not in the part, because filing systems check each name in it.
pub(super) fn part(scene: &SceneDoc, options: &EmitOptions) -> Result<Vec<u8>, EmitError> {
    let mut xml = XmlWriter::new(options.max_part_bytes);
    xml.start("w:fonts", &[("xmlns:w", Attr::Str(WORD))]);
    for name in used(scene) {
        xml.start("w:font", &[("w:name", Attr::Str(name))]);
        let face = scene.fonts.iter().find(|face| face.name == name);
        if let Some(alternative) = face.and_then(|face| face.alternative.as_ref()) {
            xml.value("w:altName", Attr::Str(alternative));
        }
        xml.end();
    }
    xml.end();
    finish(xml, "word/fontTable.xml")
}

fn used<'a>(scene: &'a SceneDoc) -> Vec<&'a str> {
    let sheet = &scene.styles;
    let mut names: Vec<&'a str> = Vec::new();
    let mut add = |name: &'a str| {
        if let Err(pos) = names.binary_search(&name) {
            names.insert(pos, name);
        }
    };
    for name in sheet.defaults.run.fonts() {
        add(name);
    }
    for style in &sheet.styles {
        for name in style.run.fonts() {
            add(name);
        }
        if let StyleKind::Table(table) = &style.kind {
            for name in table.parts.values().flat_map(|part| part.run.fonts()) {
                add(name);
            }
        }
    }
    for name in scene
        .list_defs
        .iter()
        .flat_map(|def| &def.levels)
        .flat_map(|level| level.run.fonts())
    {
        add(name);
    }
    for story in scene.stories() {
        for_each_inline(story, &mut |inline| {
            for name in inline.runs().iter().flat_map(|run| run.props.fonts()) {
                add(name);
            }
        });
    }
    names
}
