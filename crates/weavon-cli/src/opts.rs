//! The option table and the parser of the command-line arguments.
//!
//! The parser follows the rules of the GNU-style `getopt` that Pandoc uses:
//! options and input files can mix, `--` ends the options, a long option can
//! be abbreviated to a unique prefix, and short options can form a cluster.

use crate::lists::CollectVec as _;
use weavon::ast::slicing::SliceExt as _;

mod os_args;
pub(crate) use os_args::os_arguments;

/// The argument of an option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arg {
    /// The option takes no argument.
    None,
    /// The option needs an argument. The text names it in the help.
    Required(&'static str),
    /// The option can have an argument after `=`. The text names it in the help.
    Optional(&'static str),
}

#[derive(Debug, Clone, Copy)]
struct Name(u16);

impl Name {
    const fn new(start: u16, end: u16) -> Self {
        assert!(start < 2048 && end - start < 32 && end as usize <= OPTION_NAMES.len());
        Self(start << 5 | (end - start))
    }

    fn text(self) -> &'static str {
        let start = self.0 >> 5;
        opt_text((start, start + (self.0 & 31)))
    }
}

/// Each conversion reads these names, so they are not in the compressed cold tables.
static OPTION_NAMES: &str = include_str!("opts/names.txt");

fn opt_text((start, end): (u16, u16)) -> &'static str {
    OPTION_NAMES
        .get(usize::from(start)..usize::from(end))
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArgKind {
    None,
    Required,
    Optional,
}

/// One row of the option table (zero pointers in `__DATA_CONST`).
#[derive(Debug, Clone, Copy)]
pub struct OptDef {
    /// The option.
    pub id: Opt,
    short: Name,
    long1: Name,
    long2: Name,
    arg_kind: ArgKind,
    arg_name: (u16, u16),
}

impl OptDef {
    /// Returns the short option characters, one character each.
    pub fn short(&self) -> &'static str {
        self.short.text()
    }

    /// Returns the long names without the leading `--`.
    pub fn long_names(&self) -> impl Iterator<Item = &'static str> {
        let first = self.long1.text();
        let second = (self.long2.0 != 0).then(|| self.long2.text());
        std::iter::once(first).chain(second)
    }

    /// Returns the primary long name without the leading `--`.
    pub fn first_long(&self) -> &'static str {
        self.long1.text()
    }

    /// Returns the argument specification of the option.
    pub fn arg(&self) -> Arg {
        match self.arg_kind {
            ArgKind::None => Arg::None,
            ArgKind::Required => Arg::Required(opt_text(self.arg_name)),
            ArgKind::Optional => Arg::Optional(opt_text(self.arg_name)),
        }
    }
}

const fn def(
    id: Opt,
    short: (u16, u16),
    long1: (u16, u16),
    long2: (u16, u16),
    arg_kind: ArgKind,
    arg_name: (u16, u16),
) -> OptDef {
    OptDef {
        id,
        short: Name::new(short.0, short.1),
        long1: Name::new(long1.0, long1.1),
        long2: Name::new(long2.0, long2.1),
        arg_kind,
        arg_name,
    }
}

