//! The open fonts that replace each Microsoft Office font, in the order in
//! which a converter must try them.

use std::num::NonZeroU16;

use crate::sfnt::FontMetrics;
use crate::word_leading::LineMetrics;

/// Where an open font comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// Compatifont 0.3.1, under OFL-1.1.
    Compatifont,
    /// The fonts of `weavon setup --fonts office`.
    OfficePack,
    /// The Croscore fonts Arimo, Tinos and Cousine.
    Croscore,
}

/// How close an open font is to the Office font that it replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fit {
    /// The advance widths of the common Latin characters are equal, so a line
    /// breaks at the same word.
    Widths,
    /// The font has a similar purpose. Its character widths can differ.
    /// Noto Symbols CF also needs a character map for the source font.
    Kind,
}

/// An open font that replaces an Office font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Substitute {
    /// The family name in the font file.
    pub family: &'static str,
    /// Where the font comes from.
    pub source: Source,
    /// How close the font is.
    pub fit: Fit,
}

/// An Office font family and the open fonts that replace it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficeFamily {
    /// The family name that a document gives.
    pub name: &'static str,
    /// Different names for the family.
    pub aliases: &'static [&'static str],
    /// The metrics of the regular face. Use [`line_metrics`] for other styles.
    /// Symbol families give the metrics of Noto Symbols CF.
    pub line: LineMetrics,
    /// The open fonts. The first one that is installed is the one to use.
    pub substitutes: &'static [Substitute],
}

const fn line(ascent: i32, descent: i32, leading: i32) -> LineMetrics {
    LineMetrics {
        units_per_em: NonZeroU16::MIN.saturating_add(2048 - 1),
        ascent,
        descent,
        leading,
    }
}

const fn substitute(family: &'static str, source: Source, fit: Fit) -> Substitute {
    Substitute {
        family,
        source,
        fit,
    }
}

const fn compatifont(family: &'static str) -> Substitute {
    substitute(family, Source::Compatifont, Fit::Widths)
}

const fn office_pack(family: &'static str) -> Substitute {
    substitute(family, Source::OfficePack, Fit::Widths)
}

const SANS: [Substitute; 3] = [
    substitute("Arimo CF", Source::Compatifont, Fit::Kind),
    substitute("Liberation Sans", Source::OfficePack, Fit::Kind),
    substitute("Arimo", Source::Croscore, Fit::Kind),
];
const SERIF: [Substitute; 3] = [
    substitute("Tinos CF", Source::Compatifont, Fit::Kind),
    substitute("Liberation Serif", Source::OfficePack, Fit::Kind),
    substitute("Tinos", Source::Croscore, Fit::Kind),
];
const MONO: [Substitute; 3] = [
    substitute("Curunír CF", Source::Compatifont, Fit::Kind),
    substitute("Liberation Mono", Source::OfficePack, Fit::Kind),
    substitute("Cousine", Source::Croscore, Fit::Kind),
];

const SYMBOLS: &[Substitute] = &[substitute(
    "Noto Symbols CF",
    Source::Compatifont,
    Fit::Kind,
)];
const SYMBOL_LINE: LineMetrics = LineMetrics {
    units_per_em: NonZeroU16::MIN.saturating_add(1000 - 1),
    ascent: 3105,
    descent: 2550,
    leading: 0,
};

