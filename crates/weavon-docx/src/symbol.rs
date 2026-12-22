//! Text in the symbol fonts of Word as Unicode text.
//!
//! A symbol font puts its glyphs at the codes `0x20` to `0xFF`. Word writes
//! such a code as `U+F020` to `U+F0FF`, or as the plain character with the
//! same number.

use std::borrow::Cow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SymbolFont {
    Symbol,
    Wingdings,
    Wingdings2,
    Wingdings3,
    Webdings,
}

impl SymbolFont {
    const NAMES: [(&str, Self); 5] = [
        ("Symbol", Self::Symbol),
        ("Wingdings", Self::Wingdings),
        ("Wingdings 2", Self::Wingdings2),
        ("Wingdings 3", Self::Wingdings3),
        ("Webdings", Self::Webdings),
    ];

    fn find(is_name: impl Fn(&str) -> bool) -> Option<Self> {
        let mut names = Self::NAMES.into_iter();
        names.find_map(|(name, font)| is_name(name).then_some(font))
    }

    fn char(self, code: u8) -> Option<char> {
        let table = match self {
            Self::Symbol => SYMBOL,
            Self::Wingdings => WINGDINGS,
            Self::Wingdings2 => WINGDINGS_2,
            Self::Wingdings3 => WINGDINGS_3,
            Self::Webdings => WEBDINGS,
        };
        let at = code.checked_sub(FIRST_CODE)?;
        table.chars().nth(usize::from(at)).filter(|c| *c != '\0')
    }
}

/// Decodes the text of one font.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SymbolDecoder {
    font: Option<SymbolFont>,
    native: bool,
}

impl SymbolDecoder {
    /// The decoder of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->. It compares the case of the name, and it
    /// changes no text in a different font.
    pub(crate) fn compat(font: Option<&str>) -> Self {
        Self {
            font: font.and_then(|font| SymbolFont::find(|name| name == font)),
            native: false,
        }
    }

    /// The decoder of native mode. A code from `U+F020` to `U+F0FF` in a
    /// different font reads as Symbol, because no text font has a glyph there.
    pub(crate) fn native(font: Option<&str>) -> Self {
        let find = |font: &str| match font.trim() {
            "MT Extra" => Some(SymbolFont::Symbol),
            font => SymbolFont::find(|name| name.eq_ignore_ascii_case(font)),
        };
        Self {
            font: font.and_then(find),
            native: true,
        }
    }

    pub(crate) fn text(self, text: &str) -> Cow<'_, str> {
        let changes = |c| symbol_code(c).is_some() && self.char(c) != c;
        if (self.font.is_none() && (!self.native || text.is_ascii())) || !text.contains(changes) {
            return Cow::Borrowed(text);
        }
        text.chars().map(|c| self.char(c)).collect()
    }

    /// Decodes the `w:char` of a `w:sym`. `None` draws nothing.
    pub(crate) fn sym(self, hex: &str) -> Option<char> {
        let raw = u32::from_str_radix(hex.trim(), 16).ok()?;
        if self.font.is_none() && !self.native {
            return None;
        }
        let raw = match raw {
            0..=0xFF if self.font.is_some() => PRIVATE_USE + raw,
            _ => raw,
        };
        let decoded = self.char(char::from_u32(raw)?);
        let has_no_glyph = self.native && matches!(decoded, '\u{E000}'..='\u{F8FF}');
        (!has_no_glyph).then_some(decoded)
    }

    pub(crate) fn char(self, c: char) -> char {
        let Some(code) = symbol_code(c) else {
            return c;
        };
        let decoded = self.font.and_then(|font| font.char(code));
        if !self.native {
            return decoded.unwrap_or(c);
        }
        let is_private = u32::from(c) >= PRIVATE_USE;
        match self.font {
            Some(_) if matches!(code, 0x20 | 0xA0) => decoded.or(Some(' ')),
            None if is_private => SymbolFont::Symbol.char(code),
            _ => decoded,
        }
        .map_or(c, common_form)
    }
}