/// The options in the order of `pandoc --help`.
#[rustfmt::skip]
pub const OPTIONS: &[OptDef] = &[
    def(Opt::From, (1574, 1576), (1574, 1578), (1582, 1586), ArgKind::Required, (1508, 1514)),
    def(Opt::To, (1614, 1616), (437, 439), (1569, 1574), ArgKind::Required, (1508, 1514)),
    def(Opt::Output, (1, 2), (402, 408), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::DataDir, (0, 0), (1413, 1421), (0, 0), ArgKind::Required, (1352, 1361)),
    def(Opt::Metadata, (1065, 1066), (947, 955), (0, 0), ArgKind::Required, (1131, 1142)),
    def(Opt::MetadataFile, (0, 0), (968, 981), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::Defaults, (5, 6), (1421, 1429), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::FileScope, (0, 0), (1302, 1312), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Sandbox, (0, 0), (1487, 1494), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Standalone, (24, 25), (1332, 1342), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Template, (0, 0), (223, 231), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::Variable, (1136, 1137), (1046, 1054), (0, 0), ArgKind::Required, (1131, 1142)),
    def(Opt::VariableJson, (0, 0), (1046, 1059), (0, 0), ArgKind::Required, (1252, 1262)),
    def(Opt::Wrap, (0, 0), (1586, 1590), (0, 0), ArgKind::Required, (435, 453)),
    def(Opt::Ascii, (0, 0), (1549, 1554), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Toc, (0, 0), (1388, 1391), (662, 679), ArgKind::Optional, (1342, 1352)),
    def(Opt::TocDepth, (0, 0), (1388, 1397), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::Lof, (0, 0), (1605, 1608), (786, 801), ArgKind::Optional, (1342, 1352)),
    def(Opt::Lot, (0, 0), (1611, 1614), (859, 873), ArgKind::Optional, (1342, 1352)),
    def(Opt::NumberSections, (1260, 1261), (801, 816), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::NumberOffset, (0, 0), (981, 994), (0, 0), ArgKind::Required, (1452, 1459)),
    def(Opt::TopLevelDivision, (0, 0), (525, 543), (0, 0), ArgKind::Required, (358, 378)),
    def(Opt::ExtractMedia, (0, 0), (955, 968), (0, 0), ArgKind::Required, (1059, 1063)),
    def(Opt::ResourcePath, (0, 0), (1020, 1033), (0, 0), ArgKind::Required, (1282, 1292)),
    def(Opt::IncludeInHeader, (1062, 1063), (611, 628), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::IncludeBeforeBody, (1455, 1456), (378, 397), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::IncludeAfterBody, (1060, 1061), (471, 489), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::NoHighlight, (0, 0), (1095, 1107), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::HighlightStyle, (0, 0), (301, 316), (0, 0), ArgKind::Required, (1292, 1302)),
    def(Opt::SyntaxDefinition, (0, 0), (645, 662), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::SyntaxHighlighting, (0, 0), (416, 435), (0, 0), ArgKind::Required, (0, 46)),
    def(Opt::Dpi, (0, 0), (1599, 1602), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::Eol, (0, 0), (1602, 1605), (0, 0), ArgKind::Required, (845, 859)),
    def(Opt::Columns, (0, 0), (1466, 1473), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::PreserveTabs, (41, 42), (994, 1007), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::TabStop, (0, 0), (1437, 1445), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::PdfEngine, (0, 0), (873, 883), (0, 0), ArgKind::Required, (1459, 1466)),
    def(Opt::PdfEngineOpt, (0, 0), (873, 887), (0, 0), ArgKind::Required, (1520, 1526)),
    def(Opt::ReferenceDoc, (0, 0), (1007, 1020), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::SelfContained, (0, 0), (901, 915), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::EmbedResources, (0, 0), (726, 741), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::LinkImages, (0, 0), (1186, 1197), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::RequestHeader, (0, 0), (887, 901), (0, 0), ArgKind::Required, (1262, 1272)),
    def(Opt::NoCheckCertificate, (0, 0), (338, 358), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Abbreviations, (0, 0), (196, 209), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::TypstInput, (0, 0), (1241, 1252), (0, 0), ArgKind::Required, (1361, 1370)),
    def(Opt::IndentedCodeClasses, (0, 0), (275, 296), (0, 0), ArgKind::Required, (1520, 1526)),
    def(Opt::DefaultImageExtension, (0, 0), (96, 119), (0, 0), ArgKind::Required, (110, 119)),
    def(Opt::Filter, (1298, 1299), (1316, 1322), (0, 0), ArgKind::Required, (1459, 1466)),
    def(Opt::LuaFilter, (1067, 1068), (1312, 1322), (0, 0), ArgKind::Required, (1272, 1282)),
    def(Opt::ShiftHeadingLevelBy, (0, 0), (231, 253), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::BaseHeaderLevel, (0, 0), (560, 577), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::TrackChanges, (0, 0), (1033, 1046), (0, 0), ArgKind::Required, (543, 560)),
    def(Opt::StripComments, (0, 0), (915, 929), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::ReferenceLinks, (0, 0), (816, 831), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::ReferenceLocation, (0, 0), (507, 525), (0, 0), ArgKind::Required, (165, 187)),
    def(Opt::FigureCaptionPosition, (0, 0), (119, 142), (0, 0), ArgKind::Required, (1142, 1153)),
    def(Opt::TableCaptionPosition, (0, 0), (253, 275), (0, 0), ArgKind::Required, (1142, 1153)),
    def(Opt::MarkdownHeadings, (0, 0), (628, 645), (0, 0), ArgKind::Required, (1322, 1332)),
    def(Opt::ListTables, (0, 0), (1197, 1208), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Listings, (0, 0), (1429, 1437), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Incremental, (13, 14), (1175, 1186), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::SlideLevel, (0, 0), (1219, 1230), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::SectionDivs, (0, 0), (1107, 1119), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::HtmlQTags, (0, 0), (1153, 1164), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::EmailObfuscation, (0, 0), (577, 594), (0, 0), ArgKind::Required, (46, 72)),
    def(Opt::IdPrefix, (0, 0), (1379, 1388), (0, 0), ArgKind::Required, (1520, 1526)),
    def(Opt::TitlePrefix, (1061, 1062), (1119, 1131), (0, 0), ArgKind::Required, (1520, 1526)),
    def(Opt::Css, (21, 22), (1596, 1599), (0, 0), ArgKind::Required, (1590, 1593)),
    def(Opt::EpubSubdirectory, (0, 0), (594, 611), (0, 0), ArgKind::Required, (1445, 1452)),
    def(Opt::EpubCoverImage, (0, 0), (679, 695), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::EpubTitlePage, (0, 0), (756, 771), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::EpubMetadata, (0, 0), (942, 955), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::EpubEmbedFont, (0, 0), (741, 756), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::SplitLevel, (0, 0), (1230, 1241), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::ChunkTemplate, (0, 0), (831, 845), (0, 0), ArgKind::Required, (1059, 1071)),
    def(Opt::EpubChapterLevel, (0, 0), (453, 471), (0, 0), ArgKind::Required, (1452, 1458)),
    def(Opt::IpynbOutput, (0, 0), (1083, 1095), (0, 0), ArgKind::Required, (929, 942)),
    def(Opt::Citeproc, (1273, 1274), (1405, 1413), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::Bibliography, (0, 0), (1071, 1083), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::Csl, (0, 0), (1593, 1596), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::CitationAbbreviations, (0, 0), (187, 209), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::Natbib, (0, 0), (1532, 1538), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::Biblatex, (0, 0), (1397, 1405), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::MathMethod, (0, 0), (1208, 1219), (0, 0), ArgKind::Required, (1514, 1520)),
    def(Opt::Mathml, (0, 0), (1526, 1532), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::Webtex, (0, 0), (1538, 1544), (0, 0), ArgKind::Optional, (1590, 1593)),
    def(Opt::Mathjax, (0, 0), (1480, 1487), (0, 0), ArgKind::Optional, (1590, 1593)),
    def(Opt::Katex, (0, 0), (1554, 1559), (0, 0), ArgKind::Optional, (1590, 1593)),
    def(Opt::Gladtex, (0, 0), (1473, 1480), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::Trace, (0, 0), (1564, 1569), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::DumpArgs, (0, 0), (1370, 1379), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::IgnoreArgs, (0, 0), (1164, 1175), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Verbose, (0, 0), (1494, 1501), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::Quiet, (0, 0), (1559, 1564), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::FailIfWarnings, (0, 0), (695, 711), (0, 0), ArgKind::Optional, (1342, 1352)),
    def(Opt::Log, (0, 0), (1608, 1611), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::Completion, (0, 0), (716, 726), (0, 0), ArgKind::Required, (1544, 1549)),
    def(Opt::BashCompletion, (0, 0), (711, 726), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::ListInputFormats, (0, 0), (489, 507), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::ListOutputFormats, (0, 0), (397, 416), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::ListExtensions, (0, 0), (771, 786), (0, 0), ArgKind::Optional, (1508, 1514)),
    def(Opt::ListHighlightLanguages, (0, 0), (72, 96), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::ListHighlightStyles, (0, 0), (296, 317), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::PrintDefaultTemplate, (1352, 1353), (209, 231), (0, 0), ArgKind::Required, (1508, 1514)),
    def(Opt::PrintDefaultDataFile, (0, 0), (142, 165), (0, 0), ArgKind::Required, (1298, 1302)),
    def(Opt::PrintHighlightStyle, (0, 0), (317, 338), (0, 0), ArgKind::Required, (1292, 1302)),
    def(Opt::Version, (53, 54), (1501, 1508), (0, 0), ArgKind::None, (0, 0)),
    def(Opt::Help, (37, 38), (1578, 1582), (0, 0), ArgKind::None, (0, 0)),
];

