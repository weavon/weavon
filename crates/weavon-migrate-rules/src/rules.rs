#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rewrite {
    Rename(u8, u8),
    Replace(u8, u8),
    Citeproc,
    HeadingShift,
    Embed,
    Math,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Disposition {
    ProvedRewrite(Rewrite),
    DiagnoseOnly,
    StaticFilterScan,
    PresetDefault(crate::preset::HtmlMathMethod),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Matcher {
    Switch,
    CiteprocFilter,
    CitationIntent,
    SearchPath,
    BibliographyFormat,
    Lua,
    MarkdownHeadings,
    HtmlWrap,
    FigureOrAlert,
    ClassicWriter,
    VersionPipeline,
    FirstHeading,
    Selector,
    HtmlMath,
    DefaultsKey,
    DuplicateJsonKey,
    FilterApi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Since {
    Before29,
    Pandoc(u8, u8, u8),
    Weavon,
}

pub(crate) const G_MATH: u8 = 0;
pub(crate) const G_CITATIONS: u8 = 1;
pub(crate) const G_CITE_FILTERS: u8 = 2;
pub(crate) const G_STANDALONE: u8 = 3;
pub(crate) const G_HIGHLIGHT: u8 = 4;
pub(crate) const G_HEADINGS: u8 = 5;
pub(crate) const G_DIVISION: u8 = 6;
pub(crate) const G_SPLIT: u8 = 7;
pub(crate) const G_SHIFT: u8 = 8;
pub(crate) const G_ENGINE: u8 = 9;
pub(crate) const G_REFERENCE: u8 = 10;

pub(crate) const CHK_ANY: u8 = 0;
pub(crate) const CHK_PDF_ENGINE: u8 = 1;
pub(crate) const CHK_REFERENCE: u8 = 2;
pub(crate) const CHK_HIGHLIGHT: u8 = 3;
pub(crate) const CHK_SPLIT: u8 = 4;
pub(crate) const CHK_MATH: u8 = 5;

const NONE: u8 = u8::MAX;

const POOL: &str = concat!(
    "Check the reader and writer before enabling +smart.\0",
    "Check the resulting document before dropping --normalize.\0",
    "Keep the engine and its options with --pdf-engine and --pdf-engine-opt.\0",
    "Choose +raw_html or +raw_tex for the input format.\0",
    "Use --top-level-division=chapter.\0",
    "Use --reference-doc, --css or the +old_dashes extension.\0",
    "Check the filter path and order before using --citeproc.\0",
    "Add --citeproc if this job should process citations.\0",
    "Check the CSL data directory and paths relative to the defaults file.\0",
    "Check the bibliography format or convert it to CSL JSON or BibTeX.\0",
    "Use head, bodies and foot. Check spans before using a simple table.\0",
    "Use --markdown-headings=setext for underlined headings or --shift-heading-level-by for a level change.\0",
    "Use pandoc.Quoted, pandoc.Math and named fields.\0",
    "Check HTML line breaks with --wrap=none or --wrap=preserve.\0",
    "Rename the Lua filter entry point Doc to Pandoc.\0",
    "Use --embed-resources and --standalone together.\0",
    "Use --markdown-headings=atx.\0",
    "Remove --strip-empty-paragraphs. This is the default.\0",
    "Return an empty list in place of pandoc.Null().\0",
    "Check Figure handlers and implicit_figures. For GFM before 3.1.10 check -f gfm-alerts.\0",
    "Use --split-level.\0",
    "Define Writer or call pandoc.write_classic inside it.\0",
    "Read only the first line of --version.\0",
    "Check section numbers starting at level two. --number-offset cannot restore 0.1.\0",
    "Check tr:nth-child(odd), thead, figure and HTML4 div.float against rendered output.\0",
    "Use --syntax-highlighting with none, a style or idiomatic.\0",
    "Use --math-method=plain for legacy HTML formulas.\0",
    "Use --math-method and preserve the URL.\0",
    "Use math-method in the defaults file.\0",
    "Review the output format, resource embedding and math method.\0",
    "Keep each JSON defaults key only once.\0",
    "Check the filter against API 1.24. Use --legacy-preset=2.19 for API 1.22.2.1.\0",
    "--smart/-S has been removed.  Use +smart or -smart extension instead.\nFor example: pandoc -f markdown+smart -t markdown-smart.\0",
    "--normalize has been removed.  Normalization is now automatic.\0",
    "--latex-engine has been removed.  Use --pdf-engine instead.\0",
    "--latex-engine-opt has been removed.  Use --pdf-engine-opt instead.\0",
    "--parse-raw/-R has been removed. Use +raw_html or +raw_tex extension.\n\0",
    "--chapters has been removed. Use --top-level-division=chapter instead.\0",
    "--reference-docx has been removed. Use --reference-doc instead.\0",
    "--reference-odt has been removed. Use --reference-doc instead.\0",
    "--epub-stylesheet has been removed. Use --css instead.\n\0",
    "--old-dashes has been removed.  Use +old_dashes extension instead.\0",
    "smart\0",
    "normalize\0",
    "latex-engine\0",
    "pdf-engine\0",
    "latex-engine-opt\0",
    "pdf-engine-opt\0",
    "parse-raw\0",
    "chapters\0",
    "--top-level-division=chapter\0",
    "reference-docx\0",
    "reference-doc\0",
    "reference-odt\0",
    "epub-stylesheet\0",
    "css\0",
    "old-dashes\0",
    "filter\0",
    "bibliography\0",
    "csl\0",
    "resource-path\0",
    "template\0",
    "lua-filter\0",
    "base-header-level\0",
    "to\0",
    "self-contained\0",
    "atx-headers\0",
    "--markdown-headings=atx\0",
    "strip-empty-paragraphs\0",
    "from\0",
    "epub-chapter-level\0",
    "split-level\0",
    "version\0",
    "number-sections\0",
    "no-highlight\0",
    "--syntax-highlighting=none\0",
    "highlight-style\0",
    "syntax-highlighting\0",
    "listings\0",
    "--syntax-highlighting=idiomatic\0",
    "mathml\0",
    "mathjax\0",
    "katex\0",
    "webtex\0",
    "gladtex\0",
    "html-math-method\0",
    "math-method\0",
    "html5\0",
    "offline\0",
    "asciimathml\0",
    "jsmath\0",
    "defaults\0",
    "citeproc\0",
    "standalone\0",
    "output\0",
    "variable\0",
    "metadata\0",
    "include-in-header\0",
    "include-after-body\0",
    "include-before-body\0",
    "print-default-template\0",
    "title-prefix\0",
    "preserve-tabs\0",
    "incremental\0",
    "help\0",
    "natbib\0",
    "biblatex\0",
    "embed-resources\0",
    "markdown-headings\0",
    "top-level-division\0",
    "shift-heading-level-by\0",
    "from\nto\nfilter\nlua-filter\nbibliography\ncsl\ndefaults\ncss\noutput\nmath-method\nlegacy-preset\ncompat\nfilter-api\npdf-engine\npdf-engine-opt\nlatex-engine\nlatex-engine-opt\ntop-level-division\nreference-doc\nreference-docx\nreference-odt\nepub-stylesheet\nepub-chapter-level\nsplit-level\nwrap\nbase-header-level\nshift-heading-level-by\nmarkdown-headings\nhighlight-style\nsyntax-highlighting\nresource-path\ntemplate\nmetadata\nmetadata-file\nvariable\ninclude-in-header\ninclude-before-body\ninclude-after-body\nprint-default-template\ntitle-prefix\ndata-dir\nextract-media\nnumber-offset\nrequest-header\ntoc-depth\ncolumns\nlog\nhighlighting\nid-prefix\nabbreviations\nsyntax-definition\0",
    "input-files\ninput-file\noutput-file\nlog-file\nidentifier-prefix\nsyntax-definitions\nrequest-headers\npdf-engine-opts\ncitation-abbreviations\ndefault-image-extension\nemail-obfuscation\nhtml-q-tags\nchunk-template\nmetadata\nmetadata-files\nvariables\ntoc\ntable-of-contents\nstandalone\nembed-resources\nciteproc\nsection-divs\nascii\nstrip-comments\nfail-if-warnings\nsandbox\nverbosity\neol\ndpi\ntab-stop\nfile-scope\ntrack-changes\nreference-links\nreference-location\nlist-tables\nslide-level\ncite-method\nnatbib\nbiblatex\nipynb-output\0",
    "filter\nbibliography\nresource-path\nlua-filter\ndefaults\nlatex-engine-opt\npdf-engine-opt\0",
    "run\nscript\nbefore_script\nafter_script\ncommand\ncommands\ncmds\0",
    "null\ntrue\nfalse\nyes\nno\non\noff\ny\nn\0",
    "mods\nris\nmedline\nmed\nnbib\nisi\nenw\nendnote\ncopac\0",
    "pdflatex\nlualatex\nxelatex\ntectonic\nlatexmk\0",
    "if\nthen\nelse\nelif\nwhile\nuntil\ndo\n{\n!\nnohup\nrun:\nscript:\n-\0",
    "env\ncommand\nexec\ntime\nnice\nsudo\nxargs\ntimeout\0",
    "env:-u:-C:-S:--unset:--chdir:--split-string\nnice:-n:--adjustment\ntimeout:-k:-s:--kill-after:--signal\nsudo:-u:-g:-C:-D:-h:-p:-r:-t:-T:-U:--user:--group:--chdir\nxargs:-a:-d:-E:-I:-L:-l:-n:-P:-s:--arg-file:--delimiter:--eof:--replace:--max-lines:--max-args:--max-procs:--max-chars\0",
    "sh\nbash\nzsh\ndash\nksh\neval\ndocker\npodman\nalias\nssh\0",
    "pandoc\npandoc.exe\n$(PANDOC)\n${PANDOC}\n$PANDOC\0",
    "Table\nHeader\nAttr\nc\nFigure\nImage\npandoc-api-version\npandoc-citeproc\npandocfilters\npanflute\0",
    "import\nfrom\nrequire\nrun(\ncall(\nPopen(\nexec\nsystem\nspawn\n[\0",
    "pandoc.DoubleQuoted(\npandoc.InlineMath(\nel.c[\nel[1]\ninline[1]\0",
    "pandoc-api-version\nPANDOC_API_VERSION\napi_version\0",
);

pub(crate) const LIST_TAKES_VALUE: u8 = 111;
pub(crate) const LIST_DEFAULTS_KEYS: u8 = 112;
pub(crate) const LIST_DEFAULTS_LISTS: u8 = 113;
pub(crate) const LIST_YAML_SCRIPTS: u8 = 114;
pub(crate) const LIST_YAML_KW: u8 = 115;
pub(crate) const LIST_BIB_EXTS: u8 = 116;
pub(crate) const LIST_PDF_ENGINES: u8 = 117;
pub(crate) const LIST_SHELL_KW: u8 = 118;
pub(crate) const LIST_SHELL_WRAPPERS: u8 = 119;
pub(crate) const LIST_SHELL_WRAPPER_ARGS: u8 = 120;
pub(crate) const LIST_SHELL_NAMES: u8 = 121;
pub(crate) const LIST_PANDOC_NAMES: u8 = 122;
pub(crate) const LIST_MASK_LITERALS: u8 = 123;
pub(crate) const LIST_EXT_IMPORT: u8 = 124;
pub(crate) const LIST_LUA_INLINES: u8 = 125;
pub(crate) const LIST_API_KEYS: u8 = 126;

const fn count_nul(bytes: &[u8]) -> usize {
    let mut i = 0;
    let mut count = 0;
    while i < bytes.len() {
        if bytes[i] == 0 {
            count += 1;
        }
        i += 1;
    }
    count
}

const POOL_COUNT: usize = count_nul(POOL.as_bytes());

const fn build_offsets<const N: usize>(bytes: &[u8]) -> [u16; N] {
    let mut out = [0u16; N];
    let mut idx = 1;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0 {
            out[idx] = (i + 1) as u16;
            idx += 1;
        }
        i += 1;
    }
    out
}

const POOL_OFFSETS: [u16; POOL_COUNT + 1] = build_offsets(POOL.as_bytes());

pub(crate) const fn intern(target: &str) -> u8 {
    let want = target.as_bytes();
    let pool = POOL.as_bytes();
    let mut idx = 0;
    while idx < POOL_COUNT {
        let start = POOL_OFFSETS[idx] as usize;
        let end = POOL_OFFSETS[idx + 1] as usize - 1;
        if end - start == want.len() {
            let mut k = 0;
            let mut eq = true;
            while k < want.len() {
                if pool[start + k] != want[k] {
                    eq = false;
                    break;
                }
                k += 1;
            }
            if eq {
                assert!(idx < NONE as usize);
                return idx as u8;
            }
        }
        idx += 1;
    }
    assert!(idx < POOL_COUNT, "missing string in rules POOL");
    NONE
}

#[cfg(any(not(feature = "cold-tables"), test))]
fn inline_pool_str(id: u8) -> &'static str {
    let i = usize::from(id);
    let start = usize::from(POOL_OFFSETS[i]);
    let end = usize::from(POOL_OFFSETS[i + 1]) - 1;
    &POOL[start..end]
}

