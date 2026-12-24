//! The script identifiers.

/// Script identifier used for font indexing, fallback tiering, and diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ScriptId {
    /// ASCII, Latin-1, Latin Extended, and Vietnamese.
    Latin = 0,
    /// Greek and polytonic Greek Extended.
    Greek = 1,
    /// Cyrillic and Cyrillic Extended.
    Cyrillic = 2,
    /// Armenian.
    Armenian = 3,
    /// Georgian (Mkhedruli, Asomtavruli, Mtavruli, Nuskhuri).
    Georgian = 4,
    /// Hebrew.
    Hebrew = 5,
    /// Arabic, Arabic Supplement, Extended, and Presentation Forms.
    Arabic = 6,
    /// Devanagari.
    Devanagari = 7,
    /// Bengali.
    Bengali = 8,
    /// Gurmukhi.
    Gurmukhi = 9,
    /// Gujarati.
    Gujarati = 10,
    /// Oriya (Odia).
    Oriya = 11,
    /// Tamil.
    Tamil = 12,
    /// Telugu.
    Telugu = 13,
    /// Kannada.
    Kannada = 14,
    /// Malayalam.
    Malayalam = 15,
    /// Sinhala.
    Sinhala = 16,
    /// Thai.
    Thai = 17,
    /// Lao.
    Lao = 18,
    /// Tibetan.
    Tibetan = 19,
    /// Myanmar.
    Myanmar = 20,
    /// Khmer.
    Khmer = 21,
    /// Ethiopic.
    Ethiopic = 22,
    /// Han ideographs, CJK radicals, Bopomofo, and CJK punctuation.
    Han = 23,
    /// Supplementary-plane / rare CJK ideographs.
    RareHan = 24,
    /// Japanese Hiragana and Katakana.
    Kana = 25,
    /// Korean Hangul syllables and compatibility jamo.
    Hangul = 26,
    /// Conjoining / archaic Hangul Jamo.
    HangulJamo = 27,
    /// Fullwidth and halfwidth CJK punctuation and ASCII forms (`U+FF01..=U+FFEE`).
    FullwidthPunct = 28,
    /// Mathematical operators and Mathematical Alphanumeric Symbols.
    Math = 29,
    /// Arrows, box drawing, geometric shapes, and technical symbols.
    Symbols = 30,
    /// Emoji and pictographs (BMP dingbats/misc symbols and SMP emoji blocks).
    Emoji = 31,
    /// Common punctuation, digits, or unclassified Unicode blocks.
    Other = 32,
}

impl ScriptId {
    /// All concrete script variants (excluding [`ScriptId::Other`]).
    pub const ALL: &[Self] = &[
        Self::Latin,
        Self::Greek,
        Self::Cyrillic,
        Self::Armenian,
        Self::Georgian,
        Self::Hebrew,
        Self::Arabic,
        Self::Devanagari,
        Self::Bengali,
        Self::Gurmukhi,
        Self::Gujarati,
        Self::Oriya,
        Self::Tamil,
        Self::Telugu,
        Self::Kannada,
        Self::Malayalam,
        Self::Sinhala,
        Self::Thai,
        Self::Lao,
        Self::Tibetan,
        Self::Myanmar,
        Self::Khmer,
        Self::Ethiopic,
        Self::Han,
        Self::RareHan,
        Self::Kana,
        Self::Hangul,
        Self::HangulJamo,
        Self::FullwidthPunct,
        Self::Math,
        Self::Symbols,
        Self::Emoji,
    ];

    /// Bitmask value (`1u64 << (self as u8)`) for compact index storage.
    pub const fn bit(self) -> u64 {
        1u64 << (self as u8)
    }

    /// Returns `true` for CJK ideographic/syllabic scripts whose optical size
    /// aligns by ideographic height rather than Latin x-height.
    pub const fn is_ideographic(self) -> bool {
        matches!(
            self,
            Self::Han | Self::RareHan | Self::Kana | Self::Hangul | Self::FullwidthPunct
        )
    }