/// Each option of the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    missing_docs,
    reason = "each variant names one command-line option, and `--help` lists it"
)]
pub enum Opt {
    From,
    To,
    Output,
    DataDir,
    Metadata,
    MetadataFile,
    Defaults,
    FileScope,
    Sandbox,
    Standalone,
    Template,
    Variable,
    VariableJson,
    Wrap,
    Ascii,
    Toc,
    TocDepth,
    Lof,
    Lot,
    NumberSections,
    NumberOffset,
    TopLevelDivision,
    ExtractMedia,
    ResourcePath,
    IncludeInHeader,
    IncludeBeforeBody,
    IncludeAfterBody,
    NoHighlight,
    HighlightStyle,
    SyntaxDefinition,
    SyntaxHighlighting,
    Dpi,
    Eol,
    Columns,
    PreserveTabs,
    TabStop,
    PdfEngine,
    PdfEngineOpt,
    ReferenceDoc,
    SelfContained,
    EmbedResources,
    LinkImages,
    RequestHeader,
    NoCheckCertificate,
    Abbreviations,
    TypstInput,
    IndentedCodeClasses,
    DefaultImageExtension,
    Filter,
    LuaFilter,
    ShiftHeadingLevelBy,
    BaseHeaderLevel,
    TrackChanges,
    StripComments,
    ReferenceLinks,
    ReferenceLocation,
    FigureCaptionPosition,
    TableCaptionPosition,
    MarkdownHeadings,
    ListTables,
    Listings,
    Incremental,
    SlideLevel,
    SectionDivs,
    HtmlQTags,
    EmailObfuscation,
    IdPrefix,
    TitlePrefix,
    Css,
    EpubSubdirectory,
    EpubCoverImage,
    EpubTitlePage,
    EpubMetadata,
    EpubEmbedFont,
    SplitLevel,
    ChunkTemplate,
    EpubChapterLevel,
    IpynbOutput,
    Citeproc,
    Bibliography,
    Csl,
    CitationAbbreviations,
    Natbib,
    Biblatex,
    MathMethod,
    Mathml,
    Webtex,
    Mathjax,
    Katex,
    Gladtex,
    Trace,
    DumpArgs,
    IgnoreArgs,
    Verbose,
    Quiet,
    FailIfWarnings,
    Log,
    Completion,
    BashCompletion,
    ListInputFormats,
    ListOutputFormats,
    ListExtensions,
    ListHighlightLanguages,
    ListHighlightStyles,
    PrintDefaultTemplate,
    PrintDefaultDataFile,
    PrintHighlightStyle,
    Version,
    Help,
}