#[inline(never)]
pub(crate) fn pool_str(id: u8) -> &'static str {
    #[cfg(feature = "cold-tables")]
    {
        weavon_data::cold::get(weavon_data::cold::MIGRATE_RULES)
            .split('\x0c')
            .nth(usize::from(id))
            .unwrap_or_default()
    }
    #[cfg(not(feature = "cold-tables"))]
    {
        inline_pool_str(id)
    }
}

/// One migration rule shared by inspection and conversion.
#[derive(Debug)]
pub struct Rule {
    /// How the change affects the job.
    pub effect: Effect,
    /// Stable identifier of this rule.
    pub id: Id,
    pub(crate) since: Since,
    pub(crate) matcher: Matcher,
    first_variant: u8,
    variant_count: u8,
    hint: u8,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Variant {
    key: u8,
    pub(crate) action: Disposition,
    removed: u8,
}

impl Variant {
    pub(crate) fn key(self) -> &'static str {
        pool_str(self.key)
    }

    pub(crate) fn removed(self) -> Option<&'static str> {
        (self.removed != NONE).then(|| pool_str(self.removed))
    }
}

impl Rule {
    /// Advice when no automatic change is available.
    pub fn hint(&self) -> &'static str {
        pool_str(self.hint)
    }

    pub(crate) fn variant(&self, key: &str) -> Option<Variant> {
        let start = usize::from(self.first_variant);
        let end = start + usize::from(self.variant_count);
        VARIANTS[start..end]
            .iter()
            .copied()
            .find(|v| v.key() == key)
    }
}

