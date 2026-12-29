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
        const NAMES: &str = "LatinGreekCyrillicArmenianGeorgianHebrewArabicDevanagariBengaliGurmukhiGujaratiOriyaTamilTeluguKannadaMalayalamSinhalaThaiLaoTibetanMyanmarKhmerEthiopicChinese/Japanese (CJK)rare CJK ideographJapanese (kana)Korean (Hangul)Korean (Hangul Jamo)fullwidth CJK punctuationmath symbolarrow or box-drawing symbolem\
oji or pictographother script or Unicode symbol";
        const OFFSETS: [u16; 34] = [
            0, 5, 10, 18, 26, 34, 40, 46, 56, 63, 71, 79, 84, 89, 95, 102, 111, 118, 122, 125, 132,
            139, 144, 152, 174, 192, 207, 222, 242, 267, 278, 305, 324, 354,
        ];
        let idx = self as usize;
        let (_, tail) = NAMES.as_bytes().split_at(OFFSETS[idx] as usize);
        let (part, _) = tail.split_at((OFFSETS[idx + 1] - OFFSETS[idx]) as usize);
        match std::str::from_utf8(part) {
            Ok(name) => name,
            Err(_) => "",
        }
    }

    /// Representative probe code points used to detect script coverage in a
    /// font's `cmap` table during system font indexing.
    pub const fn probe_chars(self) -> &'static [char] {
        const PROBES: [char; 81] = [
            'A',
            'a',
            'e',
            '\u{00E9}',
            '\u{0391}',
            '\u{03B1}',
            '\u{03A9}',
            '\u{0410}',
            '\u{0430}',
            '\u{0416}',
            '\u{0531}',
            '\u{0561}',
            '\u{0540}',
            '\u{10D0}',
            '\u{10D1}',
            '\u{10E1}',
            '\u{05D0}',
            '\u{05D1}',
            '\u{05E9}',
            '\u{0627}',
            '\u{0628}',
            '\u{0645}',
            '\u{0915}',
            '\u{0928}',
            '\u{092E}',
            '\u{0995}',
            '\u{09AC}',
            '\u{0A15}',
            '\u{0A38}',
            '\u{0A95}',
            '\u{0AA8}',
            '\u{0B15}',
            '\u{0B28}',
            '\u{0B95}',
            '\u{0BA4}',
            '\u{0C15}',
            '\u{0C28}',
            '\u{0C95}',
            '\u{0CA8}',
            '\u{0D15}',
            '\u{0D28}',
            '\u{0D9A}',
            '\u{0DB1}',
            '\u{0E01}',
            '\u{0E02}',
            '\u{0E2A}',
            '\u{0E81}',
            '\u{0E99}',
            '\u{0F40}',
            '\u{0F53}',
            '\u{1000}',
            '\u{1014}',
            '\u{1780}',
            '\u{1793}',
            '\u{1200}',
            '\u{1208}',
            '\u{4E2D}',
            '\u{6587}',
            '\u{6C34}',
            '\u{20000}',
            '\u{20021}',
            '\u{3042}',
            '\u{3044}',
            '\u{30A2}',
            '\u{AC00}',
            '\u{D55C}',
            '\u{C548}',
            '\u{1100}',
            '\u{1161}',
            '\u{FF5E}',
            '\u{FF0C}',
            '\u{FF01}',
            '\u{1D400}',
            '\u{2200}',
            '\u{222B}',
            '\u{2192}',
            '\u{250C}',
            '\u{2500}',
            '\u{1F44D}',
            '\u{1F600}',
            '\u{2764}',
        ];
        const OFFSETS: [u8; 34] = [
            0, 4, 7, 10, 13, 16, 19, 22, 25, 27, 29, 31, 33, 35, 37, 39, 41, 43, 46, 48, 50, 52,
            54, 56, 59, 61, 64, 67, 69, 72, 75, 78, 81, 81,
        ];
        let idx = self as usize;
        let (_, tail) = PROBES.split_at(OFFSETS[idx] as usize);
        let (part, _) = tail.split_at((OFFSETS[idx + 1] - OFFSETS[idx]) as usize);
        part
    }
}