const FIRST_CODE: u8 = 0x20;
const PRIVATE_USE: u32 = 0xF000;

fn symbol_code(c: char) -> Option<u8> {
    let c = u32::from(c);
    let code = c.checked_sub(PRIVATE_USE).unwrap_or(c);
    u8::try_from(code).ok().filter(|code| *code >= FIRST_CODE)
}

/// Returns the character that text fonts have for a symbol that few fonts
/// have, or that Unicode has no code for.
fn common_form(c: char) -> char {
    const ARROWS: [char; 8] = ['←', '↑', '→', '↓', '↖', '↗', '↘', '↙'];
    let at = u32::from(c) as usize;
    match c {
        '\u{A0}' => ' ',
        '\u{2206}' => 'Δ',
        '\u{2215}' => '⁄',
        '\u{F6D9}' | '\u{F8E9}' => '©',
        '\u{F6DA}' | '\u{F8E8}' => '®',
        '\u{F6DB}' | '\u{F8EA}' => '™',
        '\u{F8E5}' => '‾',
        '\u{F8E6}' => '⏐',
        '\u{F8E7}' => '⎯',
        '\u{F8EB}' => '⎛',
        '\u{F8EC}' => '⎜',
        '\u{F8ED}' => '⎝',
        '\u{F8EE}' => '⎡',
        '\u{F8EF}' => '⎢',
        '\u{F8F0}' => '⎣',
        '\u{F8F1}' => '⎧',
        '\u{F8F2}' => '⎨',
        '\u{F8F3}' => '⎩',
        '\u{F8F4}' => '⎪',
        '\u{F8F5}' => '⎮',
        '\u{F8F6}' => '⎞',
        '\u{F8F7}' => '⎟',
        '\u{F8F8}' => '⎠',
        '\u{F8F9}' => '⎤',
        '\u{F8FA}' => '⎥',
        '\u{F8FB}' => '⎦',
        '\u{F8FC}' => '⎫',
        '\u{F8FD}' => '⎬',
        '\u{F8FE}' => '⎭',
        '◻' | '⬜' => '☐',
        '🗴' | '🗶' => '✗',
        '🗵' | '🗷' => '☒',
        '🗹' => '☑',
        '🞐' => '□',
        '🔾' | '🔿' => '❍',
        '⮚' => '➢',
        '🞀' => '◂',
        '🞁' => '▴',
        '🞂' => '▸',
        '🞃' => '▾',
        '⭦' => '↖',
        '⭧' => '↗',
        '⭨' => '↘',
        '⭩' => '↙',
        '\u{1F800}'..='\u{1F80B}' | '\u{1F810}'..='\u{1F847}' | '\u{1F890}'..='\u{1F89F}' => {
            ARROWS.get(at & 3).copied().unwrap_or(c)
        }
        '\u{1F850}'..='\u{1F857}' | '\u{1F860}'..='\u{1F887}' => {
            ARROWS.get(at & 7).copied().unwrap_or(c)
        }
        _ => c,
    }
}

// The characters of the codes 0x20 to 0xFF, in rows of 16. `\0` marks a code
// with no Unicode character.
//
// Provenance: each table is the observed output of the
// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> binary for a document with one `w:sym` for each code. The Symbol
// table agrees with the Unicode Consortium mapping
// `MAPPINGS/VENDORS/ADOBE/symbol.txt`, licensed under the Unicode License v3
// (`Unicode-3.0`, see `third_party/licences/Unicode.txt`).