/// How the job behaves under the current version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// The job can no longer run as written.
    Fails,
    /// The option still works but has a replacement.
    Deprecated,
    /// The output can change without an error.
    OutputDiffers,
    /// The decision depends on the original job.
    Review,
}

impl Effect {
    /// Stable spelling for a JSON report.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Fails => "fails",
            Self::Deprecated => "deprecated",
            Self::OutputDiffers => "output_differs",
            Self::Review => "review",
        }
    }
}

const ID_NAMES: &str = "M01M02M03M04M05M06M07M08M09M10M11M12M13M14M15M16M17M18M19M20M21M22M23M24M25M26M27M28M29M30M31M32";

macro_rules! catalog {
    ($($id:ident, $since:expr, $effect:ident, $matcher:expr, $hint:literal, [$($key:expr => $action:expr $(; $msg:literal)?),+];)+) => {
        /// Stable rule identifiers in catalog order.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum Id { $(#[doc = $hint] $id,)+ }
        impl Id {
            /// Look up this identifier in the catalog.
            pub const fn rule(self) -> &'static Rule { &RULES[self as usize] }
            /// Identifier as printed in a report.
            pub fn name(self) -> &'static str {
                let start = (self as usize) * 3;
                &ID_NAMES[start..start + 3]
            }
        }
        const VARIANT_COUNTS: [u8; 32] = [$(catalog!(@count $($key),+)),+];
        const VARIANT_STARTS: [u8; 32] = {
            let mut starts = [0u8; 32];
            let mut acc = 0usize;
            let mut i = 0;
            while i < 32 {
                starts[i] = acc as u8;
                acc += VARIANT_COUNTS[i] as usize;
                i += 1;
            }
            starts
        };
        static VARIANTS: &[Variant] = &[$(
            $(Variant {
                key: intern($key),
                action: $action,
                removed: catalog!(@msg $($msg)?),
            },)+
        )+];
        /// The ordered catalog of migration rules.
        pub static RULES: [Rule; 32] = [$(Rule {
            id: Id::$id,
            since: $since,
            effect: Effect::$effect,
            matcher: $matcher,
            first_variant: VARIANT_STARTS[Id::$id as usize],
            variant_count: VARIANT_COUNTS[Id::$id as usize],
            hint: intern($hint),
        }),+];
    };
    (@msg $msg:literal) => { intern($msg) };
    (@msg) => { NONE };
    (@count $($k:expr),+) => { [$( { let _ = $k; 1u8 } ),+].len() as u8 };
}

