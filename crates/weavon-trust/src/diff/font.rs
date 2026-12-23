use std::collections::HashMap;
use std::sync::LazyLock;

use weavon_cos::{Dict, Indirect, Name, Object};

use super::Source;
use crate::budget::Budget;
use crate::error::Result;

const TEXT_FONTS: [&[u8]; 4] = [b"Helvetica", b"Times", b"Courier", b"Arial"];
const SYMBOL_FONTS: [&[u8]; 4] = [b"Symbol", b"Dingbats", b"Wingdings", b"Webdings"];
const FONT_PROGRAMS: [&[u8]; 3] = [b"FontFile", b"FontFile2", b"FontFile3"];
/// The names of the glyphs of a text font, each one with its character (ISO
/// 32000-2, Annex D, and the Adobe Glyph List). The name of a letter with no accent is the letter.
const GLYPHS: &str = "\
    exclam! quotedbl\" numbersign# dollar$ percent% ampersand& quotesingle' parenleft( \
    parenright) asterisk* plus+ comma, hyphen- period. slash/ zero0 one1 two2 three3 \
    four4 five5 six6 seven7 eight8 nine9 colon: semicolon; less< equal= greater> \
    question? at@ bracketleft[ backslash\\ bracketright] asciicircum^ underscore_ \
    grave` braceleft{ bar| braceright} asciitilde~ nbspace\u{A0} exclamdown¡ cent¢ \
    sterling£ currency¤ yen¥ brokenbar¦ section§ dieresis¨ copyright© ordfeminineª \
    guillemotleft« logicalnot¬ sfthyphen\u{AD} registered® macron¯ degree° plusminus± \
    twosuperior² threesuperior³ acute´ muµ paragraph¶ periodcentered· cedilla¸ \
    onesuperior¹ ordmasculineº guillemotright» onequarter¼ onehalf½ threequarters¾ \
    questiondown¿ AgraveÀ AacuteÁ AcircumflexÂ AtildeÃ AdieresisÄ AringÅ AEÆ CcedillaÇ \
    EgraveÈ EacuteÉ EcircumflexÊ EdieresisË IgraveÌ IacuteÍ IcircumflexÎ IdieresisÏ \
    EthÐ NtildeÑ OgraveÒ OacuteÓ OcircumflexÔ OtildeÕ OdieresisÖ multiply× OslashØ \
    UgraveÙ UacuteÚ UcircumflexÛ UdieresisÜ YacuteÝ ThornÞ germandblsß agraveà aacuteá \
    acircumflexâ atildeã adieresisä aringå aeæ ccedillaç egraveè eacuteé ecircumflexê \
    edieresisë igraveì iacuteí icircumflexî idieresisï ethð ntildeñ ograveò oacuteó \
    ocircumflexô otildeõ odieresisö divide÷ oslashø ugraveù uacuteú ucircumflexû \
    udieresisü yacuteý thornþ ydieresisÿ dotlessiı LslashŁ lslashł OEŒ oeœ ScaronŠ \
    scaronš YdieresisŸ ZcaronŽ zcaronž florinƒ circumflexˆ tilde˜ endash\u{2013} \
    emdash\u{2014} quoteleft\u{2018} quoteright\u{2019} quotesinglbase\u{201A} \
    quotedblleft\u{201C} quotedblright\u{201D} quotedblbase\u{201E} dagger† daggerdbl‡ \
    bullet• ellipsis… perthousand‰ guilsinglleft‹ guilsinglright› fraction\u{2044} \
    Euro€ trademark™ minus\u{2212} fi\u{FB01} fl\u{FB02}";
const NO_CHARACTER: char = ' ';
const WIN_ANSI_AFTER_ASCII: &str = "\u{20AC} \u{201A}\u{192}\u{201E}\u{2026}\u{2020}\u{2021}\u{2C6}\u{2030}\
    \u{160}\u{2039}\u{152} \u{17D}  \u{2018}\u{2019}\u{201C}\u{201D}\u{2022}\u{2013}\u{2014}\
    \u{2DC}\u{2122}\u{161}\u{203A}\u{153} \u{17E}\u{178}";
const MAC_ROMAN_AFTER_ASCII: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨ ÆØ ±  ¥µ     ªº æø\
    ¿¡¬ ƒ  «»…\u{A0}ÀÃÕŒœ\u{2013}\u{2014}“”‘’÷ ÿŸ⁄ ‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

type Letters = [Option<char>; 256];

#[derive(Debug, Clone)]
pub(super) struct Font {
    /// The reader draws the text with a text font of its own.
    is_built_in: bool,
    certain_letters: Letters,
}