const SYMBOL: &str = concat!(
    "\u{A0}!∀#∃%&∋()∗+,−./",
    "0123456789:;<=>?",
    "≅ΑΒΧ∆ΕΦΓΗΙϑΚΛΜΝΟ",
    "ΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_",
    "\u{F8E5}αβχδεφγηιϕκλμνο",
    "πθρστυϖωξψζ{|}∼\0",
    "\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    "\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    "€ϒ′≤∕∞ƒ♣♦♥♠↔←↑→↓",
    "°±″≥×∝∂•÷≠≡≈…\u{F8E6}\u{F8E7}↵",
    "ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉",
    "∠∇\u{F6DA}\u{F6D9}\u{F6DB}∏√⋅¬∧∨⇔⇐⇑⇒⇓",
    "◊〈\u{F8E8}\u{F8E9}\u{F8EA}∑\u{F8EB}\u{F8EC}\u{F8ED}\u{F8EE}\u{F8EF}\u{F8F0}\u{F8F1}\u{F8F2}\u{F8F3}\u{F8F4}",
    "\0〉∫⌠\u{F8F5}⌡\u{F8F6}\u{F8F7}\u{F8F8}\u{F8F9}\u{F8FA}\u{F8FB}\u{F8FC}\u{F8FD}\u{F8FE}\0",
);

const WINGDINGS: &str = concat!(
    "\0🖉✂✁👓🕭🕮🕯🕿✆🖂🖃📪📫📬📭",
    "📁📂📄🗏🗐🗄⌛🖮🖰🖲🖳🖴🖫🖬✇✍",
    "🖎✌👌👍👎☜☞☝☟🖐☺😐☹💣☠🏳",
    "🏱✈☼💧❄🕆✞🕈✠✡☪☯ॐ☸♈♉",
    "♊♋♌♍♎♏♐♑♒♓🙰🙵●🔾■□",
    "🞐❑❒⬧⧫◆❖⬥⌧⮹⌘🏵🏶🙶🙷\0",
    "⓪①②③④⑤⑥⑦⑧⑨⑩⓿❶❷❸❹",
    "❺❻❼❽❾❿🙢🙠🙡🙣🙞🙜🙝🙟·•",
    "\0⚪🞆🞈◉◎🔿▪◻🟂✦★✶✴✹✵",
    "⯐⌖⟡⌑⯑✪✰🕐🕑🕒🕓🕔🕕🕖🕗🕘",
    "🕙🕚🕛⮰⮱⮲⮳⮴⮵⮶⮷🙪🙫🙕🙔🙗",
    "🙖🙐🙑🙒🙓⌫⌦⮘⮚⮙⮛⮈⮊⮉⮋🡨",
    "🡪🡩🡫🡬🡭🡯🡮🡸🡺🡹🡻🡼🡽🡿🡾⇦",
    "⇨⇧⇩⬄⇳⬀⬁⬃⬂🢬🢭🗶✔🗷🗹\0",
);

const WINGDINGS_2: &str = concat!(
    "\0🖊🖋🖌🖍✄✀🕾🕽🗅🗆🗇🗈🗉🗊🗋",
    "🗌🗍📋🗑🗔🖵🖶🖷🖸🖭🖯🖱🖒🖓🖘🖙",
    "🖚🖛👈👉🖜🖝🖞🖟🖠🖡👆👇🖢🖣🖑🗴",
    "✓🗵☑☒☒⮾⮿⦸⦸🙱🙴🙲🙳‽🙹🙺",
    "🙻🙦🙤🙥🙧🙚🙘🙙🙛⓪①②③④⑤⑥",
    "⑦⑧⑨⑩⓿❶❷❸❹❺❻❼❽❾❿\0",
    "☉🌕☽☾⸿✝🕇🕜🕝🕞🕟🕠🕡🕢🕣🕤",
    "🕥🕦🕧🙨🙩•●⚫⬤🞅🞆🞇🞈🞊⦿◾",
    "\0◼⬛⬜🞑🞒🞓🞔▣🞕🞖🞗⬩⬥◆◇",
    "🞚◈🞛🞜🞝⬪⬧⧫◊🞠◖◗⯊⯋◼⬥",
    "⬟⯂⬣⬢⯃⯄🞡🞢🞣🞤🞥🞦🞧🞨🞩🞪",
    "🞫🞬🞭🞮🞯🞰🞱🞲🞳🞴🞵🞶🞷🞸🞹🞺",
    "🞻🞼🞽🞾🞿🟀🟂🟄✦🟉★✶🟋✷🟏🟒",
    "✹🟃🟇✯🟍🟔⯌⯍※⁂\0\0\0\0\0\0",
);

