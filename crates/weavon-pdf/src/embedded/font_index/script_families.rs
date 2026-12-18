use super::*;

pub(super) fn preferred_families(
    script: ScriptId,
    body_class: FontClass,
) -> &'static [&'static str] {
    match (script, body_class) {
        (ScriptId::Arabic, FontClass::Serif) => crate::cold_tables::FONT_ARABIC_SERIF.names(),
        (ScriptId::Arabic, FontClass::Sans) => crate::cold_tables::FONT_ARABIC_SANS.names(),
        (ScriptId::Hebrew, FontClass::Serif) => crate::cold_tables::FONT_HEBREW_SERIF.names(),
        (ScriptId::Hebrew, FontClass::Sans) => crate::cold_tables::FONT_HEBREW_SANS.names(),
        (ScriptId::Devanagari, FontClass::Serif) => {
            crate::cold_tables::FONT_DEVANAGARI_SERIF.names()
        }
        (ScriptId::Devanagari, FontClass::Sans) => crate::cold_tables::FONT_DEVANAGARI_SANS.names(),
        (ScriptId::Thai, FontClass::Serif) => crate::cold_tables::FONT_THAI_SERIF.names(),
        (ScriptId::Thai, FontClass::Sans) => crate::cold_tables::FONT_THAI_SANS.names(),
        (ScriptId::Armenian, FontClass::Serif) => crate::cold_tables::FONT_ARMENIAN_SERIF.names(),
        (ScriptId::Armenian, FontClass::Sans) => crate::cold_tables::FONT_ARMENIAN_SANS.names(),
        (ScriptId::Georgian, FontClass::Serif) => crate::cold_tables::FONT_GEORGIAN_SERIF.names(),
        (ScriptId::Georgian, FontClass::Sans) => crate::cold_tables::FONT_GEORGIAN_SANS.names(),
        (ScriptId::Hangul, FontClass::Serif) => crate::cold_tables::FONT_HANGUL_SERIF.names(),
        (ScriptId::Hangul, FontClass::Sans) => crate::cold_tables::FONT_HANGUL_SANS.names(),
        (ScriptId::Kana, FontClass::Serif) => crate::cold_tables::FONT_KANA_SERIF.names(),
        (ScriptId::Kana, FontClass::Sans) => crate::cold_tables::FONT_KANA_SANS.names(),
        (ScriptId::Han | ScriptId::FullwidthPunct, FontClass::Serif) => {
            crate::cold_tables::FONT_HAN_SERIF.names()
        }
        (ScriptId::Han | ScriptId::FullwidthPunct, FontClass::Sans) => {
            crate::cold_tables::FONT_HAN_SANS.names()
        }
        (ScriptId::Math, _) => crate::cold_tables::FONT_MATH.names(),
        (ScriptId::Symbols, _) => crate::cold_tables::FONT_SYMBOLS.names(),
        (ScriptId::Emoji, _) => crate::cold_tables::FONT_EMOJI.names(),
        (ScriptId::Greek | ScriptId::Cyrillic | ScriptId::Latin, FontClass::Serif) => {
            crate::cold_tables::FONT_LATIN_SERIF.names()
        }
        (ScriptId::Greek | ScriptId::Cyrillic | ScriptId::Latin, FontClass::Sans) => {
            crate::cold_tables::FONT_LATIN_SANS.names()
        }
        _ => &[],
    }
}
