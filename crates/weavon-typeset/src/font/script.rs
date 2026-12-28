use super::*;

/// Returns `true` for an invisible formatting character.
pub(super) fn is_format(c: char) -> bool {
    matches!(u32::from(c), 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF | 0xAD)
}

/// The script of a character that no embedded font has, for the warning
/// `W_PDF_GLYPH_MISSING`. The number is a row of `data/scripts.tsv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Script(u8);

impl Script {
    /// Standalone or archaic conjoining jamo that did not compose to Hangul syllables.
    const HANGUL_JAMO: Self = Self(1);
    const OTHER: Self = Self(32);

    pub(super) fn of(c: char) -> Self {
        cold_tables::class(cold_tables::SCRIPT_POINTS, c).map_or(Self::OTHER, Self)
    }

    fn column(self, column: usize) -> &'static str {
        let mut rows = cold_tables::text(cold_tables::SCRIPTS).lines();
        let row = rows.nth(usize::from(self.0)).unwrap_or_default();
        row.split('\t').nth(column).unwrap_or_default()
    }

    /// The name of the script in the warning.
    pub(super) fn name(self) -> &'static str {
        self.column(0)
    }

    /// Names the font (or font pack / system family) that is missing for this
    /// script so the missing-glyph diagnostic identifies what to install or
    /// supply.
    pub(super) fn missing_font_name(self) -> &'static str {
        self.column(1)
    }

    /// The argument of `weavon setup --fonts` that installs a font for the
    /// script, if a font pack has the script.
    pub(super) fn pack(self) -> Option<&'static str> {
        Some(self.column(2)).filter(|pack| !pack.is_empty())
    }

    /// The argument of `weavon setup --fonts` that installs a font for `c`,
    /// checked against the exact `cmap` coverage of the pinned pack fonts.
    pub(super) fn pack_for(self, c: char) -> Option<&'static str> {
        self.pack()
            .filter(|pack| super::super::pack_coverage::covers(pack, c))
    }

    /// The help text of the warning.
    pub(super) fn help_for(self, pack: Option<&'static str>) -> String {
        match pack {
            Some(pack) => message(cold_tables::SCRIPT_PACK_HELP, &[pack]),
            None if self == Self::HANGUL_JAMO => {
                cold_tables::text(cold_tables::JAMO_HELP).to_owned()
            }
            None => cold_tables::text(cold_tables::SCRIPT_HELP).to_owned(),
        }
    }
}

/// The CJK language of a document, which selects the first font pack and
/// the face of a collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CjkLang {
    /// Chinese in simplified characters.
    ChineseSimplified,
    /// Chinese in traditional characters.
    ChineseTraditional,
    /// Japanese.
    Japanese,
    /// Korean.
    Korean,
}

impl CjkLang {
    /// Returns the language of a BCP-47 tag, for example `zh-Hans` or
    /// `ko-KR`, or `None` for another language. A `zh` tag without a script
    /// or region subtag is Simplified Chinese.
    pub(super) fn from_tag(tag: &str) -> Option<Self> {
        let mut parts = tag.split(['-', '_']);
        let primary = parts.next()?.to_ascii_lowercase();
        weavon_ast::match_name! { primary.as_str(),
            "zh" => {
                let subtag = parts.next().unwrap_or("").to_ascii_lowercase();
                Some(weavon_ast::match_name! { subtag.as_str(),
                    "hant" | "tw" | "hk" | "mo" => Self::ChineseTraditional,
                    _ => Self::ChineseSimplified,
                })
            },
            "ja" => Some(Self::Japanese),
            "ko" => Some(Self::Korean),
            _ => None,
        }
    }

    /// The id of the font pack for the language, as in `FONT_PACKS`.
    pub(super) fn pack(self) -> &'static str {
        match self {
            Self::ChineseSimplified | Self::ChineseTraditional => "chinese",
            Self::Japanese => "japanese",
            Self::Korean => "korean",
        }
    }

    /// The pack ids in preference order. Japanese is already first in
    /// `FONT_PACKS`, so it keeps the default order.
    pub(super) fn preferred_packs(self) -> &'static [&'static str] {
        match self {
            Self::ChineseSimplified | Self::ChineseTraditional => {
                &["chinese", "japanese", "korean", "arabic", "math"]
            }
            Self::Korean => &["korean", "chinese", "japanese", "arabic", "math"],
            Self::Japanese => &[],
        }
    }
}

/// `true` for a character of a run of Chinese or Japanese text: a Han
/// ideograph, a kana letter or a CJK punctuation mark. Hangul is not in the
/// set, as a Korean face, and not the Chinese or Japanese face of the run,
/// gives it.
pub(crate) fn is_han_run_char(c: char) -> bool {
    super::super::cjk::is_unambiguous_cjk(c)
        && super::super::cjk::classify_char(c) != super::super::cjk::CjkClass::Hangul
}

/// `true` when the language tag `tag` names Chinese, Japanese or Korean.
pub fn is_cjk_lang_tag(tag: &str) -> bool {
    CjkLang::from_tag(tag).is_some()
}

/// Returns the CJK language of `doc`: the language tag when it names one,
/// else the script of the text.
///
/// Hiragana decides first, then Hangul, then Han. Katakana alone does not
/// select Japanese, because a Chinese document often quotes Japanese names
/// in katakana.
pub fn document_cjk_lang(doc: &Pandoc, tag: &str) -> Option<CjkLang> {
    if let Some(lang) = CjkLang::from_tag(tag) {
        return Some(lang);
    }
    #[derive(Default)]
    struct Counts {
        hiragana: usize,
        hangul: usize,
        han: usize,
    }
    impl Counts {
        fn add(&mut self, text: &str) {
            if text.is_ascii() {
                return;
            }
            for c in text.chars() {
                match u32::from(c) {
                    0x3040..=0x309F => self.hiragana += 1,
                    0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7AF => {
                        self.hangul += 1;
                    }
                    0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF => {
                        self.han += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    impl Visitor for Counts {
        fn inline(&mut self, inline: &Inline) {
            match inline {
                Inline::Str(text) => self.add(text.as_str()),
                Inline::Code(content) => self.add(content.1.as_str()),
                _ => {}
            }
        }
        fn block(&mut self, block: &Block) {
            if let Block::CodeBlock(content) = block {
                self.add(content.1.as_str());
            }
        }
    }
    let mut counts = Counts::default();
    query(doc, &mut counts);
    if counts.hiragana > 0 {
        Some(CjkLang::Japanese)
    } else if counts.hangul > 0 {
        Some(CjkLang::Korean)
    } else if counts.han > 0 {
        Some(CjkLang::ChineseSimplified)
    } else {
        None
    }
}