const WINGDINGS_3: &str = concat!(
    "\0⭠⭢⭡⭣⭦⭧⭩⭨⭰⭲⭱⭳⭶⭸⭻",
    "⭽⭤⭥⭪⭬⭫⭭⭍⮠⮡⮢⮣⮤⮥⮦⮧",
    "⮐⮑⮒⮓⮀⮃⭾⭿⮄⮆⮅⮇⮏⮍⮎⮌",
    "⭮⭯⎋⌤⌃⌥⎵⍽⇪⮸🢠🢡🢢🢣🢤🢥",
    "🢦🢧🢨🢩🢪🢫←→↑↓↖↗↙↘🡘🡙",
    "▲▼△▽◄►◁▷◣◢◤◥🞀🞂🞁\0",
    "🞃▲▼◀▶⮜⮞⮝⮟🠐🠒🠑🠓🠔🠖🠕",
    "🠗🠘🠚🠙🠛🠜🠞🠝🠟🠀🠂🠁🠃🠄🠆🠅",
    "\0🠈🠊🠉🠋🠠🠢🠤🠦🠨🠪🠬🢜🢝🢞🢟",
    "🠮🠰🠲🠴🠶🠸🠺🠹🠻🢘🢚🢙🢛🠼🠾🠽",
    "🠿🡀🡂🡁🡃🡄🡆🡅🡇⮨⮩⮪⮫⮬⮭⮮",
    "⮯🡠🡢🡡🡣🡤🡥🡧🡦🡰🡲🡱🡳🡴🡵🡷",
    "🡶🢀🢂🢁🢃🢄🢅🢇🢆🢐🢒🢑🢓🢔🢖🢕",
    "🢗\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
);

const WEBDINGS: &str = concat!(
    "\0🕷🕸🕲🕶🏆🎖🖇🗨🗩🗰🗱🌶🎗🙾🙼",
    "🗕🗖🗗⏴⏵⏶⏷⏪⏩⏮⏭⏸⏹⏺🗚🗳",
    "🛠🏗🏘🏙🏚🏜🏭🏛🏠🏖🏝🛣🔍🏔👁👂",
    "🏞🏕🛤🏟🛳🕬🕫🕨🔈🎔🎕🗬🙽🗭🗪🗫",
    "⮔✔🚲□🛡📦🛱■🚑🛈🛩🛰🟈🕴⚫🛥",
    "🚔🗘🗙❓🛲🚇🚍⛳🛇⊖🚭🗮|🗯🗲\0",
    "🚹🚺🛉🛊🚼👽🏋⛷🏂🏌🏊🏄🏍🏎🚘🗠",
    "🛢💰🏷💳👪🗡🗢🗣✯🖄🖅🖃🖆🖹🖺🖻",
    "\0🕰🖽🖾📋🗒🗓📖📚🗞🗟🗃🗂🖼🎭🎜",
    "🎘🎙🎧💿🎞📷🎟🎬📽📹📾📻🎚🎛📺💻",
    "🖥🖦🖧🕹🎮🕻🕼📟🖁🖀🖨🖩🖿🖪🗜🔒",
    "🔓🗝📥📤🕳🌣🌤🌥🌦☁🌧🌨🌩🌪🌬🌫",
    "🌜🌡🛋🛏🍽🍸🛎🛍Ⓟ♿🛆🖈🎓🗤🗥🗦",
    "🗧🛪🐿🐦🐟🐕🐈🙬🙮🙭🙯🗺🌍🌏🌎🕊",
);
