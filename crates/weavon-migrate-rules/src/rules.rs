#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rewrite {
    Rename(&'static str),
    Replace(&'static str),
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
    Lua(&'static str),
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

/// One migration rule shared by inspection and conversion.
#[derive(Debug)]
pub struct Rule {
    /// How the change affects the job.
    pub effect: Effect,
    /// Stable identifier of this rule.
    pub id: Id,
    pub(crate) since: Since,
    pub(crate) matcher: Matcher,
    pub(crate) variants: &'static [Variant],
    /// Advice when no automatic change is available.
    pub hint: &'static str,
}

#[derive(Debug)]
pub(crate) struct Variant {
    pub(crate) key: &'static str,
    pub(crate) action: Disposition,
    pub(crate) removed: Option<&'static str>,
}

impl Rule {
    pub(crate) fn variant(&self, key: &str) -> Option<&Variant> {
        self.variants.iter().find(|v| v.key == key)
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

macro_rules! catalog {
    ($($id:ident, $since:expr, $effect:ident, $matcher:expr, $hint:literal, [$($key:expr => $action:expr $(; $msg:literal)?),+];)+) => {
        /// Stable rule identifiers in catalog order.
        #[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord)]
        #[repr(u8)]
        pub enum Id { $(#[doc=$hint] $id,)+ }
        impl Id {
            /// Look up this identifier in the catalog.
            pub const fn rule(self) -> &'static Rule { &RULES[self as usize] }
            /// Identifier as printed in a report.
            pub const fn name(self) -> &'static str { match self { $(Self::$id => stringify!($id),)+ } }
        }
        /// The ordered catalog of migration rules.
        pub static RULES: [Rule;32] = [$(Rule { id: Id::$id, since: $since, effect:Effect::$effect, matcher: $matcher, hint: $hint,
            variants: &[$(Variant {key:$key, action:$action, removed:catalog!(@msg $($msg)?) }),+] }),+];
    };
    (@msg $msg:literal) => { Some($msg) };
    (@msg) => { None };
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
        "latex-engine" => Edit(Rename("pdf-engine")); "--latex-engine has been removed.  Use --pdf-engine instead.",
        "latex-engine-opt" => Edit(Rename("pdf-engine-opt")); "--latex-engine-opt has been removed.  Use --pdf-engine-opt instead."];
    M04, Before29, Fails, Switch, "Choose +raw_html or +raw_tex for the input format.", ["parse-raw" => Review; "--parse-raw/-R has been removed. Use +raw_html or +raw_tex extension.\n"];
    M05, Before29, Fails, Switch, "Use --top-level-division=chapter.", ["chapters" => Edit(Replace("--top-level-division=chapter")); "--chapters has been removed. Use --top-level-division=chapter instead."];
    M06, Before29, Fails, Switch, "Use --reference-doc, --css or the +old_dashes extension.", [
        "reference-docx" => Edit(Rename("reference-doc")); "--reference-docx has been removed. Use --reference-doc instead.",
        "reference-odt" => Edit(Rename("reference-doc")); "--reference-odt has been removed. Use --reference-doc instead.",
        "epub-stylesheet" => Edit(Rename("css")); "--epub-stylesheet has been removed. Use --css instead.\n",
        "old-dashes" => Review; "--old-dashes has been removed.  Use +old_dashes extension instead."];
    M07, Pandoc(2,11,0), Fails, CiteprocFilter, "Check the filter path and order before using --citeproc.", ["filter" => Edit(Citeproc)];
    M08, Pandoc(2,11,0), OutputDiffers, CitationIntent, "Add --citeproc if this job should process citations.", ["bibliography" => Review];
    M09, Pandoc(2,11,0), Fails, SearchPath, "Check the CSL data directory and paths relative to the defaults file.", ["csl" => Review,"resource-path" => Review,"bibliography" => Review,"template" => Review];
    M10, Pandoc(2,11,0), Review, BibliographyFormat, "Check the bibliography format or convert it to CSL JSON or BibTeX.", ["bibliography" => Review];
    M11, Pandoc(2,10,0), Review, Lua("Table"), "Use head, bodies and foot. Check spans before using a simple table.", ["lua-filter" => Scan];
    M12, Pandoc(2,11,2), OutputDiffers, MarkdownHeadings, "Use --markdown-headings=setext for underlined headings or --shift-heading-level-by for a level change.", ["base-header-level" => Edit(HeadingShift),"to" => Review];
    M13, Pandoc(2,15,0), Fails, Lua("Inline"), "Use pandoc.Quoted, pandoc.Math and named fields.", ["lua-filter" => Scan];
    M14, Pandoc(2,17,0), OutputDiffers, HtmlWrap, "Check HTML line breaks with --wrap=none or --wrap=preserve.", ["to" => Review];
    M15, Pandoc(2,17,0), OutputDiffers, Lua("Doc"), "Rename the Lua filter entry point Doc to Pandoc.", ["lua-filter" => Scan];
    M16, Pandoc(2,19,0), Deprecated, Switch, "Use --embed-resources and --standalone together.", ["self-contained" => Edit(Embed)];
    M17, Pandoc(3,0,0), Fails, Switch, "Use --markdown-headings=atx.", ["atx-headers" => Edit(Replace("--markdown-headings=atx"))];
    M18, Pandoc(3,0,0), Fails, Switch, "Remove --strip-empty-paragraphs. This is the default.", ["strip-empty-paragraphs" => Edit(Remove)];
    M19, Pandoc(3,0,0), Fails, Lua("Null"), "Return an empty list in place of pandoc.Null().", ["lua-filter" => Scan];
    M20, Pandoc(3,0,0), OutputDiffers, FigureOrAlert, "Check Figure handlers and implicit_figures. For GFM before 3.1.10 check -f gfm-alerts.", ["lua-filter" => Scan,"from" => Review];
    M21, Pandoc(3,0,0), Deprecated, Switch, "Use --split-level.", ["epub-chapter-level" => Edit(Rename("split-level"))];
    M22, Pandoc(3,0,0), Deprecated, ClassicWriter, "Define Writer or call pandoc.write_classic inside it.", ["to" => Scan];
    M23, Pandoc(3,0,0), Review, VersionPipeline, "Read only the first line of --version.", ["version" => Review];
    M24, Pandoc(3,1,12), OutputDiffers, FirstHeading, "Check section numbers starting at level two. --number-offset cannot restore 0.1.", ["number-sections" => Review];
    M25, Pandoc(3,2,1), OutputDiffers, Selector, "Check tr:nth-child(odd), thead, figure and HTML4 div.float against rendered output.", ["css" => Review,"template" => Review];
    M26, Pandoc(3,8,0), Deprecated, Switch, "Use --syntax-highlighting with none, a style or idiomatic.", ["no-highlight" => Edit(Replace("--syntax-highlighting=none")),"highlight-style" => Edit(Rename("syntax-highlighting")),"listings" => Edit(Replace("--syntax-highlighting=idiomatic"))];
    M27, Pandoc(3,11,0), OutputDiffers, HtmlMath, "Use --math-method=plain for legacy HTML formulas.", ["to" => PresetDefault(crate::preset::HtmlMathMethod::PlainMath)];
    M28, Pandoc(3,11,0), Deprecated, Switch, "Use --math-method and preserve the URL.", ["mathml" => Edit(Math),"mathjax" => Edit(Math),"katex" => Edit(Math),"webtex" => Edit(Math),"gladtex" => Edit(Math)];
    M29, Pandoc(3,11,0), Review, DefaultsKey, "Use math-method in the defaults file.", ["html-math-method" => Edit(Rename("math-method"))];
    M30, Before29, Fails, Switch, "Review the output format, resource embedding and math method.", [HTML5 => Review,"offline" => Review,"asciimathml" => Review,"jsmath" => Review];
    M31, Pandoc(3,15,0), Fails, DuplicateJsonKey, "Keep each JSON defaults key only once.", ["defaults" => Review];
    M32, Weavon, Review, FilterApi, "Check the filter against API 1.24. Use --legacy-preset=2.19 for API 1.22.2.1.", ["filter" => Scan];
}

pub(crate) fn short(c: char) -> Option<&'static str> {
    Some(match c {
        'S' => "smart",
        'R' => "parse-raw",
        '5' => HTML5,
        'F' => "filter",
        'L' => "lua-filter",
        'N' => "number-sections",
        'f' | 'r' => "from",
        't' | 'w' => "to",
        'v' => "version",
        'C' => "citeproc",
        's' => "standalone",
        'd' => "defaults",
        'o' => "output",
        'V' => "variable",
        'M' => "metadata",
        'c' => "css",
        'H' => "include-in-header",
        'A' => "include-after-body",
        'B' => "include-before-body",
        'D' => "print-default-template",
        'T' => "title-prefix",
        _ => return None,
    })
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
    RULES.iter().find_map(|r| r.variant(key)?.removed)
}