impl Opt {
    /// Returns the row of the option table for the option.
    pub fn def(self) -> &'static OptDef {
        // Each variant has a row, and the rows are in the order of the variants.
        &OPTIONS[self as usize]
    }

    /// Returns the long names and the short names that Pandoc shows in a
    /// message about the value, for example `--toc/--table-of-contents`.
    pub fn spellings(self) -> String {
        let def = self.def();
        let mut names = String::new();
        for name in def.long_names() {
            if !names.is_empty() {
                names.push('/');
            }
            names.push_str("--");
            names.push_str(name);
        }
        for c in def.short().chars() {
            names.push_str("/-");
            names.push(c);
        }
        names
    }
}

/// One option on the command line with its argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// The option.
    pub opt: Opt,
    /// The argument, when the option has one.
    pub value: Option<String>,
}

/// The result of the parse.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    /// The options in the order of the command line.
    pub actions: Vec<Action>,
    /// The arguments that are not options: the input files.
    pub positional: Vec<String>,
    /// The messages for a missing argument, an argument that is not permitted
    /// or an ambiguous abbreviation. Each message ends with a newline.
    pub errors: Vec<String>,
    /// The options that are not known, as the user typed them.
    pub unknown: Vec<String>,
    /// The native options of [`parse_with_native`], in the order of the
    /// command line.
    pub native: Vec<NativeAction>,
    /// `true` when the first positional argument came after an explicit `--`
    /// option terminator.
    pub first_positional_after_separator: bool,
}

