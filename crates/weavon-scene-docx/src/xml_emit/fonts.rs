//! Writes `word/fontTable.xml`.

use std::collections::BTreeSet;

use super::story::WORD;
use super::{EmitError, EmitOptions, finish};
use crate::model::{SceneDoc, StyleKind, for_each_inline};
use crate::xml_write::XmlWriter;

/// Writes the fonts that the document uses. A font that no style and no text uses
/// is not in the part, because filing systems check each name in it.
pub(super) fn part(scene: &SceneDoc, options: &EmitOptions) -> Result<Vec<u8>, EmitError> {
    let mut xml = XmlWriter::new(options.max_part_bytes);
    xml.start("w:fonts", &[("xmlns:w", &WORD)]);
    for name in used(scene) {
        xml.start("w:font", &[("w:name", &name)]);
        let face = scene.fonts.iter().find(|face| face.name == name);
        if let Some(alternative) = face.and_then(|face| face.alternative.as_ref()) {
            xml.value("w:altName", alternative);
        }
        xml.end();
    }
    xml.end();
    finish(xml, "word/fontTable.xml")
}

fn used(scene: &SceneDoc) -> BTreeSet<&str> {
    let sheet = &scene.styles;
    let mut names: BTreeSet<&str> = sheet.defaults.run.fonts().collect();
    for style in &sheet.styles {
        names.extend(style.run.fonts());
        if let StyleKind::Table(table) = &style.kind {
            names.extend(table.parts.values().flat_map(|part| part.run.fonts()));
        }
    }
    let levels = scene.list_defs.iter().flat_map(|def| &def.levels);
    names.extend(levels.flat_map(|level| level.run.fonts()));
    for story in scene.stories() {
        for_each_inline(story, &mut |inline| {
            names.extend(inline.runs().iter().flat_map(|run| run.props.fonts()));
        });
    }
    names
}
