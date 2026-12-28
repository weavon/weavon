macro_rules! words {
    ($($word:ident => $($name:literal)|+,)+) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Word {
            $($word,)+
            Other,
        }

        impl Word {
            fn new(name: &str) -> Self {
                weavon_ast::match_name! { name,
                    $($($name)|+ => Self::$word,)+
                    _ => Self::Other,
                }
            }
        }
    };
}

words! {
    Title => "title",
    Author => "author",
    Subject => "subject",
    Keywords => "keywords",
    Operator => "operator",
    Company => "company",
    Manager => "manager",
    Category => "category",
    Comment => "comment",
    Doccomm => "doccomm",
    Hlinkbase => "hlinkbase",
    Generator => "generator",
    B => "b",
    I => "i",
    Ul => "ul",
    Ulnone => "ulnone",
    Strike => "strike" | "deleted",
    Super => "super" | "up",
    Sub => "sub" | "dn",
    Scaps => "scaps",
    Nosupersub => "nosupersub",
    Ansi => "ansi",
    Mac => "mac",
    Pc => "pc",
    Pca => "pca",
    Ansicpg => "ansicpg",
    Uc => "uc",
    Deff => "deff",
    F => "f",
    V => "v",
    Caps => "caps",
    Htmlrtf => "htmlrtf",
    Plain => "plain",
    Outlinelevel => "outlinelevel",
    Rtlpar => "rtlpar",
    Ltrpar => "ltrpar",
    Ls => "ls",
    Ilvl => "ilvl",
    Intbl => "intbl",
    Itap => "itap",
    Trowd => "trowd",
    Par => "par",
    Pard => "pard",
    Line => "line",
    Cell => "cell",
    Nestcell => "nestcell",
    Row => "row",
    Nestrow => "nestrow",
    Tab => "tab",
    Zwnj => "zwnj",
    Zwj => "zwj",
    Ltrmark => "ltrmark",
    Rtlmark => "rtlmark",
    Emdash => "emdash",
    Endash => "endash",
    WideSpace => "emspace" | "enspace" | "qmspace",
    Lquote => "lquote",
    Rquote => "rquote",
    Ldblquote => "ldblquote",
    Rdblquote => "rdblquote",
    Bullet => "bullet",
    U => "u",
    S => "s",
    Bin => "bin",
    OtherStyle => "cs" | "ts",
    Sbasedon => "sbasedon",
    Fcharset => "fcharset",
    Cpg => "cpg",
    Fmodern => "fmodern",
    Fonttbl => "fonttbl",
    Stylesheet => "stylesheet",
    Listtable => "listtable",
    List => "list",
    Listid => "listid",
    Listlevel => "listlevel",
    Levelnfc => "levelnfc",
    Levelstartat => "levelstartat",
    Listoverridetable => "listoverridetable",
    Listoverride => "listoverride",
    Lfolevel => "lfolevel",
    Pn => "pn",
    Pnlvlblt => "pnlvlblt",
    Pnucrm => "pnucrm",
    Pnlcrm => "pnlcrm",
    Pnucltr => "pnucltr",
    Pnlcltr => "pnlcltr",
    Pnstart => "pnstart",
    Listtext => "listtext" | "pntext",
    Info => "info",
    Bkmkstart => "bkmkstart",
    Bkmkend => "bkmkend",
    Footnote => "footnote",
    Chftn => "chftn",
    Field => "field",
    Fldinst => "fldinst",
    Fldrslt => "fldrslt",
    Pict => "pict",
    Pngblip => "pngblip",
    Jpegblip => "jpegblip",
    Emfblip => "emfblip",
    Picwgoal => "picwgoal",
    Pichgoal => "pichgoal",
    Shape => "shp" | "shpinst" | "shppict" | "nonshppict",
    Shptxt => "shptxt",
    Shprslt => "shprslt",
    Nesttableprops => "nesttableprops",
    Upr => "upr",
    Ud => "ud",
    Opaque => "datafield" | "themedata" | "colorschememapping",
    Ignored => "colortbl" | "filetbl" | "revtbl" | "rsidtbl" | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr" | "footerf" | "nonesttables" | "object" | "annotation" | "xmlnstbl" | "mmathpr" | "listpicture",
}

impl Word {
    pub(crate) const fn field(self) -> Option<&'static str> {
        Some(match self {
            Self::Title => "title",
            Self::Author => "author",
            Self::Subject => "subject",
            Self::Keywords => "keywords",
            Self::Operator => "operator",
            Self::Company => "company",
            Self::Manager => "manager",
            Self::Category => "category",
            Self::Comment => "comment",
            Self::Doccomm => "doccomm",
            Self::Hlinkbase => "hlinkbase",
            Self::Generator => "generator",
            _ => return None,
        })
    }
}

const MAX_CACHED_NAME: usize = 8;

pub(super) struct WordCache {
    keys: [u64; 64],
    words: [Word; 64],
}

impl WordCache {
    pub(super) const fn new() -> Self {
        Self {
            keys: [0; 64],
            words: [Word::Other; 64],
        }
    }

    #[inline]
    pub(super) fn word(&mut self, input: &str, start: usize) -> (Word, usize) {
        let mut key = 0u64;
        let mut end = start;
        while let Some(byte) = input.as_bytes().get(end)
            && byte.is_ascii_alphabetic()
        {
            key = key << 8 | u64::from(*byte);
            end += 1;
        }
        let slot = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 58) as usize;
        if self.keys[slot] == key && end - start <= MAX_CACHED_NAME {
            return (self.words[slot], end);
        }
        let word = Word::new(weavon_core::shared::str_range(input, start, end));
        if end - start <= MAX_CACHED_NAME {
            self.keys[slot] = key;
            self.words[slot] = word;
        }
        (word, end)
    }
}