/// A native option (ADR 34). Only native mode knows it, so compat mode
/// gives the unknown-option error of Pandoc for it.
///
/// A native option matches only its full name: an abbreviation does not
/// select it, so the abbreviations of the Pandoc options do not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeDef {
    /// The long name without the leading `--`.
    pub long: &'static str,
    /// The short name, used only when Pandoc has no option with that letter.
    pub short: Option<char>,
    /// The name of the argument, or `None` for a flag.
    pub value: Option<&'static str>,
    /// `true` when the argument is optional. It then comes only after `=`,
    /// for example `--loss-report=json` or `--pdf-check=all`, as for an optional Pandoc argument.
    pub optional: bool,
}

/// The native option whose argument is a secret. A scan of the command
/// line takes the next argument as its value also in compat mode, so no
/// message shows the secret, and `Debug` does not show it.
pub const SECRET: &str = "password";

/// One native option of the command line.
#[derive(Clone, PartialEq, Eq)]
pub struct NativeAction {
    /// The long name of the option.
    pub name: &'static str,
    /// The argument, if the option has one.
    pub value: Option<String>,
    /// The number of Pandoc options before this option.
    pub at: usize,
}

impl std::fmt::Debug for NativeAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = match self.name {
            SECRET => self.value.as_ref().map(|_| "[REDACTED]"),
            _ => self.value.as_deref(),
        };
        f.debug_struct("NativeAction")
            .field("name", &self.name)
            .field("value", &value)
            .finish()
    }
}

type TakeOption<'a> =
    dyn FnMut(&str, &mut std::slice::Iter<'_, String>) -> crate::Result<bool> + 'a;

#[inline(never)]
pub(crate) fn take_options(args: &mut Vec<String>, take: &mut TakeOption<'_>) -> crate::Result<()> {
    let mut kept = 0;
    let mut cursor = 0;
    let mut literal = false;
    while let Some(arg) = args.get(cursor) {
        let mut end = cursor + 1;
        if !literal {
            let mut rest = args[end..].iter();
            if take(arg, &mut rest)? {
                cursor = args.len() - rest.len();
                continue;
            }
            literal = arg == "--";
            let command = if kept == 0 {
                arg.as_str()
            } else {
                crate::subcommands::command_args(&args[..kept])
                    .first()
                    .map_or(arg.as_str(), String::as_str)
            };
            if end < args.len() && !literal && crate::subcommands::takes_value(command, arg) {
                end += 1;
            }
        }
        while cursor < end {
            if kept != cursor {
                args.swap(kept, cursor);
            }
            kept += 1;
            cursor += 1;
        }
    }
    args.truncate(kept);
    Ok(())
}

pub(crate) fn requires_value(arg: &str) -> bool {
    let required = |def: &OptDef| matches!(def.arg_kind, ArgKind::Required);
    if let Some(name) = arg.strip_prefix("--") {
        if let Some(option) = crate::native::native_options()
            .iter()
            .find(|def| def.long == name)
        {
            return option.value.is_some() && !option.optional;
        }
        return find_long(name).is_ok_and(required);
    }
    let mut cluster = arg.strip_prefix('-').unwrap_or_default().chars();
    cluster.any(|c| find_short(c).is_some_and(required)) && cluster.as_str().is_empty()
}

fn find_short(c: char) -> Option<&'static OptDef> {
    OPTIONS.iter().find(|def| def.short().contains(c))
}

fn find_long(name: &str) -> Result<&'static OptDef, Vec<&'static OptDef>> {
    if let Some(def) = OPTIONS
        .iter()
        .find(|def| def.long_names().any(|long| long == name))
    {
        return Ok(def);
    }
    let candidates: Vec<&OptDef> = OPTIONS
        .iter()
        .filter(|def| def.long_names().any(|long| long.starts_with(name)))
        .collect_vec();
    match candidates.as_slice() {
        [one] => Ok(one),
        _ => Err(candidates),
    }
}

/// Parses the arguments after the program name.
pub fn parse(args: &[String]) -> Parsed {
    parse_with_native(args, &[])
}