use Disposition::{
    DiagnoseOnly as Review, PresetDefault, ProvedRewrite as Edit, StaticFilterScan as Scan,
};
use Matcher::*;
use Rewrite::*;
use Since::*;

pub(crate) const HTML5: &str = "html5";

catalog! {
    M01, Before29, Fails, Switch, "Check the reader and writer before enabling +smart.", ["smart" => Review; "--smart/-S has been removed.  Use +smart or -smart extension instead.\nFor example: pandoc -f markdown+smart -t markdown-smart."];
    M02, Before29, Fails, Switch, "Check the resulting document before dropping --normalize.", ["normalize" => Review; "--normalize has been removed.  Normalization is now automatic."];
    M03, Before29, Fails, Switch, "Keep the engine and its options with --pdf-engine and --pdf-engine-opt.", [
        "latex-engine" => Edit(Rename(intern("pdf-engine"), CHK_PDF_ENGINE)); "--latex-engine has been removed.  Use --pdf-engine instead.",
        "latex-engine-opt" => Edit(Rename(intern("pdf-engine-opt"), CHK_ANY)); "--latex-engine-opt has been removed.  Use --pdf-engine-opt instead."];
    M04, Before29, Fails, Switch, "Choose +raw_html or +raw_tex for the input format.", ["parse-raw" => Review; "--parse-raw/-R has been removed. Use +raw_html or +raw_tex extension.\n"];
    M05, Before29, Fails, Switch, "Use --top-level-division=chapter.", ["chapters" => Edit(Replace(intern("--top-level-division=chapter"), G_DIVISION)); "--chapters has been removed. Use --top-level-division=chapter instead."];
    M06, Before29, Fails, Switch, "Use --reference-doc, --css or the +old_dashes extension.", [
        "reference-docx" => Edit(Rename(intern("reference-doc"), CHK_REFERENCE)); "--reference-docx has been removed. Use --reference-doc instead.",
        "reference-odt" => Edit(Rename(intern("reference-doc"), CHK_REFERENCE)); "--reference-odt has been removed. Use --reference-doc instead.",
        "epub-stylesheet" => Edit(Rename(intern("css"), CHK_ANY)); "--epub-stylesheet has been removed. Use --css instead.\n",
        "old-dashes" => Review; "--old-dashes has been removed.  Use +old_dashes extension instead."];
    M07, Pandoc(2,11,0), Fails, CiteprocFilter, "Check the filter path and order before using --citeproc.", ["filter" => Edit(Citeproc)];
    M08, Pandoc(2,11,0), OutputDiffers, CitationIntent, "Add --citeproc if this job should process citations.", ["bibliography" => Review];
    M09, Pandoc(2,11,0), Fails, SearchPath, "Check the CSL data directory and paths relative to the defaults file.", ["csl" => Review,"resource-path" => Review,"bibliography" => Review,"template" => Review];
    M10, Pandoc(2,11,0), Review, BibliographyFormat, "Check the bibliography format or convert it to CSL JSON or BibTeX.", ["bibliography" => Review];
    M11, Pandoc(2,10,0), Review, Lua, "Use head, bodies and foot. Check spans before using a simple table.", ["lua-filter" => Scan];
    M12, Pandoc(2,11,2), OutputDiffers, MarkdownHeadings, "Use --markdown-headings=setext for underlined headings or --shift-heading-level-by for a level change.", ["base-header-level" => Edit(HeadingShift),"to" => Review];
    M13, Pandoc(2,15,0), Fails, Lua, "Use pandoc.Quoted, pandoc.Math and named fields.", ["lua-filter" => Scan];
    M14, Pandoc(2,17,0), OutputDiffers, HtmlWrap, "Check HTML line breaks with --wrap=none or --wrap=preserve.", ["to" => Review];
    M15, Pandoc(2,17,0), OutputDiffers, Lua, "Rename the Lua filter entry point Doc to Pandoc.", ["lua-filter" => Scan];
    M16, Pandoc(2,19,0), Deprecated, Switch, "Use --embed-resources and --standalone together.", ["self-contained" => Edit(Embed)];
    M17, Pandoc(3,0,0), Fails, Switch, "Use --markdown-headings=atx.", ["atx-headers" => Edit(Replace(intern("--markdown-headings=atx"), G_HEADINGS))];
    M18, Pandoc(3,0,0), Fails, Switch, "Remove --strip-empty-paragraphs. This is the default.", ["strip-empty-paragraphs" => Edit(Remove)];
    M19, Pandoc(3,0,0), Fails, Lua, "Return an empty list in place of pandoc.Null().", ["lua-filter" => Scan];
    M20, Pandoc(3,0,0), OutputDiffers, FigureOrAlert, "Check Figure handlers and implicit_figures. For GFM before 3.1.10 check -f gfm-alerts.", ["lua-filter" => Scan,"from" => Review];
    M21, Pandoc(3,0,0), Deprecated, Switch, "Use --split-level.", ["epub-chapter-level" => Edit(Rename(intern("split-level"), CHK_SPLIT))];
    M22, Pandoc(3,0,0), Deprecated, ClassicWriter, "Define Writer or call pandoc.write_classic inside it.", ["to" => Scan];
    M23, Pandoc(3,0,0), Review, VersionPipeline, "Read only the first line of --version.", ["version" => Review];
    M24, Pandoc(3,1,12), OutputDiffers, FirstHeading, "Check section numbers starting at level two. --number-offset cannot restore 0.1.", ["number-sections" => Review];
    M25, Pandoc(3,2,1), OutputDiffers, Selector, "Check tr:nth-child(odd), thead, figure and HTML4 div.float against rendered output.", ["css" => Review,"template" => Review];
    M26, Pandoc(3,8,0), Deprecated, Switch, "Use --syntax-highlighting with none, a style or idiomatic.", ["no-highlight" => Edit(Replace(intern("--syntax-highlighting=none"), G_HIGHLIGHT)),"highlight-style" => Edit(Rename(intern("syntax-highlighting"), CHK_HIGHLIGHT)),"listings" => Edit(Replace(intern("--syntax-highlighting=idiomatic"), G_HIGHLIGHT))];
    M27, Pandoc(3,11,0), OutputDiffers, HtmlMath, "Use --math-method=plain for legacy HTML formulas.", ["to" => PresetDefault(crate::preset::HtmlMathMethod::PlainMath)];
    M28, Pandoc(3,11,0), Deprecated, Switch, "Use --math-method and preserve the URL.", ["mathml" => Edit(Math),"mathjax" => Edit(Math),"katex" => Edit(Math),"webtex" => Edit(Math),"gladtex" => Edit(Math)];
    M29, Pandoc(3,11,0), Review, DefaultsKey, "Use math-method in the defaults file.", ["html-math-method" => Edit(Rename(intern("math-method"), CHK_MATH))];
    M30, Before29, Fails, Switch, "Review the output format, resource embedding and math method.", [HTML5 => Review,"offline" => Review,"asciimathml" => Review,"jsmath" => Review];
    M31, Pandoc(3,15,0), Fails, DuplicateJsonKey, "Keep each JSON defaults key only once.", ["defaults" => Review];
    M32, Weavon, Review, FilterApi, "Check the filter against API 1.24. Use --legacy-preset=2.19 for API 1.22.2.1.", ["filter" => Scan];
}