/// The Office families and their substitutes in order of preference.
pub const OFFICE_FAMILIES: &[OfficeFamily] = &[
    OfficeFamily {
        name: "Calibri",
        aliases: &[],
        line: line(1950, 550, 0),
        substitutes: &[
            compatifont("Celeborn CF"),
            office_pack("Carlito"),
            SANS[0],
            SANS[1],
            SANS[2],
        ],
    },
    OfficeFamily {
        name: "Calibri Light",
        aliases: &[],
        line: line(1950, 550, 0),
        substitutes: &[
            substitute("Celeborn CF", Source::Compatifont, Fit::Kind),
            substitute("Carlito", Source::OfficePack, Fit::Kind),
            SANS[0],
            SANS[1],
            SANS[2],
        ],
    },
    OfficeFamily {
        name: "Cambria",
        aliases: &[],
        line: line(1946, 455, 0),
        substitutes: &[
            compatifont("Caladea CF"),
            office_pack("Caladea"),
            SERIF[0],
            SERIF[1],
            SERIF[2],
        ],
    },
    OfficeFamily {
        name: "Arial",
        aliases: &["Helvetica"],
        line: line(1854, 434, 67),
        substitutes: &[
            compatifont("Arimo CF"),
            office_pack("Liberation Sans"),
            substitute("Arimo", Source::Croscore, Fit::Widths),
        ],
    },
    OfficeFamily {
        name: "Arial Narrow",
        aliases: &[],
        line: line(1888, 431, 31),
        substitutes: &[compatifont("Arimo Narrow CF"), SANS[0], SANS[1], SANS[2]],
    },
    OfficeFamily {
        name: "Arial Black",
        aliases: &[],
        line: line(2254, 634, 0),
        substitutes: &[compatifont("Arimo Black CF"), SANS[0], SANS[1], SANS[2]],
    },
    OfficeFamily {
        name: "Times New Roman",
        aliases: &["Times"],
        line: line(1825, 443, 87),
        substitutes: &[
            compatifont("Tinos CF"),
            office_pack("Liberation Serif"),
            substitute("Tinos", Source::Croscore, Fit::Widths),
        ],
    },
    OfficeFamily {
        name: "Courier New",
        aliases: &["Courier"],
        line: line(1705, 615, 0),
        substitutes: &[
            compatifont("Curunír CF"),
            office_pack("Liberation Mono"),
            substitute("Cousine", Source::Croscore, Fit::Widths),
        ],
    },
    OfficeFamily {
        name: "Georgia",
        aliases: &[],
        line: line(1878, 449, 0),
        substitutes: &[
            compatifont("Gelasio CF"),
            office_pack("Gelasio"),
            SERIF[0],
            SERIF[1],
            SERIF[2],
        ],
    },
    OfficeFamily {
        name: "Segoe UI",
        aliases: &[],
        line: line(2210, 514, 0),
        substitutes: &[
            compatifont("Sindar CF"),
            office_pack("Selawik"),
            SANS[0],
            SANS[1],
            SANS[2],
        ],
    },
    OfficeFamily {
        name: "Aptos",
        aliases: &[],
        line: line(1923, 577, 0),
        substitutes: &[compatifont("Intos CF"), SANS[0], SANS[1], SANS[2]],
    },
    OfficeFamily {
        name: "Aptos Display",
        aliases: &[],
        line: line(1923, 577, 0),
        substitutes: &[
            compatifont("Intos Display CF"),
            substitute("Intos CF", Source::Compatifont, Fit::Kind),
            SANS[0],
            SANS[1],
            SANS[2],
        ],
    },
    OfficeFamily {
        name: "Verdana",
        aliases: &[],
        line: line(2059, 430, 0),
        substitutes: &[compatifont("Varda CF"), SANS[0], SANS[1], SANS[2]],
    },
    OfficeFamily {
        name: "Tahoma",
        aliases: &[],
        line: line(2049, 423, 0),
        substitutes: &[compatifont("Tulkas CF"), SANS[0], SANS[1], SANS[2]],
    },
    OfficeFamily {
        name: "Comic Sans MS",
        aliases: &[],
        line: line(2257, 597, 0),
        substitutes: &[compatifont("Comic Relief CF"), SANS[0], SANS[1], SANS[2]],
    },
    OfficeFamily {
        name: "Consolas",
        aliases: &[],
        line: line(1884, 514, 0),
        substitutes: &MONO,
    },
    OfficeFamily {
        name: "Trebuchet MS",
        aliases: &[],
        line: line(1923, 455, 0),
        substitutes: &SANS,
    },
    OfficeFamily {
        name: "Palatino Linotype",
        aliases: &[],
        line: line(2150, 613, 0),
        substitutes: &SERIF,
    },
    OfficeFamily {
        name: "Cambria Math",
        aliases: &[],
        line: line(6383, 5045, 0),
        substitutes: &[compatifont("Caladea Math CF")],
    },
    OfficeFamily {
        name: "Leelawadee UI",
        aliases: &[],
        line: line(2210, 514, 0),
        substitutes: &[compatifont("Plumeria CF")],
    },
    OfficeFamily {
        name: "DengXian",
        aliases: &[],
        line: line(1659, 475, 0),
        substitutes: &[compatifont("Noto Clean SC CF")],
    },
    OfficeFamily {
        name: "MS Gothic",
        aliases: &[],
        line: line(1760, 288, 0),
        substitutes: &[compatifont("Noto Gothic JP CF")],
    },
    OfficeFamily {
        name: "SimHei",
        aliases: &[],
        line: line(1760, 288, 288),
        substitutes: &[compatifont("Noto Hei SC CF")],
    },
    OfficeFamily {
        name: "Yu Gothic",
        aliases: &[],
        line: line(2017, 619, 645),
        substitutes: &[compatifont("Noto Sans JP CF")],
    },
    OfficeFamily {
        name: "Malgun Gothic",
        aliases: &[],
        line: line(2229, 495, 0),
        substitutes: &[compatifont("Noto Sans KR CF")],
    },
    OfficeFamily {
        name: "Microsoft YaHei",
        aliases: &[],
        line: line(2167, 536, 0),
        substitutes: &[compatifont("Noto Sans SC CF")],
    },
    OfficeFamily {
        name: "Microsoft JhengHei",
        aliases: &[],
        line: line(2203, 521, 0),
        substitutes: &[compatifont("Noto Sans TC CF")],
    },
    OfficeFamily {
        name: "MS Mincho",
        aliases: &[],
        line: line(1760, 288, 0),
        substitutes: &[compatifont("Noto Serif JP CF")],
    },
    OfficeFamily {
        name: "SimSun",
        aliases: &[],
        line: line(1760, 288, 288),
        substitutes: &[compatifont("Noto Serif SC CF")],
    },
    OfficeFamily {
        name: "PMingLiU",
        aliases: &[],
        line: line(1640, 408, 408),
        substitutes: &[compatifont("Noto Serif TC CF")],
    },
    OfficeFamily {
        name: "Symbol",
        aliases: &["SymbolMT"],
        line: SYMBOL_LINE,
        substitutes: SYMBOLS,
    },
    OfficeFamily {
        name: "Wingdings",
        aliases: &["Wingdings 2", "Wingdings 3"],
        line: SYMBOL_LINE,
        substitutes: SYMBOLS,
    },
    OfficeFamily {
        name: "Webdings",
        aliases: &[],
        line: SYMBOL_LINE,
        substitutes: SYMBOLS,
    },
];