/// Parses the arguments after the program name with the native options of
/// native mode. With no native options, the result is the result of [`parse`].
pub fn parse_with_native(args: &[String], native: &[NativeDef]) -> Parsed {
    let mut parsed = Parsed::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == "--" {
            if parsed.positional.is_empty() {
                parsed.first_positional_after_separator = true;
            }
            parsed.positional.extend(rest.by_ref().cloned());
            break;
        }
        if let Some(long) = arg.strip_prefix("--") {
            parse_long(long, &mut rest, &mut parsed, native);
        } else if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty()) {
            parse_short(cluster, &mut rest, &mut parsed, native);
        } else {
            parsed.positional.push(arg.clone());
        }
    }
    parsed
}

#[inline(never)]
fn parse_long<'a>(
    long: &str,
    rest: &mut std::slice::Iter<'a, String>,
    parsed: &mut Parsed,
    native: &[NativeDef],
) {
    let (name, inline) = match long.split_once('=') {
        Some((name, value)) => (name, Some(value.to_owned())),
        None => (long, None),
    };
    let typed = weavon_data::concat2("--", name);
    if let Some(def) = native.iter().find(|def| def.long == name) {
        let value = match (def.value, def.optional, inline) {
            (None, _, Some(_)) => {
                parsed
                    .errors
                    .push(say!("option `{}' doesn't allow an argument\n", typed));
                return;
            }
            (None, _, None) => None,
            (Some(_), _, Some(value)) => Some(value),
            (Some(_), true, None) => None,
            (Some(placeholder), false, None) => match rest.next() {
                Some(value) => Some(value.clone()),
                None => {
                    parsed.errors.push(missing(&typed, placeholder));
                    return;
                }
            },
        };
        parsed.native.push(NativeAction {
            name: def.long,
            value,
            at: parsed.actions.len(),
        });
        return;
    }
    let def = match find_long(name) {
        Ok(def) => def,
        Err(candidates) if candidates.is_empty() => {
            if name == SECRET && inline.is_none() {
                rest.next();
            }
            parsed.unknown.push(typed);
            return;
        }
        Err(candidates) => {
            let mut message = say!("option `{}' is ambiguous; could be one of:\n", typed);
            for line in usage_lines(&candidates) {
                message.push_str(&line);
                message.push('\n');
            }
            parsed.errors.push(message);
            return;
        }
    };
    let value = match (def.arg(), inline) {
        (Arg::None, Some(_)) => {
            parsed
                .errors
                .push(say!("option `{}' doesn't allow an argument\n", typed));
            return;
        }
        (Arg::None, None) => None,
        (Arg::Required(_), Some(value)) => Some(value),
        (Arg::Required(placeholder), None) => match rest.next() {
            Some(value) => Some(value.clone()),
            None => {
                parsed.errors.push(missing(&typed, placeholder));
                return;
            }
        },
        (Arg::Optional(_), value) => value,
    };
    parsed.actions.push(Action { opt: def.id, value });
}

fn missing(typed: &str, placeholder: &str) -> String {
    say!("option `{}' requires an argument {}\n", typed, placeholder)
}

#[inline(never)]
fn parse_short<'a>(
    cluster: &str,
    rest: &mut std::slice::Iter<'a, String>,
    parsed: &mut Parsed,
    native: &[NativeDef],
) {
    let mut split = false;
    for (index, c) in cluster.char_indices() {
        let tail = cluster.at(index + c.len_utf8()..);
        let Some(def) = find_short(c) else {
            match native.iter().find(|def| def.short == Some(c)) {
                Some(def) => {
                    let Some(placeholder) = def.value else {
                        parsed.native.push(NativeAction {
                            name: def.long,
                            value: None,
                            at: parsed.actions.len(),
                        });
                        continue;
                    };
                    let value = if tail.is_empty() {
                        match rest.next() {
                            Some(value) => value.clone(),
                            None => {
                                parsed
                                    .errors
                                    .push(missing(&weavon::ast::join_text!("-", c), placeholder));
                                return;
                            }
                        }
                    } else {
                        tail.to_owned()
                    };
                    parsed.native.push(NativeAction {
                        name: def.long,
                        value: Some(value),
                        at: parsed.actions.len(),
                    });
                    return;
                }
                None => parsed.unknown.push(weavon::ast::join_text!("-", c)),
            }
            continue;
        };
        match def.arg() {
            Arg::None => {
                split = false;
                parsed.actions.push(Action {
                    opt: def.id,
                    value: None,
                });
            }
            Arg::Required(placeholder) => {
                let value = if tail.is_empty() {
                    match rest.next() {
                        Some(value) => value.clone(),
                        None => {
                            parsed
                                .errors
                                .push(missing(&weavon::ast::join_text!("-", c), placeholder));
                            return;
                        }
                    }
                } else {
                    tail.to_owned()
                };
                parsed.actions.push(Action {
                    opt: def.id,
                    value: Some(value),
                });
                return;
            }
            Arg::Optional(_) => {
                let boolean =
                    tail.eq_ignore_ascii_case("true") || tail.eq_ignore_ascii_case("false");
                let starts_option = tail.chars().next().is_some_and(|n| find_short(n).is_some());
                split |= index == 0 && starts_option && !boolean;
                if tail.is_empty() || split && starts_option {
                    parsed.actions.push(Action {
                        opt: def.id,
                        value: None,
                    });
                } else {
                    parsed.actions.push(Action {
                        opt: def.id,
                        value: Some(tail.to_owned()),
                    });
                    return;
                }
            }
        }
    }
}

