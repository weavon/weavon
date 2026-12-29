//! Writes `word/settings.xml`.

use super::story::WORD;
use super::{EmitError, EmitOptions, finish};
use crate::model::{HeaderSet, LayoutRules, NoteKind, SceneDoc};
use crate::xml_write::{Attr, XmlWriter};

pub(super) fn part(scene: &SceneDoc, options: &EmitOptions) -> Result<Vec<u8>, EmitError> {
    let settings = &scene.settings;
    let mut xml = XmlWriter::new(options.max_part_bytes);
    xml.start("w:settings", &[("xmlns:w", Attr::Str(WORD))]);
    xml.empty("w:zoom", &[("w:percent", Attr::Uint(100))]);
    if settings.mirror_margins {
        xml.empty("w:mirrorMargins", &[]);
    }
    let mut sections = scene.sections.iter();
    if sections.any(|section| section.props.margins.gutter_at_top) {
        xml.empty("w:gutterAtTop", &[]);
    }
    xml.value(
        "w:defaultTabStop",
        Attr::Uint(u64::from(settings.default_tab.get())),
    );
    if settings.hyphenate {
        xml.empty("w:autoHyphenation", &[]);
    }
    let even = |set: &HeaderSet| set.even.is_some();
    let mut sections = scene.sections.iter().map(|section| &section.props);
    if settings.even_and_odd_headers
        || sections.any(|props| even(&props.headers) || even(&props.footers))
    {
        xml.empty("w:evenAndOddHeaders", &[]);
    }
    xml.value("w:characterSpacingControl", Attr::Str("doNotCompress"));
    for (kind, group, element) in [
        (NoteKind::Footnote, "w:footnotePr", "w:footnote"),
        (NoteKind::Endnote, "w:endnotePr", "w:endnote"),
    ] {
        if scene.has_mark_of(kind) {
            xml.start(group, &[]);
            xml.empty(element, &[("w:id", Attr::Int(-1))]);
            xml.empty(element, &[("w:id", Attr::Int(0))]);
            xml.end();
        }
    }
    compatibility(&mut xml, settings.layout_rules);
    xml.value("w:decimalSymbol", Attr::Str("."));
    xml.value("w:listSeparator", Attr::Str(","));
    xml.end();
    finish(xml, "word/settings.xml")
}

fn compatibility(xml: &mut XmlWriter, rules: LayoutRules) {
    xml.start("w:compat", &[]);
    let mut setting = |name: &str, value: u8| {
        xml.empty(
            "w:compatSetting",
            &[
                ("w:name", Attr::Str(name)),
                (
                    "w:uri",
                    Attr::Str("http://schemas.microsoft.com/office/word"),
                ),
                ("w:val", Attr::Uint(u64::from(value))),
            ],
        );
    };
    setting("compatibilityMode", rules.number());
    setting("overrideTableStyleFontSizeAndJustification", 1);
    setting("enableOpenTypeFeatures", 1);
    setting("doNotFlipMirrorIndents", 1);
    if rules == LayoutRules::Word2013 {
        setting("differentiateMultirowTableHeaders", 1);
        setting("useWord2013TrackBottomHyphenation", 0);
    }
    xml.end();
}