/// The suffixes of the names that Windows maps to Arial, Courier New and Times
/// New Roman, for example `Times New Roman CYR`.
const CODE_PAGES: [&str; 5] = [" Baltic", " CE", " CYR", " Greek", " TUR"];

/// Returns the Office family that a document names, compared without case.
///
/// `name` can be a list of CSS families, which a document from a web page can
/// have. The first family of the list counts.
pub fn office_family(name: &str) -> Option<&'static OfficeFamily> {
    let name = first_name(name);
    find(name).or_else(|| {
        let base = CODE_PAGES
            .iter()
            .find_map(|page| strip_suffix(name, page))?;
        find(base)
            .filter(|family| matches!(family.name, "Arial" | "Courier New" | "Times New Roman"))
    })
}

/// The line metrics that Word uses for text in the font `named` when the text
/// is drawn with `drawn`.
///
/// The requested face keeps its own metrics. For example, a document that
/// requests Helvetica keeps the metrics of an installed Helvetica face.
/// A substitute uses the Office metrics for its style. If the style has no
/// separate metrics, the substitute uses the regular face.
pub fn line_metrics(named: &str, drawn: &FontMetrics<'_>) -> LineMetrics {
    let Some(office) = office_family(named) else {
        return LineMetrics::of(drawn);
    };
    if drawn.family().is_some_and(|family| {
        family.eq_ignore_ascii_case(office.name) || family.eq_ignore_ascii_case(first_name(named))
    }) {
        return LineMetrics::of(drawn);
    }
    match office.name {
        "Arial Narrow" => match drawn.subfamily().as_deref() {
            Some("Bold") => line(1910, 431, 9),
            Some("Italic") => line(1873, 431, 46),
            Some("Bold Italic") => line(1916, 434, 0),
            _ => office.line,
        },
        "Yu Gothic" if drawn.subfamily().as_deref() == Some("Bold") => line(2024, 612, 645),
        _ => office.line,
    }
}

fn find(name: &str) -> Option<&'static OfficeFamily> {
    let same = |other: &str| name.eq_ignore_ascii_case(other);
    OFFICE_FAMILIES
        .iter()
        .find(|family| same(family.name) || family.aliases.iter().any(|alias| same(alias)))
}

fn first_name(list: &str) -> &str {
    let first = list.split_once(',').map_or(list, |(first, _)| first);
    first.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\''))
}

fn strip_suffix<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    let (base, end) = name.split_at_checked(name.len().checked_sub(suffix.len())?)?;
    end.eq_ignore_ascii_case(suffix).then_some(base)
}