/// Returns the rows of the option table in the format of the `getopt` usage text.
///
/// Each row has the short names and the long names in two padded columns.
/// The rows keep the trailing spaces, as in the message for an ambiguous option.
pub fn usage_lines(defs: &[&OptDef]) -> Vec<String> {
    let mut columns = Vec::with_capacity(defs.len());
    let (mut short_width, mut long_width) = (0, 0);
    for def in defs {
        let mut short = String::new();
        let mut long = String::new();
        for c in def.short().chars() {
            if !short.is_empty() {
                short.push_str(", ");
            }
            short.push('-');
            short.push(c);
            append_argument(&mut short, def.arg(), " ");
        }
        for name in def.long_names() {
            if !long.is_empty() {
                long.push_str(", ");
            }
            long.push_str("--");
            long.push_str(name);
            append_argument(&mut long, def.arg(), "=");
        }
        short_width = short_width.max(short.len());
        long_width = long_width.max(long.len());
        columns.push((short, long));
    }
    let mut lines = Vec::with_capacity(defs.len());
    for (short, long) in columns {
        let mut line = String::from("  ");
        line.push_str(&short);
        pad(&mut line, short_width + 4);
        line.push_str(&long);
        pad(&mut line, short_width + long_width + 6);
        lines.push(line);
    }
    lines
}

fn pad(line: &mut String, width: usize) {
    while line.len() < width {
        line.push(' ');
    }
}

fn append_argument(out: &mut String, arg: Arg, separator: &str) {
    match arg {
        Arg::None => {}
        Arg::Required(name) => {
            out.push_str(separator);
            out.push_str(name);
        }
        Arg::Optional(name) => {
            out.push('[');
            if separator == "=" {
                out.push('=');
            }
            out.push_str(name);
            out.push(']');
        }
    }
}