const SHORTS: &[(u8, u8)] = &[
    (b'S', intern("smart")),
    (b'R', intern("parse-raw")),
    (b'5', intern(HTML5)),
    (b'F', intern("filter")),
    (b'L', intern("lua-filter")),
    (b'N', intern("number-sections")),
    (b'f', intern("from")),
    (b'r', intern("from")),
    (b't', intern("to")),
    (b'w', intern("to")),
    (b'v', intern("version")),
    (b'C', intern("citeproc")),
    (b's', intern("standalone")),
    (b'd', intern("defaults")),
    (b'o', intern("output")),
    (b'V', intern("variable")),
    (b'M', intern("metadata")),
    (b'c', intern("css")),
    (b'H', intern("include-in-header")),
    (b'A', intern("include-after-body")),
    (b'B', intern("include-before-body")),
    (b'D', intern("print-default-template")),
    (b'T', intern("title-prefix")),
    (b'p', intern("preserve-tabs")),
    (b'i', intern("incremental")),
    (b'h', intern("help")),
];

pub(crate) fn short(c: char) -> Option<&'static str> {
    let b = u8::try_from(c).ok()?;
    SHORTS
        .iter()
        .find_map(|&(ch, id)| (ch == b).then(|| pool_str(id)))
}

/// Exact Pandoc diagnostic for a removed spelling, including an attached value.
pub fn removed_option_hint(option: &str) -> Option<&'static str> {
    let name = option.split_once('=').map_or(option, |p| p.0);
    let key = if let Some(k) = name.strip_prefix("--") {
        k
    } else if name.len() == 2 && name.starts_with('-') {
        short(name.chars().nth(1)?)?
    } else {
        return None;
    };
    RULES.iter().find_map(|r| r.variant(key)?.removed())
}

#[cfg(all(test, feature = "cold-tables"))]
#[test]
fn cold_table_matches_inline_pool() {
    assert_eq!(POOL_COUNT, usize::from(LIST_API_KEYS) + 1);
    for id in 0..POOL_COUNT {
        assert_eq!(pool_str(id as u8), inline_pool_str(id as u8), "slot {id}");
    }
}