    /// Returns the human-readable script name used in diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Latin => "Latin",
            Self::Greek => "Greek",
            Self::Cyrillic => "Cyrillic",
            Self::Armenian => "Armenian",
            Self::Georgian => "Georgian",
            Self::Hebrew => "Hebrew",
            Self::Arabic => "Arabic",
            Self::Devanagari => "Devanagari",
            Self::Bengali => "Bengali",
            Self::Gurmukhi => "Gurmukhi",
            Self::Gujarati => "Gujarati",
            Self::Oriya => "Oriya",
            Self::Tamil => "Tamil",
            Self::Telugu => "Telugu",
            Self::Kannada => "Kannada",
            Self::Malayalam => "Malayalam",
            Self::Sinhala => "Sinhala",
            Self::Thai => "Thai",
            Self::Lao => "Lao",
            Self::Tibetan => "Tibetan",
            Self::Myanmar => "Myanmar",
            Self::Khmer => "Khmer",
            Self::Ethiopic => "Ethiopic",
            Self::Han => "Chinese/Japanese (CJK)",
            Self::RareHan => "rare CJK ideograph",
            Self::Kana => "Japanese (kana)",
            Self::Hangul => "Korean (Hangul)",
            Self::HangulJamo => "Korean (Hangul Jamo)",
            Self::FullwidthPunct => "fullwidth CJK punctuation",
            Self::Math => "math symbol",
            Self::Symbols => "arrow or box-drawing symbol",
            Self::Emoji => "emoji or pictograph",
            Self::Other => "other script or Unicode symbol",
        }
    }

    /// Representative probe code points used to detect script coverage in a
    /// font's `cmap` table during system font indexing.
    pub const fn probe_chars(self) -> &'static [char] {
        match self {
            Self::Latin => &['A', 'a', 'e', '\u{00E9}'],
            Self::Greek => &['\u{0391}', '\u{03B1}', '\u{03A9}'],
            Self::Cyrillic => &['\u{0410}', '\u{0430}', '\u{0416}'],
            Self::Armenian => &['\u{0531}', '\u{0561}', '\u{0540}'],
            Self::Georgian => &['\u{10D0}', '\u{10D1}', '\u{10E1}'],
            Self::Hebrew => &['\u{05D0}', '\u{05D1}', '\u{05E9}'],
            Self::Arabic => &['\u{0627}', '\u{0628}', '\u{0645}'],
            Self::Devanagari => &['\u{0915}', '\u{0928}', '\u{092E}'],
            Self::Bengali => &['\u{0995}', '\u{09AC}'],
            Self::Gurmukhi => &['\u{0A15}', '\u{0A38}'],
            Self::Gujarati => &['\u{0A95}', '\u{0AA8}'],
            Self::Oriya => &['\u{0B15}', '\u{0B28}'],
            Self::Tamil => &['\u{0B95}', '\u{0BA4}'],
            Self::Telugu => &['\u{0C15}', '\u{0C28}'],
            Self::Kannada => &['\u{0C95}', '\u{0CA8}'],
            Self::Malayalam => &['\u{0D15}', '\u{0D28}'],
            Self::Sinhala => &['\u{0D9A}', '\u{0DB1}'],
            Self::Thai => &['\u{0E01}', '\u{0E02}', '\u{0E2A}'],
            Self::Lao => &['\u{0E81}', '\u{0E99}'],
            Self::Tibetan => &['\u{0F40}', '\u{0F53}'],
            Self::Myanmar => &['\u{1000}', '\u{1014}'],
            Self::Khmer => &['\u{1780}', '\u{1793}'],
            Self::Ethiopic => &['\u{1200}', '\u{1208}'],
            Self::Han => &['\u{4E2D}', '\u{6587}', '\u{6C34}'],
            Self::RareHan => &['\u{20000}', '\u{20021}'],
            Self::Kana => &['\u{3042}', '\u{3044}', '\u{30A2}'],
            Self::Hangul => &['\u{AC00}', '\u{D55C}', '\u{C548}'],
            Self::HangulJamo => &['\u{1100}', '\u{1161}'],
            Self::FullwidthPunct => &['\u{FF5E}', '\u{FF0C}', '\u{FF01}'],
            Self::Math => &['\u{1D400}', '\u{2200}', '\u{222B}'],
            Self::Symbols => &['\u{2192}', '\u{250C}', '\u{2500}'],
            Self::Emoji => &['\u{1F44D}', '\u{1F600}', '\u{2764}'],
            Self::Other => &[],
        }
    }
}