/// Returns the text of `--help`.
pub fn help_text() -> String {
    let all: Vec<&OptDef> = OPTIONS.iter().collect_vec();
    let mut text = String::from(cold!("pandoc [OPTIONS] [FILES]\n"));
    for line in usage_lines(&all) {
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn each_variant_has_its_row() {
        assert!(OPTION_NAMES.is_ascii());
        for (index, def) in OPTIONS.iter().enumerate() {
            assert_eq!(def.id as usize, index, "{def:?}");
        }
        assert_eq!(OPTIONS.len(), 109);
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |s: &str| {
            for b in s.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for def in OPTIONS {
            mix(&format!("{:?}", def.id));
            mix(def.short());
            let longs: Vec<&str> = def.long_names().collect();
            mix(&longs.join(","));
            match def.arg() {
                Arg::None => {
                    mix("None");
                    mix("");
                }
                Arg::Required(name) => {
                    mix("Required");
                    mix(name);
                }
                Arg::Optional(name) => {
                    mix("Optional");
                    mix(name);
                }
            }
        }
        assert_eq!(fp, 0x038b_b7d6_9918_3914);
    }

    #[test]
    fn short_clusters_follow_pandoc() {
        let parsed = parse(&args(&["-sfjson", "-Ns", "-sjson", "-sfalse", "x"]));
        let values: Vec<(Opt, Option<&str>)> = parsed
            .actions
            .iter()
            .map(|a| (a.opt, a.value.as_deref()))
            .collect();
        assert_eq!(
            values,
            [
                (Opt::Standalone, None),
                (Opt::From, Some("json")),
                (Opt::NumberSections, None),
                (Opt::Standalone, None),
                (Opt::Standalone, Some("json")),
                (Opt::Standalone, Some("false")),
            ]
        );
        assert_eq!(parsed.positional, ["x"]);

        use Opt::{Citeproc, Filter, From, Incremental, NumberSections, PreserveTabs, Standalone};
        for (cluster, expected) in [
            (
                "-Csfalse",
                &[(Citeproc, None), (Standalone, Some("false"))][..],
            ),
            (
                "-Cifalse",
                &[(Citeproc, None), (Incremental, Some("false"))],
            ),
            (
                "-Cpfalse",
                &[(Citeproc, None), (PreserveTabs, Some("false"))],
            ),
            (
                "-CNfalse",
                &[(Citeproc, None), (NumberSections, Some("false"))],
            ),
            ("-Csfoo", &[(Citeproc, None), (Standalone, Some("foo"))]),
            ("-Csfjson", &[(Citeproc, None), (Standalone, Some("fjson"))]),
            (
                "-CNsfalse",
                &[(Citeproc, None), (NumberSections, Some("sfalse"))],
            ),
            ("-sFALSE", &[(Standalone, Some("FALSE"))]),
            (
                "-sssx",
                &[
                    (Standalone, None),
                    (Standalone, None),
                    (Standalone, Some("x")),
                ],
            ),
            (
                "-NsFALSE",
                &[
                    (NumberSections, None),
                    (Standalone, None),
                    (Filter, Some("ALSE")),
                ],
            ),
            ("-sfjson", &[(Standalone, None), (From, Some("json"))]),
            (
                "-Nsfalse",
                &[
                    (NumberSections, None),
                    (Standalone, None),
                    (From, Some("alse")),
                ],
            ),
            (
                "-Nsifalse",
                &[
                    (NumberSections, None),
                    (Standalone, None),
                    (Incremental, None),
                    (From, Some("alse")),
                ],
            ),
            (
                "-NsCifalse",
                &[
                    (NumberSections, None),
                    (Standalone, None),
                    (Citeproc, None),
                    (Incremental, Some("false")),
                ],
            ),
            (
                "-NCsfalse",
                &[
                    (NumberSections, None),
                    (Citeproc, None),
                    (Standalone, Some("false")),
                ],
            ),
            (
                "-NiN",
                &[
                    (NumberSections, None),
                    (Incremental, None),
                    (NumberSections, None),
                ],
            ),
        ] {
            let parsed = parse(&args(&[cluster]));
            let values: Vec<_> = parsed
                .actions
                .iter()
                .map(|a| (a.opt, a.value.as_deref()))
                .collect();
            assert_eq!(values, expected, "{cluster}");
        }
    }

    #[test]
    fn long_options_accept_unique_prefixes_and_report_errors() {
        let parsed = parse(&args(&[
            "--fro",
            "json",
            "--to",
            "x",
            "--verbose=1",
            "--nosuch=2",
        ]));
        assert_eq!(parsed.actions.len(), 2);
        assert_eq!(
            parsed.errors,
            ["option `--verbose' doesn't allow an argument\n"]
        );
        assert_eq!(parsed.unknown, ["--nosuch"]);
        let parsed = parse(&args(&["--ver"]));
        assert_eq!(
            parsed.errors,
            [
                "option `--ver' is ambiguous; could be one of:\n      --verbose  \n  -v  --version  \n"
            ]
        );
        let parsed = parse(&args(&["-t", "--", "a", "--", "-x"]));
        assert_eq!(parsed.actions[0].value.as_deref(), Some("--"));
        assert_eq!(parsed.positional, ["a", "-x"]);
        let parsed = parse(&args(&["-f"]));
        assert_eq!(parsed.errors, ["option `-f' requires an argument FORMAT\n"]);
    }

    #[test]
    fn spellings_name_long_then_short_options() {
        assert_eq!(Opt::Toc.spellings(), "--toc/--table-of-contents");
        assert_eq!(Opt::Standalone.spellings(), "--standalone/-s");
    }
}
