//! The characters of the symbol fonts. Office stores a character of a symbol
//! font as U+F000 plus its code in the font.

const PRIVATE_USE: std::ops::RangeInclusive<u32> = 0xF000..=0xF0FF;

/// The encoding of the font Symbol from 0x20, with a NUL for a code with no
/// character. The table is from the Unicode Consortium mapping file
/// `MAPPINGS/VENDORS/ADOBE/symbol.txt` (`Unicode-3.0`).
#[rustfmt::skip]
const SYMBOL: [char; 224] = [
    ' ', '!', '\u{2200}', '#', '\u{2203}', '%', '&', '\u{220B}', '(', ')', '\u{2217}', '+', ',', '\u{2212}', '.', '/',
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', ':', ';', '<', '=', '>', '?',
    '\u{2245}', '\u{391}', '\u{392}', '\u{3A7}', '\u{394}', '\u{395}', '\u{3A6}', '\u{393}', '\u{397}', '\u{399}', '\u{3D1}', '\u{39A}', '\u{39B}', '\u{39C}', '\u{39D}', '\u{39F}',
    '\u{3A0}', '\u{398}', '\u{3A1}', '\u{3A3}', '\u{3A4}', '\u{3A5}', '\u{3C2}', '\u{3A9}', '\u{39E}', '\u{3A8}', '\u{396}', '[', '\u{2234}', ']', '\u{22A5}', '_',
    '\u{F8E5}', '\u{3B1}', '\u{3B2}', '\u{3C7}', '\u{3B4}', '\u{3B5}', '\u{3C6}', '\u{3B3}', '\u{3B7}', '\u{3B9}', '\u{3D5}', '\u{3BA}', '\u{3BB}', '\u{3BC}', '\u{3BD}', '\u{3BF}',
    '\u{3C0}', '\u{3B8}', '\u{3C1}', '\u{3C3}', '\u{3C4}', '\u{3C5}', '\u{3D6}', '\u{3C9}', '\u{3BE}', '\u{3C8}', '\u{3B6}', '{', '|', '}', '\u{223C}', '\0',
    '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0',
    '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0',
    '\u{20AC}', '\u{3D2}', '\u{2032}', '\u{2264}', '\u{2044}', '\u{221E}', '\u{192}', '\u{2663}', '\u{2666}', '\u{2665}', '\u{2660}', '\u{2194}', '\u{2190}', '\u{2191}', '\u{2192}', '\u{2193}',
    '\u{B0}', '\u{B1}', '\u{2033}', '\u{2265}', '\u{D7}', '\u{221D}', '\u{2202}', '\u{2022}', '\u{F7}', '\u{2260}', '\u{2261}', '\u{2248}', '\u{2026}', '\0', '\0', '\u{21B5}',
    '\u{2135}', '\u{2111}', '\u{211C}', '\u{2118}', '\u{2297}', '\u{2295}', '\u{2205}', '\u{2229}', '\u{222A}', '\u{2283}', '\u{2287}', '\u{2284}', '\u{2282}', '\u{2286}', '\u{2208}', '\u{2209}',
    '\u{2220}', '\u{2207}', '\u{AE}', '\u{A9}', '\u{2122}', '\u{220F}', '\u{221A}', '\u{22C5}', '\u{AC}', '\u{2227}', '\u{2228}', '\u{21D4}', '\u{21D0}', '\u{21D1}', '\u{21D2}', '\u{21D3}',
    '\u{25CA}', '\u{2329}', '\u{AE}', '\u{A9}', '\u{2122}', '\u{2211}', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0',
    '\0', '\u{232A}', '\u{222B}', '\u{2320}', '\0', '\u{2321}', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0',
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SymbolFont {
    Symbol,
    Wingdings,
    #[default]
    Other,
}

impl SymbolFont {
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "Symbol" => SymbolFont::Symbol,
            "Wingdings" => SymbolFont::Wingdings,
            _ => SymbolFont::Other,
        }
    }

    pub(crate) fn decode(self, ch: char) -> Option<char> {
        if !PRIVATE_USE.contains(&u32::from(ch)) {
            return Some(ch);
        }
        let [_, _, _, code] = u32::from(ch).to_be_bytes();
        match self {
            SymbolFont::Symbol => {
                let at = usize::from(code.checked_sub(0x20)?);
                SYMBOL.get(at).copied().filter(|&ch| ch != '\0')
            }
            SymbolFont::Wingdings => wingdings(code),
            SymbolFont::Other => None,
        }
    }
}

fn wingdings(code: u8) -> Option<char> {
    Some(match code {
        0x20 => ' ',
        0x4A => '\u{263A}',
        0x4B => '\u{1F610}',
        0x4C => '\u{2639}',
        0x6C => '\u{25CF}',
        0x6E => '\u{25A0}',
        0x6F | 0xA8 => '\u{2610}',
        0x71 => '\u{2751}',
        0x75 => '\u{25C6}',
        0x76 => '\u{2756}',
        0xA7 => '\u{25AA}',
        0xD8 => '\u{27A2}',
        0xDF | 0xE7 => '\u{2190}',
        0xE0 | 0xE8 => '\u{2192}',
        0xE1 | 0xE9 => '\u{2191}',
        0xE2 | 0xEA => '\u{2193}',
        0xEF => '\u{21E6}',
        0xF0 => '\u{21E8}',
        0xF3 => '\u{2B04}',
        0xFB => '\u{2717}',
        0xFC => '\u{2713}',
        0xFD => '\u{2612}',
        0xFE => '\u{2611}',
        _ => return None,
    })
}
