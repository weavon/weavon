//! Builds the hyphenation and font coverage data.

use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::{env, fs};

use weavon_buildutil::zlib;

#[path = "build/char_classes.rs"]
mod char_classes;
#[path = "data/font_names.rs"]
mod font_names;
#[path = "build/hyphen.rs"]
mod hyphen;

const PATTERNS: &str = "src/hyphen_data/patterns.bin";
const COVERAGE: &str = "data/pack_coverage.tsv";
const SCRIPTS: &str = "data/scripts.tsv";
const CHAR_CLASSES: &str = "data/char_classes.tsv";

const COLD_TEXTS: &[(&str, &str)] = &[
    (
        "SUPPORTED_PACKAGES",
        "amsmath amssymb amsfonts amsthm mathtools hyperref graphicx xcolor color booktabs fontenc inputenc geometry lmodern iftex unicode-math fontspec bookmark xurl url upquote microtype parskip longtable array calc babel polyglossia csquotes textcomp",
    ),
    (
        "MATH_TAG_IGNORED",
        "The embedded PDF engine does not show the equation {} {} of the formula {}.",
    ),
    (
        "MATH_TAG_HELP",
        "Write the number as a part of the formula, for example \\qquad (1), or use an external engine, for example --pdf-engine=lualatex.",
    ),
    (
        "MATH_FALLBACK",
        "The embedded PDF engine cannot typeset the formula {}: {}. The PDF shows its text form.",
    ),
    (
        "RAW_LATEX_UNSUPPORTED",
        "The embedded PDF engine does not support this raw LaTeX and skips it: {}{}.",
    ),
    (
        "RAW_LATEX_FRAGMENTS_HELP",
        "Use --pdf-fallback=document or an external engine, for example --pdf-engine=lualatex, to typeset the whole document.",
    ),
    (
        "RAW_LATEX_HELP",
        "Use --pdf-fallback=fragment to compile it with an external LaTeX engine, --pdf-fallback=document or --pdf-engine=lualatex to typeset the whole document with one.",
    ),
    (
        "FRAGMENT_FAILED",
        "The raw LaTeX fragment did not compile, so the PDF skips it: {}.",
    ),
    (
        "FRAGMENT_HELP",
        "Install lualatex, xelatex, or pdflatex, or fix the LaTeX of the fragment.",
    ),
    (
        "PACKAGE_UNSUPPORTED",
        "The embedded PDF engine does not support the LaTeX package {} and skips it.",
    ),
    (
        "PACKAGE_HELP",
        "Use --pdf-fallback={} or an external engine, for example --pdf-engine=lualatex.",
    ),
    (
        "MATH_ALPHABET_FALLBACK",
        "The PDF shows some mathematical letters or digits in plain form, for example {} for {}.",
    ),
    (
        "RAW_HTML_IGNORED",
        "The embedded PDF engine does not show this raw HTML: {}{}.",
    ),
    (
        "RAW_HTML_HELP",
        "Use Markdown, or the supported inline tags such as <sup>, <sub>, <mark> and <span style>.",
    ),
    (
        "NOTES_INVALID",
        "The embedded PDF engine does not recognize the pdf-notes value '{}' and puts the notes at the foot of each page.",
    ),
    (
        "FOOTNOTE_MOVED",
        "The page is too small for the start of footnote {} under its call, so the note starts on a later page.",
    ),
    (
        "FOOTNOTE_HELP",
        "Use a larger page, smaller margins or -V pdf-notes=endnotes.",
    ),
    (
        "COUNTER_UNCONVERGED",
        "CSS target-counter page numbers did not stabilize after {} layout passes; some page references may be approximate.",
    ),
    (
        "TABLE_OVERFLOW",
        "Table with {} columns exceeds the available width ({}pt); columns were wrapped or split across horizontal bands.",
    ),
    (
        "TABLE_OVERFLOW_HELP",
        "Use landscape orientation (-V geometry:landscape) or fewer columns for wide tables.",
    ),
    (
        "FONT_BITMAP_ONLY_HELP",
        "Use a TrueType (`glyf`) or OpenType (`CFF`) vector font, or render with an external engine such as `--pdf-engine=lualatex` or `--pdf-engine=weasyprint`.",
    ),
    (
        "FONT_SANDBOX_HELP",
        "With --sandbox, only the font files that the command line names with -V or -M load, for example `-V mainfont=/path/font.ttc`.",
    ),
    (
        "FONT_FILE_HELP",
        "Give the path of a TrueType or OpenType font file or collection (.ttf, .otf, .ttc, .otc). Add `#N` to select face N of a collection.",
    ),
    (
        "FONT_FILE_UNAVAILABLE",
        "The embedded PDF engine cannot load the font file {} ({}). It uses the core fonts.",
    ),
    (
        "FONT_PACK_UNAVAILABLE",
        "The embedded PDF engine cannot load the font pack {} ({}).",
    ),
    (
        "FONT_PACK_HELP",
        "Check the file permissions or reinstall the font pack with `weavon setup --fonts`.",
    ),
    (
        "FONT_NOT_EMBEDDABLE",
        "The font '{}' is bitmap-only (sbix/CBDT/CBLC) without embeddable vector outlines (glyf/CFF) and cannot be embedded in PDF.",
    ),
    (
        "FONT_FAMILY_LIMIT",
        "The embedded PDF engine loads at most {} font-family names in {} bytes. It does not load {}.",
    ),
    (
        "FONT_FAMILY_HELP",
        "Name fewer installed families in the font-family lists of the style sheet.",
    ),
    (
        "FONT_FILE_BITMAP_ONLY",
        "The font file {} is a bitmap-only color/bitmap font (sbix/CBDT/CBLC) without embeddable vector outlines (glyf/CFF) and cannot be embedded in PDF.",
    ),
    (
        "FONT_FILE_BITMAP_HELP",
        "Use a TrueType (`glyf`) or OpenType (`CFF`) vector font for PDF embedding.",
    ),
    (
        "FONT_OUTLINED",
        "The license of the font {} does not permit embedding, so the PDF draws its text as outlines.",
    ),
    (
        "FONT_OUTLINED_HELP",
        "Use a font that permits embedding to make the PDF smaller.",
    ),
    (
        "SHAPER_MISSING",
        "The embedded PDF engine has no complex shaper for {} text. Rendered glyphs appear without reordering or conjuncts.",
    ),
    (
        "SHAPER_HELP",
        "Use an external engine, for example --pdf-engine=lualatex, for this script.",
    ),
    (
        "GLYPH_MISSING",
        "No embedded font has a glyph for {} distinct {} {} ({}{}); missing font: {}. The PDF shows `?`.",
    ),
    (
        "SCRIPT_PACK_HELP",
        "Run `weavon setup --fonts {}`, set `pdf-font` metadata to a local TTF/OTF/TTC, or use `--pdf-engine=lualatex`.",
    ),
    (
        "JAMO_HELP",
        "Modern decomposed Hangul composes automatically to syllables. For standalone or archaic Hangul Jamo, set `pdf-font` metadata to a local TTF/OTF/TTC with jamo glyphs, or use `--pdf-engine=lualatex`.",
    ),
    (
        "SCRIPT_HELP",
        "Set `pdf-font` metadata to a local TTF/OTF/TTC with these characters, or use `--pdf-engine=lualatex`.",
    ),
    (
        "OFFICE_FONT_HELP",
        "Run `weavon setup --fonts office` to use {}, an open font in place of {}.",
    ),
    (
        "ONE_COLUMN_LOST",
        "The Word section has 1 column, and the PDF lays it out in 2.",
    ),
    (
        "COLUMNS_LOST",
        "The Word section has {} columns, and the PDF lays it out in {}.",
    ),
    (
        "FAMILY_LISTS_LIMIT",
        "The document has too many different font-family lists.",
    ),
    (
        "HTML_NESTING",
        "The raw HTML nests deeper than the nesting limit of the document.",
    ),
    (
        "CORE_FONTS_DAMAGED",
        "The core fonts of the embedded PDF engine are damaged.",
    ),
    (
        "TEXT_STYLES_LIMIT",
        "The document has too many different text styles.",
    ),
    ("CSS_RULE_FIRST", "the rule '{} { {} }'"),
    ("CSS_RULE_ONLY", "the rule '{}'"),
    ("CSS_PROPERTY", "the property '{}' in '{} { {}: {} }'"),
    ("CSS_VALUE", "the value '{}' of '{}' in '{} { {}: {} }'"),
    ("CSS_IMPORTANT", "the !important priority"),
    ("CSS_LIMIT", "the CSS after the {} limit"),
    (
        "MATH_ALPHABET_HELP_SUFFIX",
        " `pdf-font` to a local font file that has the mathematical glyphs.",
    ),
    (
        "MATH_ALPHABET_HELP_INSTALL",
        "Run `weavon setup --fonts math`, or set",
    ),
    ("PDF_OUTPUT_EXCEEDS", "The PDF output exceeds {} bytes."),
    (
        "SCENE_MAX_PAGES",
        "The document needs more than {} pages. Increase the limit with -V pdf-max-pages=N (up to {}) or shorten the document.",
    ),
    (
        "SCENE_OUTPUT_LIMIT",
        "The PDF is larger than the output size limit.",
    ),
    (
        "CSS_NAMED_COLORS",
        "black=#000 white=#fff red=#f00 green=#008000 blue=#00f yellow=#ff0 orange=#ffa500 purple=#800080 gray=#808080 grey=#808080 silver=#c0c0c0 maroon=#800000 navy=#000080 teal=#008080 olive=#808000 lime=#0f0 aqua=#0ff cyan=#0ff fuchsia=#f0f magenta=#f0f pink=#ffc0cb brown=#a52a2a",
    ),
    (
        "CSS_BG_IMAGE_FNS",
        "url image-set linear-gradient radial-gradient conic-gradient repeating-linear-gradient repeating-radial-gradient repeating-conic-gradient",
    ),
    (
        "CSS_BG_TOKENS",
        "none no-repeat repeat repeat-x repeat-y space round scroll fixed local border-box padding-box content-box",
    ),
    (
        "CSS_BORDER_STYLES",
        "solid dashed dotted double groove ridge inset outset",
    ),
    (
        "DIV_BOX_ATTRS",
        "color background background-color border border-color border-width border-style border-top border-right border-bottom border-left padding padding-top padding-right padding-bottom padding-left border-radius width gap column-gap row-gap",
    ),
    (
        "CSS_MARGIN_BOXES",
        "@top-left @top-center @top-right @bottom-left @bottom-center @bottom-right @top-left-corner @top-right-corner @bottom-left-corner @bottom-right-corner @left-top @left-middle @left-bottom @right-top @right-middle @right-bottom",
    ),
    (
        "MATH_PLAIN_UNWRAP",
        "text textrm textit textbf textsf texttt mathrm mathit mathbf mathsf mathtt mathcal mathbb mathfrak boldsymbol bm operatorname mbox hbox emph overline underline hat bar vec tilde dot ddot",
    ),
    (
        "MATH_PLAIN_SKIP",
        "left right big Big bigg Bigg bigl bigr Bigl Bigr displaystyle textstyle scriptstyle limits nolimits !",
    ),
    (
        "MATH_PLAIN_SYMBOLS",
        "cdot=\u{B7}\ncdotp=\u{B7}\ntimes=\u{D7}\ndiv=\u{F7}\npm=\u{B1}\nmp=-+\nlt= < \nless= < \ngt= > \ngreater= > \nle= \u{2264} \nleq= \u{2264} \nge= \u{2265} \ngeq= \u{2265} \nne= \u{2260} \nneq= \u{2260} \napprox= \u{2248} \nsim= ~ \nequiv= \u{2261} \nto= \u{2192} \nrightarrow= \u{2192} \nlongrightarrow= \u{2192} \nleftarrow= \u{2190} \ngets= \u{2190} \nlongleftarrow= \u{2190} \nleftrightarrow= \u{2194} \nRightarrow= \u{21D2} \nimplies= \u{21D2} \nLeftarrow= \u{21D0} \nLeftrightarrow= \u{21D4} \niff= \u{21D4} \ninfty=\u{221E}\nsum=\u{2211}\nprod=\u{220F}\nint=\u{222B}\npartial=\u{2202}\nnabla=\u{2207}\nin=\u{2208}\nnotin=\u{2209}\nforall=\u{2200}\nexists=\u{2203}\nemptyset=\u{2205}\nvarnothing=\u{2205}\nldots=\u{2026}\ndots=\u{2026}\ncdots=\u{2026}\ndotsc=\u{2026}\ndotsb=\u{2026}\ncirc=\u{B0}\ndegree=\u{B0}\nprime='\nneg=\u{AC}\nlnot=\u{AC}\nlangle=<\nrangle=>\nvert=|\nlvert=|\nrvert=|\nmid=|\nVert=||\nlVert=||\nrVert=||\nast=*\nstar=*\nland=\u{2227}\nwedge=\u{2227}\nlor=\u{2228}\nvee=\u{2228}\ncap=\u{2229}\ncup=\u{222A}\nmu=\u{B5}",
    ),
    (
        "CSS_PROPS",
        "font-size line-height margin margin-top margin-bottom color font-family font-weight font-style text-align background background-color width height min-width vertical-align border-radius direction page columns column-count column-fill column-rule column-gap row-gap gap grid-gap display flex-direction flex-wrap flex-flow justify-content align-items flex flex-grow flex-shrink flex-basis text-decoration text-decoration-line break-before page-break-before break-inside page-break-inside break-after page-break-after float string-set hyphens -webkit-hyphens hanging-punctuation text-autospace text-spacing-trim line-break word-break writing-mode text-indent text-emphasis -webkit-text-emphasis text-emphasis-style -webkit-text-emphasis-style text-emphasis-color -webkit-text-emphasis-color text-emphasis-position -webkit-text-emphasis-position microtype -weavon-microtype content white-space overflow text-overflow column-width column-span border-collapse order align-self align-content",
    ),
    (
        "CSS_MARGIN_VALIGN",
        "top text-top middle bottom text-bottom baseline",
    ),
    ("CSS_WHITE_SPACE", "normal nowrap pre pre-wrap pre-line"),
    ("CSS_OVERFLOW", "visible hidden scroll auto clip"),
    (
        "CSS_COUNTER_STYLE",
        "decimal upper-roman lower-roman upper-alpha upper-latin lower-alpha lower-latin",
    ),
    (
        "CSS_DISPLAY",
        "flex inline-flex block inline inline-block none",
    ),
    (
        "CSS_BREAK",
        "auto page always left verso right recto avoid avoid-page",
    ),
    ("CSS_BOOL_FLAG", "true yes on 1 auto false no off 0 none"),
    (
        "CSS_HANGING_PUNCT",
        "none false off first last force-end allow-end auto true on",
    ),
    (
        "CSS_FLEX_JUSTIFY",
        "flex-start start left center flex-end end right space-between space-around space-evenly",
    ),
    (
        "CSS_FLEX_ALIGN",
        "stretch flex-start start flex-end end center",
    ),
    (
        "CSS_ALIGN_CONTENT",
        "stretch flex-start start flex-end end center space-between space-around space-evenly",
    ),
    (
        "CSS_GENERIC_FAMILY",
        "serif ui-serif sans-serif sans system-ui ui-sans-serif ui-rounded monospace mono ui-monospace emoji math cursive fantasy fangsong inherit initial unset revert revert-layer",
    ),
    ("CSS_MONO_WORDS", "mono courier consol menlo code"),
    (
        "HTML_TAGS",
        "div p figure figcaption table caption colgroup col thead tbody tfoot tr th td a img br style",
    ),
    (
        "LATEX_CMDS",
        "\\ newline linebreak par newpage clearpage pagebreak cleardoublepage vspace vskip bigskip medskip smallskip noindent indent centering nopagebreak relax vfill raggedright raggedleft maketitle hfill quad qquad enspace , textbf emph textit textsl texttt textmd textup textrm textsf underline mbox bfseries itshape em slshape ttfamily normalfont rmfamily usepackage RequirePackage newcommand renewcommand providecommand DeclareRobustCommand DeclareMathOperator begin % & $ # _ { } LaTeX TeX ldots dots textellipsis textendash textemdash",
    ),
    (
        "OFFICE_SHAPES",
        "aptosdisplay\naptosnarrow calibri carlito candara corbel\naptos\ncambria caladea\nconsolas inconsolata\nverdana\ntahoma\nsegoeui selawik\ncenturygothic\nbookantiqua palatino\ngeorgia gelasio\ntrebuchet\ncomicsans\ngillsans\nnarrow condensed\ncourier mono menlo lucidaconsole",
    ),
    ("SVG_SOLID_PAINT", r#"fill="{}" fill-opacity="{}""#),
    (
        "SVG_IMAGE_CLIP",
        r#"<clipPath id="c"><path d="{}"/></clipPath><g clip-path="url(#c)"><image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" opacity="{}" href="{}"/></g>"#,
    ),
    ("SVG_PATH_PAINT", r#"<path {} d="{}"/>"#),
    (
        "SVG_PATH_OVER",
        r#"<path fill="{}" fill-opacity="{}" d="{}"/>"#,
    ),
    (
        "SVG_STOP",
        r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#,
    ),
    (
        "SVG_RADIAL_GRAD",
        r#"<radialGradient id="p" gradientUnits="userSpaceOnUse" cx="{}" cy="{}" r="{}">{}</radialGradient>"#,
    ),
    (
        "SVG_LINEAR_GRAD",
        r#"<linearGradient id="p" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}">{}</linearGradient>"#,
    ),
    ("SVG_PATTERN_DOT", "M{} {}h{}v{}h-{}z"),
    (
        "SVG_PATTERN",
        r#"<pattern id="p" patternUnits="userSpaceOnUse" width="{}" height="{}"><rect width="{}" height="{}" fill="{}" fill-opacity="{}"/><path fill="{}" fill-opacity="{}" d="{}"/></pattern>"#,
    ),
    (
        "SVG_LINE_GROUP",
        r#"<g transform="translate({} {})" fill="none" stroke="{}" stroke-opacity="{}" stroke-width="{}" stroke-linecap="{}" stroke-linejoin="{}""#,
    ),
    (
        "FOOTNOTE_TALL",
        "A part of footnote {} is taller than the page. Make the note shorter or use -V pdf-notes=endnotes.",
    ),
    (
        "SHEET_TOO_MANY_PAGES",
        "The sheet {} has too many cells on its pages. Set fewer or smaller print areas.",
    ),
    (
        "SHEET_TOO_MANY_PAGE",
        "The sheet {} has too many cells for one page. Set a larger scale for the sheet.",
    ),
    (
        "FONT_SUBSTITUTED",
        "The PDF uses {} in place of the font {}.",
    ),
    (
        "HTML_TABLE_CELLS",
        "The raw HTML tables have more than {} cells.",
    ),
    (
        "HTML_RAW_SIZE",
        "The raw HTML of the document is larger than {} bytes.",
    ),
    (
        "FONT_FILE_NOT_FOUND",
        "the file is not found or not permitted",
    ),
    ("FONT_FILE_TOO_LARGE", "the file is larger than {} bytes"),
    (
        "MATHML_TAGS",
        "annotation mtable mtr mtd mi mn mtext mo mspace math semantics mrow msqrt mroot mstyle mphantom menclose mfrac msub msup msubsup munder mover munderover",
    ),
];

/// Returns the columns of each row of a data file.
fn rows(input: &str) -> impl Iterator<Item = Vec<&str>> {
    let lines = input.lines().filter(|line| !line.starts_with('#'));
    lines.map(|line| line.split('\t').collect())
}

/// Writes the classes of the characters, and returns the text of the scripts
/// without their code points. `ranges` gets the numbers of the tables.
fn pack_classes(out: &Path, ranges: &mut String) -> io::Result<String> {
    let invalid = |row: &[&str]| io::Error::other(format!("Invalid row {row:?}"));
    let mut classes = char_classes::CharClasses::default();
    for row in rows(&fs::read_to_string(CHAR_CLASSES)?) {
        let &[table, class, points] = row.as_slice() else {
            return Err(invalid(&row));
        };
        classes.add(table, class.parse().map_err(io::Error::other)?, points)?;
    }
    // The class of a code point is the row of its script.
    let mut scripts = String::new();
    for (class, row) in (0..).zip(rows(&fs::read_to_string(SCRIPTS)?)) {
        let &[name, fonts, pack, points] = row.as_slice() else {
            return Err(invalid(&row));
        };
        writeln!(scripts, "{name}\t{fonts}\t{pack}").map_err(io::Error::other)?;
        classes.add("SCRIPT_POINTS", class, points)?;
    }
    fs::write(out.join("classes.bin"), classes.pack()?)?;
    let first_pack = classes.tables.len();
    for row in rows(&fs::read_to_string(COVERAGE)?) {
        let &[pack, start, end] = row.as_slice() else {
            return Err(invalid(&row));
        };
        classes.add(&pack.to_uppercase(), 0, &format!("{start}-{end}"))?;
    }
    fs::write(out.join("packs.bin"), classes.pack()?)?;
    for (number, table) in classes.tables.iter().enumerate() {
        writeln!(ranges, "pub(crate) const {table}: u32 = {};", number << 24)
            .map_err(io::Error::other)?;
    }
    writeln!(
        ranges,
        "const FIRST_PACK: u32 = {};\nconst CLASS_MODEL_SIZE: u32 = {};",
        first_pack << 24,
        char_classes::SIZE
    )
    .map_err(io::Error::other)?;
    Ok(scripts)
}

fn pack_cold_tables(out: &Path) -> io::Result<(Vec<u8>, String)> {
    let mut ranges = String::new();
    let scripts = pack_classes(out, &mut ranges)?;
    let mut raw = Vec::new();
    let mut push_slice = |name: &str, bytes: &[u8]| -> io::Result<()> {
        let start = raw.len();
        raw.extend_from_slice(bytes);
        writeln!(
            ranges,
            "pub(crate) const {name}: std::ops::Range<usize> = {start}..{};",
            raw.len()
        )
        .map_err(io::Error::other)
    };
    push_slice("SCRIPTS", scripts.as_bytes())?;
    for &(name, text) in COLD_TEXTS {
        push_slice(name, text.as_bytes())?;
    }
    let mut names = Vec::new();
    for &(_, group) in font_names::LISTS {
        for name in group {
            names.extend_from_slice(name.as_bytes());
            names.push(0);
        }
    }
    push_slice("FONT_NAMES", &names)?;
    let mut start = 0;
    for &(key, group) in font_names::LISTS {
        let end = start + group.len();
        writeln!(
            ranges,
            "pub(crate) const FONT_{key}: FontList = FontList({start}..{end});"
        )
        .map_err(io::Error::other)?;
        start = end;
    }
    Ok((zlib(&raw)?, ranges))
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=data/font_names.rs");
    println!("cargo:rerun-if-changed={PATTERNS}");
    println!("cargo:rerun-if-changed=build/char_classes.rs");
    println!("cargo:rerun-if-changed=build/hyphen.rs");
    println!("cargo:rerun-if-changed=src/hyphen/trie.rs");
    for data in [COVERAGE, SCRIPTS, CHAR_CLASSES] {
        println!("cargo:rerun-if-changed={data}");
    }
    let out =
        PathBuf::from(env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Missing OUT_DIR"))?);
    let (patterns, languages) = hyphen::pack_languages(&fs::read(PATTERNS)?)?;
    fs::write(out.join("patterns.bin"), patterns)?;
    fs::write(out.join("patterns.rs"), languages)?;
    let (data, ranges) = pack_cold_tables(&out)?;
    fs::write(out.join("cold_tables.zlib"), data)?;
    fs::write(out.join("cold_tables.rs"), ranges)
}