impl Font {
    pub(super) const UNKNOWN: Font = Font {
        is_built_in: false,
        certain_letters: [None; 256],
    };

    /// Reads a font. The shapes of a font program that came after the
    /// signature can show each character, so its codes tell nothing.
    pub(super) fn read(source: Source<'_, '_>, font: &Dict, budget: &mut Budget) -> Result<Font> {
        let doc = source.doc;
        let has_type = |name: &&[u8]| font.has_name(b"Subtype", name);
        let types: [&[u8]; 3] = [b"Type1", b"TrueType", b"MMType1"];
        let family = font.get_name(b"BaseFont").map(Name::as_bytes);
        let family = family.unwrap_or_default();
        let is_symbol = |name: &&[u8]| family.windows(name.len()).any(|part| part == *name);
        if !types.iter().any(has_type) || SYMBOL_FONTS.iter().any(is_symbol) {
            return Ok(Font::UNKNOWN);
        }
        let descriptor = budget.dict(doc, font.get(b"FontDescriptor"))?;
        let is_built_in =
            descriptor.is_none() && TEXT_FONTS.iter().any(|name| family.starts_with(name));
        let descriptor = descriptor.unwrap_or_default();
        let mut programs = FONT_PROGRAMS.iter().filter_map(|name| descriptor.get(name));
        if programs.any(|program| !source.is_signed(program)) {
            return Ok(Font::UNKNOWN);
        }
        let encoding = font.get(b"Encoding");
        let encoding = encoding.map(|encoding| budget.resolve(doc, encoding));
        let encoding = encoding.transpose()?;
        let mut letters = match &encoding {
            None if !is_built_in => [None; 256],
            None => base_letters(b""),
            Some(encoding) => {
                let name = encoding.as_object().and_then(Object::as_name);
                let base = || encoding.dict()?.get_name(b"BaseEncoding");
                base_letters(name.or_else(base).map_or(b"", Name::as_bytes))
            }
        };
        let differences = encoding.as_ref().and_then(Indirect::dict);
        let differences = differences.and_then(|encoding| encoding.get(b"Differences"));
        let mut code = 0;
        for item in budget.array(doc, differences)? {
            let Some(name) = item.as_name().map(Name::as_bytes) else {
                code = item.as_int().map_or(0, |code| code as usize);
                continue;
            };
            if let Some(letter) = letters.get_mut(code) {
                *letter = character(name);
            }
            code = code.wrapping_add(1);
        }
        Ok(Font {
            is_built_in,
            certain_letters: letters,
        })
    }

    pub(super) fn decode(&self, text: &[u8]) -> Option<String> {
        text.iter()
            .map(|&code| self.certain_letters[usize::from(code)])
            .collect()
    }

    pub(super) fn is_plain(&self, text: &[u8]) -> bool {
        self.is_built_in && self.decode(text).is_some()
    }
}

fn base_letters(encoding: &[u8]) -> Letters {
    let mut letters = [None; 256];
    for code in b' '..=b'~' {
        letters[usize::from(code)] = Some(char::from(code));
    }
    let table = match encoding {
        b"WinAnsiEncoding" => WIN_ANSI_AFTER_ASCII,
        b"MacRomanEncoding" => MAC_ROMAN_AFTER_ASCII,
        _ => return letters,
    };
    if table == WIN_ANSI_AFTER_ASCII {
        for code in 0xA0..=0xFF {
            letters[usize::from(code)] = Some(char::from(code));
        }
    }
    for (letter, character) in letters[0x80..].iter_mut().zip(table.chars()) {
        *letter = Some(character).filter(|&character| character != NO_CHARACTER);
    }
    letters
}

fn character(name: &[u8]) -> Option<char> {
    static CHARACTERS: LazyLock<HashMap<&[u8], char>> = LazyLock::new(|| {
        let glyphs = GLYPHS.split_ascii_whitespace();
        glyphs
            .filter_map(|glyph| {
                let (at, character) = glyph.char_indices().next_back()?;
                Some((&glyph.as_bytes()[..at], character))
            })
            .chain([(&b"space"[..], ' ')])
            .collect()
    });
    if let [letter @ (b'A'..=b'Z' | b'a'..=b'z')] = *name {
        return Some(char::from(letter));
    }
    if let Some(&character) = CHARACTERS.get(name) {
        return Some(character);
    }
    let digits = name
        .strip_prefix(b"uni")
        .filter(|digits| digits.len() == 4)?;
    let code = u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16);
    char::from_u32(code.ok()?)
}
