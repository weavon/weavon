use crate::shared::IntoText;
use std::fmt;

use weavon_ast::Text;

/// How much the program reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Verbosity {
    /// Errors only. This is the level of `--quiet`.
    Error,
    /// Errors and warnings. This is the default level.
    #[default]
    Warning,
    /// Errors, warnings and information. This is the level of `--verbose`.
    Info,
}

impl Verbosity {
    /// Returns the label that Pandoc prints before a message, for example `WARNING`.
    pub fn label(self) -> &'static str {
        match self {
            Verbosity::Error => "ERROR",
            Verbosity::Warning => "WARNING",
            Verbosity::Info => "INFO",
        }
    }
}

/// A position in an input source.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct SourcePos {
    /// The source name. An empty string means standard input.
    pub source: Text,
    /// The 1-based line.
    pub line: u32,
    /// The 1-based column.
    pub column: u32,
}

impl SourcePos {
    /// Makes a position.
    pub fn new(source: impl Into<Text>, line: u32, column: u32) -> Self {
        SourcePos {
            source: source.into(),
            line,
            column,
        }
    }
}

impl fmt::Display for SourcePos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.source.is_empty() {
            write!(f, "{} ", self.source)?;
        }
        write!(f, "line {} column {}", self.line, self.column)
    }
}

/// A message that a reader, a writer or the application reports.
///
/// Each variant matches one Pandoc log message type. [`LogMessage::text`]
/// gives the text that Pandoc prints after the `[WARNING]` or `[INFO]` label.
///
/// `DuplicateLinkReference` is verified against <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. Verify each other
/// text against the oracle when a workstream first reports it, and send a
/// difference to the coordinator.
#[derive(Debug, PartialEq, Eq)]
#[allow(
    missing_docs,
    reason = "each variant has the name of the Pandoc log message type that the doc comment above names"
)]
pub enum LogMessage {
    SkippedContent(Text, SourcePos),
    IgnoredElement(Text),
    DuplicateLinkReference(Text, SourcePos),
    DuplicateNoteReference(Text, SourcePos),
    NoteDefinedButNotUsed(Text, SourcePos),
    DuplicateIdentifier(Text, SourcePos),
    ReferenceNotFound(Text, SourcePos),
    CircularReference(Text, SourcePos),
    UndefinedToggle(Text, SourcePos),
    ParsingUnescaped(Text, SourcePos),
    CouldNotLoadIncludeFile(Text, SourcePos),
    CouldNotParseIncludeFile(Text, SourcePos),
    MacroAlreadyDefined(Text, SourcePos),
    /// The text is the Haskell `show` form of the inline.
    InlineNotRendered(Text),
    /// The text is the Haskell `show` form of the block.
    BlockNotRendered(Text),
    DocxParserWarning(Text),
    PowerpointTemplateWarning(Text),
    IgnoredIoError(Text),
    CouldNotFetchResource(Text, Text),
    CouldNotDetermineImageSize(Text, Text),
    CouldNotConvertImage(Text, Text),
    CouldNotDetermineMimeType(Text),
    CouldNotConvertTexMath(Text, Text),
    CouldNotParseCss(Text),
    Fetching(Text),
    Extracting(Text),
    LoadedResource(Text, Text),
    ScriptingInfo(Text, Option<SourcePos>),
    ScriptingWarning(Text, Option<SourcePos>),
    NoTitleElement(Text),
    NoLangSpecified,
    InvalidLang(Text),
    CouldNotHighlight(Text),
    MissingCharacter(Text),
    Deprecated(Text, Text),
    NoTranslation(Text),
    CouldNotLoadTranslations(Text, Text),
    UnusualConversion(Text),
    UnexpectedXmlElement(Text, Text),
    UnknownOrgExportOption(Text),
    CouldNotDeduceFormat(Vec<Text>, Text),
    RunningFilter(Text),
    FilterCompleted(Text, u64),
    CiteprocWarning(Text),
    AtxHeadingInLhs(i64, Text),
    EnvironmentVariableUndefined(Text),
    DuplicateAttribute(Text, Text),
    NotUtf8Encoded(Text),
    MakePdfInfo(Text, Text),
    MakePdfWarning(Text),
    UnclosedDiv(SourcePos, SourcePos),
    UnsupportedCodePage(i64),
    YamlWarning(SourcePos, Text),
}

impl Clone for LogMessage {
    #[inline(never)]
    fn clone(&self) -> Self {
        use LogMessage::*;
        match self {
            SkippedContent(a, b) => SkippedContent(a.clone(), b.clone()),
            IgnoredElement(a) => IgnoredElement(a.clone()),
            DuplicateLinkReference(a, b) => DuplicateLinkReference(a.clone(), b.clone()),
            DuplicateNoteReference(a, b) => DuplicateNoteReference(a.clone(), b.clone()),
            NoteDefinedButNotUsed(a, b) => NoteDefinedButNotUsed(a.clone(), b.clone()),
            DuplicateIdentifier(a, b) => DuplicateIdentifier(a.clone(), b.clone()),
            ReferenceNotFound(a, b) => ReferenceNotFound(a.clone(), b.clone()),
            CircularReference(a, b) => CircularReference(a.clone(), b.clone()),
            UndefinedToggle(a, b) => UndefinedToggle(a.clone(), b.clone()),
            ParsingUnescaped(a, b) => ParsingUnescaped(a.clone(), b.clone()),
            CouldNotLoadIncludeFile(a, b) => CouldNotLoadIncludeFile(a.clone(), b.clone()),
            CouldNotParseIncludeFile(a, b) => CouldNotParseIncludeFile(a.clone(), b.clone()),
            MacroAlreadyDefined(a, b) => MacroAlreadyDefined(a.clone(), b.clone()),
            InlineNotRendered(a) => InlineNotRendered(a.clone()),
            BlockNotRendered(a) => BlockNotRendered(a.clone()),
            DocxParserWarning(a) => DocxParserWarning(a.clone()),
            PowerpointTemplateWarning(a) => PowerpointTemplateWarning(a.clone()),
            IgnoredIoError(a) => IgnoredIoError(a.clone()),
            CouldNotFetchResource(a, b) => CouldNotFetchResource(a.clone(), b.clone()),
            CouldNotDetermineImageSize(a, b) => CouldNotDetermineImageSize(a.clone(), b.clone()),
            CouldNotConvertImage(a, b) => CouldNotConvertImage(a.clone(), b.clone()),
            CouldNotDetermineMimeType(a) => CouldNotDetermineMimeType(a.clone()),
            CouldNotConvertTexMath(a, b) => CouldNotConvertTexMath(a.clone(), b.clone()),
            CouldNotParseCss(a) => CouldNotParseCss(a.clone()),
            Fetching(a) => Fetching(a.clone()),
            Extracting(a) => Extracting(a.clone()),
            LoadedResource(a, b) => LoadedResource(a.clone(), b.clone()),
            ScriptingInfo(a, b) => ScriptingInfo(a.clone(), b.clone()),
            ScriptingWarning(a, b) => ScriptingWarning(a.clone(), b.clone()),
            NoTitleElement(a) => NoTitleElement(a.clone()),
            NoLangSpecified => NoLangSpecified,
            InvalidLang(a) => InvalidLang(a.clone()),
            CouldNotHighlight(a) => CouldNotHighlight(a.clone()),
            MissingCharacter(a) => MissingCharacter(a.clone()),
            Deprecated(a, b) => Deprecated(a.clone(), b.clone()),
            NoTranslation(a) => NoTranslation(a.clone()),
            CouldNotLoadTranslations(a, b) => CouldNotLoadTranslations(a.clone(), b.clone()),
            UnusualConversion(a) => UnusualConversion(a.clone()),
            UnexpectedXmlElement(a, b) => UnexpectedXmlElement(a.clone(), b.clone()),
            UnknownOrgExportOption(a) => UnknownOrgExportOption(a.clone()),
            CouldNotDeduceFormat(a, b) => CouldNotDeduceFormat(a.clone(), b.clone()),
            RunningFilter(a) => RunningFilter(a.clone()),
            FilterCompleted(a, b) => FilterCompleted(a.clone(), *b),
            CiteprocWarning(a) => CiteprocWarning(a.clone()),
            AtxHeadingInLhs(a, b) => AtxHeadingInLhs(*a, b.clone()),
            EnvironmentVariableUndefined(a) => EnvironmentVariableUndefined(a.clone()),
            DuplicateAttribute(a, b) => DuplicateAttribute(a.clone(), b.clone()),
            NotUtf8Encoded(a) => NotUtf8Encoded(a.clone()),
            MakePdfInfo(a, b) => MakePdfInfo(a.clone(), b.clone()),
            MakePdfWarning(a) => MakePdfWarning(a.clone()),
            UnclosedDiv(a, b) => UnclosedDiv(a.clone(), b.clone()),
            UnsupportedCodePage(a) => UnsupportedCodePage(*a),
            YamlWarning(a, b) => YamlWarning(a.clone(), b.clone()),
        }
    }
}

impl LogMessage {
    /// The warning for an image `source` whose file `name` is on no folder of
    /// the resource path. `name` is the decoded name that the writer looked
    /// for, shown in the Haskell form, as in
    /// `PandocResourceNotFound "\25130 a.png"`.
    pub fn resource_not_found(source: &str, name: &str) -> Self {
        let mut detail = String::from("PandocResourceNotFound ");
        detail.push_str(&crate::shared::show_string(name));
        LogMessage::CouldNotFetchResource(source.into_text(), detail.into_text())
    }

    /// The warning for a resource `source` whose fetch failed with a Pandoc
    /// HTTP error (including `InvalidUrlException` for unsupported schemes).
    pub fn http_error(source: &str, url: &str, message: &str) -> Self {
        let mut detail = String::from("PandocHttpError ");
        detail.push_str(&crate::shared::show_string(url));
        detail.push(' ');
        detail.push_str(&crate::shared::show_string(message));
        LogMessage::CouldNotFetchResource(source.into_text(), detail.into_text())
    }

    /// Returns the level of the message.
    pub fn level(&self) -> Verbosity {
        use LogMessage::*;
        match self {
            SkippedContent(..)
            | IgnoredElement(..)
            | ParsingUnescaped(..)
            | InlineNotRendered(..)
            | BlockNotRendered(..)
            | Fetching(..)
            | Extracting(..)
            | LoadedResource(..)
            | ScriptingInfo(..)
            | NoTitleElement(..)
            | NoLangSpecified
            | UnusualConversion(..)
            | UnexpectedXmlElement(..)
            | RunningFilter(..)
            | FilterCompleted(..)
            | MakePdfInfo(..) => Verbosity::Info,
            _ => Verbosity::Warning,
        }
    }

    #[doc(hidden)]
    pub fn kind_name(&self) -> &'static str {
        use LogMessage::*;
        const NAMES: weavon_ast::keyword::Column = weavon_ast::word_column!([
            "SkippedContent",
            "IgnoredElement",
            "DuplicateLinkReference",
            "DuplicateNoteReference",
            "NoteDefinedButNotUsed",
            "DuplicateIdentifier",
            "ReferenceNotFound",
            "CircularReference",
            "UndefinedToggle",
            "ParsingUnescaped",
            "CouldNotLoadIncludeFile",
            "CouldNotParseIncludeFile",
            "MacroAlreadyDefined",
            "InlineNotRendered",
            "BlockNotRendered",
            "DocxParserWarning",
            "PowerpointTemplateWarning",
            "IgnoredIoError",
            "CouldNotFetchResource",
            "CouldNotDetermineImageSize",
            "CouldNotConvertImage",
            "CouldNotDetermineMimeType",
            "CouldNotConvertTexMath",
            "CouldNotParseCss",
            "Fetching",
            "Extracting",
            "LoadedResource",
            "ScriptingInfo",
            "ScriptingWarning",
            "NoTitleElement",
            "NoLangSpecified",
            "InvalidLang",
            "CouldNotHighlight",
            "MissingCharacter",
            "Deprecated",
            "NoTranslation",
            "CouldNotLoadTranslations",
            "UnusualConversion",
            "UnexpectedXmlElement",
            "UnknownOrgExportOption",
            "CouldNotDeduceFormat",
            "RunningFilter",
            "FilterCompleted",
            "CiteprocWarning",
            "AtxHeadingInLhs",
            "EnvironmentVariableUndefined",
            "DuplicateAttribute",
            "NotUtf8Encoded",
            "MakePdfInfo",
            "MakePdfWarning",
            "UnclosedDiv",
            "UnsupportedCodePage",
            "YamlWarning",
        ]);
        let index = match self {
            SkippedContent(..) => 0,
            IgnoredElement(..) => 1,
            DuplicateLinkReference(..) => 2,
            DuplicateNoteReference(..) => 3,
            NoteDefinedButNotUsed(..) => 4,
            DuplicateIdentifier(..) => 5,
            ReferenceNotFound(..) => 6,
            CircularReference(..) => 7,
            UndefinedToggle(..) => 8,
            ParsingUnescaped(..) => 9,
            CouldNotLoadIncludeFile(..) => 10,
            CouldNotParseIncludeFile(..) => 11,
            MacroAlreadyDefined(..) => 12,
            InlineNotRendered(..) => 13,
            BlockNotRendered(..) => 14,
            DocxParserWarning(..) => 15,
            PowerpointTemplateWarning(..) => 16,
            IgnoredIoError(..) => 17,
            CouldNotFetchResource(..) => 18,
            CouldNotDetermineImageSize(..) => 19,
            CouldNotConvertImage(..) => 20,
            CouldNotDetermineMimeType(..) => 21,
            CouldNotConvertTexMath(..) => 22,
            CouldNotParseCss(..) => 23,
            Fetching(..) => 24,
            Extracting(..) => 25,
            LoadedResource(..) => 26,
            ScriptingInfo(..) => 27,
            ScriptingWarning(..) => 28,
            NoTitleElement(..) => 29,
            NoLangSpecified => 30,
            InvalidLang(..) => 31,
            CouldNotHighlight(..) => 32,
            MissingCharacter(..) => 33,
            Deprecated(..) => 34,
            NoTranslation(..) => 35,
            CouldNotLoadTranslations(..) => 36,
            UnusualConversion(..) => 37,
            UnexpectedXmlElement(..) => 38,
            UnknownOrgExportOption(..) => 39,
            CouldNotDeduceFormat(..) => 40,
            RunningFilter(..) => 41,
            FilterCompleted(..) => 42,
            CiteprocWarning(..) => 43,
            AtxHeadingInLhs(..) => 44,
            EnvironmentVariableUndefined(..) => 45,
            DuplicateAttribute(..) => 46,
            NotUtf8Encoded(..) => 47,
            MakePdfInfo(..) => 48,
            MakePdfWarning(..) => 49,
            UnclosedDiv(..) => 50,
            UnsupportedCodePage(..) => 51,
            YamlWarning(..) => 52,
        };
        NAMES.get(index)
    }

    fn text_resource(&self) -> Option<Text> {
        use LogMessage::*;
        Some(match self {
            CouldNotFetchResource(resource, detail) if detail.is_empty() => {
                say_text!("Could not fetch resource {}", resource.as_str())
            }
            CouldNotFetchResource(resource, detail) => say_text!(
                "Could not fetch resource {}: {}",
                resource.as_str(),
                detail.as_str()
            ),
            CouldNotDetermineImageSize(image, detail) if detail.is_empty() => {
                say_text!("Could not determine image size for {}", image.as_str())
            }
            CouldNotDetermineImageSize(image, detail) => say_text!(
                "Could not determine image size for {}: {}",
                image.as_str(),
                detail.as_str()
            ),
            CouldNotConvertImage(image, detail) if detail.is_empty() => {
                say_text!("Could not convert image {}", image.as_str())
            }
            CouldNotConvertImage(image, detail) => say_text!(
                "Could not convert image {}: {}",
                image.as_str(),
                detail.as_str()
            ),
            CouldNotDetermineMimeType(file) => {
                say_text!("Could not determine mime type for {}", file.as_str())
            }
            CouldNotConvertTexMath(math, detail) if detail.is_empty() => say_text!(
                "Could not convert TeX math {}, rendering as TeX",
                math.as_str()
            ),
            CouldNotConvertTexMath(math, detail) => say_text!(
                "Could not convert TeX math {}, rendering as TeX:\n{}",
                math.as_str(),
                detail.as_str()
            ),
            CouldNotParseCss(detail) => say_text!("Could not parse CSS:\n{}", detail.as_str()),
            Fetching(resource) => say_text!("Fetching {}...", resource.as_str()),
            Extracting(file) => say_text!("Extracting {}...", file.as_str()),
            LoadedResource(original, found) => {
                say_text!("Loaded {} from {}", original.as_str(), found.as_str())
            }
            _ => return None,
        })
    }

    /// Returns the message text without the level label.
    #[cold]
    #[inline(never)]
    pub fn text(&self) -> Text {
        use crate::cold_text::Quoted;
        use LogMessage::*;
        if let Some(text) = self.text_resource() {
            return text;
        }
        match self {
            SkippedContent(content, pos) => say_text!("Skipped '{}' at {}", display: content, pos),
            IgnoredElement(element) => say_text!("Ignored element {}", element.as_str()),
            DuplicateLinkReference(key, pos) => {
                say_text!("Duplicate link reference '{}' at {}", display: key, pos)
            }
            DuplicateNoteReference(key, pos) => {
                say_text!("Duplicate note reference '{}' at {}", display: key, pos)
            }
            NoteDefinedButNotUsed(key, pos) => {
                say_text!(
                    "Note with key '{}' defined at {} but not used.",
                    display: key,
                    pos
                )
            }
            DuplicateIdentifier(id, pos) => {
                say_text!("Duplicate identifier '{}' at {}", display: id, pos)
            }
            ReferenceNotFound(key, pos) => {
                say_text!("Reference not found for '{}' at {}", display: key, pos)
            }
            CircularReference(key, pos) => {
                say_text!("Circular reference '{}' at {}", display: key, pos)
            }
            UndefinedToggle(name, pos) => {
                say_text!("Undefined toggle '{}' at {}", display: name, pos)
            }
            ParsingUnescaped(text, pos) => {
                say_text!("Parsing unescaped '{}' at {}", display: text, pos)
            }
            CouldNotLoadIncludeFile(file, pos) => {
                say_text!("Could not load include file {} at {}", display: file, pos)
            }
            CouldNotParseIncludeFile(file, pos) => {
                say_text!("Parsing include file {} failed at {}", display: file, pos)
            }
            MacroAlreadyDefined(name, pos) => {
                say_text!(
                    "Macro '{}' already defined, ignoring at {}",
                    display: name,
                    pos
                )
            }
            InlineNotRendered(shown) | BlockNotRendered(shown) => {
                say_text!("Not rendering {}", shown.as_str())
            }
            DocxParserWarning(detail) => say_text!("Docx parser warning: {}", detail.as_str()),
            PowerpointTemplateWarning(detail) => {
                say_text!("Powerpoint template warning: {}", detail.as_str())
            }
            IgnoredIoError(detail) => say_text!("IO Error (ignored): {}", detail.as_str()),
            CouldNotFetchResource(..)
            | CouldNotDetermineImageSize(..)
            | CouldNotConvertImage(..)
            | CouldNotDetermineMimeType(..)
            | CouldNotConvertTexMath(..)
            | CouldNotParseCss(..)
            | Fetching(..)
            | Extracting(..)
            | LoadedResource(..) => unreachable!(),
            ScriptingInfo(detail, pos) | ScriptingWarning(detail, pos) => {
                let label = if matches!(self, ScriptingInfo(..)) {
                    cold!("Scripting info")
                } else {
                    cold!("Scripting warning")
                };
                match pos {
                    Some(pos) => say_text!("{} at {}: {}", display: label, pos, detail),
                    None => say_text!("{}: {}", label, detail.as_str()),
                }
            }
            NoTitleElement(fallback) => say_text!(
                "This document format requires a nonempty <title> element.\nDefaulting to '{}' as the title.\nTo specify a title, use --variable pagetitle=\"...\".",
                fallback.as_str()
            ),
            NoLangSpecified => crate::shared::text_from(cold!(
                "No value for 'lang' was specified in the metadata.\nIt is recommended that lang be specified for this format."
            )),
            InvalidLang(lang) => say_text!(
                "Invalid 'lang' value '{}'.\nUse an IETF language tag like 'en-US'.",
                lang.as_str()
            ),
            CouldNotHighlight(detail) => {
                say_text!("Could not highlight code block:\n{}", detail.as_str())
            }
            MissingCharacter(detail) => say_text!("Missing character: {}", detail.as_str()),
            Deprecated(thing, detail) if detail.is_empty() => {
                say_text!("Deprecated: {}", thing.as_str())
            }
            Deprecated(thing, detail) => {
                say_text!("Deprecated: {}. {}", thing.as_str(), detail.as_str())
            }
            NoTranslation(term) => {
                say_text!("The term {} has no translation defined.", term.as_str())
            }
            CouldNotLoadTranslations(lang, detail) if detail.is_empty() => {
                say_text!("Could not load translations for {}", lang.as_str())
            }
            CouldNotLoadTranslations(lang, detail) => say_text!(
                "Could not load translations for {}\n{}",
                lang.as_str(),
                detail.as_str()
            ),
            UnusualConversion(detail) => say_text!("Unusual conversion: {}", detail.as_str()),
            UnexpectedXmlElement(element, parent) => {
                say_text!(
                    "Unexpected XML element {} in {}",
                    element.as_str(),
                    parent.as_str()
                )
            }
            UnknownOrgExportOption(option) => {
                say_text!("Ignoring unknown Org export option: {}", option.as_str())
            }
            CouldNotDeduceFormat(extensions, format) => {
                let joined = extensions.join(" or ");
                say_text!(
                    "Could not deduce format from file extension {}\nDefaulting to {}",
                    joined.as_str(),
                    format.as_str()
                )
            }
            RunningFilter(filter) => say_text!("Running filter {}", filter.as_str()),
            FilterCompleted(filter, milliseconds) => {
                say_text!("Completed filter {} in {} ms", display: filter, milliseconds)
            }
            CiteprocWarning(detail) => say_text!("Citeproc: {}", detail.as_str()),
            AtxHeadingInLhs(level, contents) => {
                let extra = if *level < 3 {
                    cold!(" Consider using --markdown-headings=setext.")
                } else {
                    ""
                };
                say_text!(
                    "Rendering heading '{}' as a paragraph.\nATX headings cannot be used in literate Haskell, because '#' is not\nallowed in column 1.{}",
                    contents.as_str(),
                    extra
                )
            }
            EnvironmentVariableUndefined(name) => say_text!(
                "Undefined environment variable {} in defaults file.",
                name.as_str()
            ),
            DuplicateAttribute(name, value) => say_text!(
                "Ignoring duplicate attribute {}={}.",
                display: name,
                Quoted(value)
            ),
            NotUtf8Encoded(source) => say_text!(
                "{} is not UTF-8 encoded: falling back to latin1.",
                source.as_str()
            ),
            MakePdfInfo(head, detail) if detail.is_empty() => head.clone(),
            MakePdfInfo(head, detail) => say_text!("{}\n{}", head.as_str(), detail.as_str()),
            MakePdfWarning(detail) => detail.clone(),
            UnclosedDiv(open, close) => say_text!(
                "Div at {} unclosed at {}, closing implicitly.",
                display: open,
                close
            ),
            UnsupportedCodePage(page) => say_text!(
                "Unsupported code page {}. Text will likely be garbled.",
                display: page
            ),
            YamlWarning(pos, detail) => {
                say_text!("YAML warning ({}): {}", display: pos, detail)
            }
        }
    }

    /// Returns the lines that Pandoc prints to standard error for the message.
    ///
    /// The first line starts with the level label. Each later line of the
    /// message is indented by two spaces. The result ends with a newline.
    pub fn render(&self) -> Text {
        let text = self.text();
        let mut out = weavon_ast::join_text!("[", self.level().label(), "] ");
        for (index, line) in text.split('\n').enumerate() {
            if index > 0 {
                out.push_str("\n  ");
            }
            out.push_str(line);
        }
        out.push('\n');
        crate::shared::text_owned(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macro_already_defined_matches_pandoc() {
        // Standard error of: printf '\\newcommand{\\a}{x}\\newcommand{\\a}{y}\\a\n' | pandoc -f latex
        let message = LogMessage::MacroAlreadyDefined("\\a".into(), SourcePos::new("", 1, 19));
        assert_eq!(
            message.render(),
            "[WARNING] Macro '\\a' already defined, ignoring at line 1 column 19\n"
        );
    }

    #[test]
    fn duplicate_link_reference_matches_pandoc() {
        // Standard error of: printf '[x]: a\n[x]: b\n' | pandoc -f markdown -t html
        let message = LogMessage::DuplicateLinkReference("[x]".into(), SourcePos::new("", 2, 1));
        assert_eq!(
            message.render(),
            "[WARNING] Duplicate link reference '[x]' at line 2 column 1\n"
        );
        assert_eq!(message.level(), Verbosity::Warning);
    }

    #[test]
    fn a_position_in_a_file_starts_with_the_file_name() {
        assert_eq!(
            SourcePos::new("a.md", 3, 7).to_string(),
            "a.md line 3 column 7"
        );
        assert_eq!(SourcePos::new("", 3, 7).to_string(), "line 3 column 7");
    }

    #[test]
    fn later_lines_are_indented() {
        let message = LogMessage::NoLangSpecified;
        assert_eq!(
            message.render(),
            "[INFO] No value for 'lang' was specified in the metadata.\n  \
             It is recommended that lang be specified for this format.\n"
        );
    }

    #[test]
    fn no_title_element_matches_pandoc() {
        // The `pretty` field of: printf 'hi\n' | pandoc -s -t html --log=/dev/stdout -o /dev/null
        let message = LogMessage::NoTitleElement("-".into());
        assert_eq!(
            message.text(),
            "This document format requires a nonempty <title> element.\n\
             Defaulting to '-' as the title.\n\
             To specify a title, use --variable pagetitle=\"...\"."
        );
        // The `verbosity` field of the same log.
        assert_eq!(message.level(), Verbosity::Info);
    }

    #[test]
    fn levels_are_ordered_from_quiet_to_verbose() {
        assert!(Verbosity::Error < Verbosity::Warning);
        assert!(Verbosity::Warning < Verbosity::Info);
        assert_eq!(Verbosity::default(), Verbosity::Warning);
        assert_eq!(Verbosity::Error.label(), "ERROR");
        assert_eq!(LogMessage::Fetching("x".into()).level(), Verbosity::Info);
    }

    #[test]
    fn a_missing_resource_shows_its_name_in_the_haskell_form() {
        assert_eq!(
            LogMessage::resource_not_found("%E6%88%AA%20a%00.png", "截 a\0.png").text(),
            "Could not fetch resource %E6%88%AA%20a%00.png: PandocResourceNotFound \"\\25130 a\\NUL.png\""
        );
    }

    #[test]
    fn optional_details_are_left_out_when_empty() {
        assert_eq!(
            LogMessage::CouldNotFetchResource("a.png".into(), weavon_ast::Text::default()).text(),
            "Could not fetch resource a.png"
        );
        assert_eq!(
            LogMessage::CouldNotFetchResource("a.png".into(), "gone".into()).text(),
            "Could not fetch resource a.png: gone"
        );
        assert_eq!(
            LogMessage::CouldNotConvertTexMath("x".into(), weavon_ast::Text::default()).text(),
            "Could not convert TeX math x, rendering as TeX"
        );
        assert_eq!(
            LogMessage::Deprecated("a".into(), weavon_ast::Text::default()).text(),
            "Deprecated: a"
        );
        assert_eq!(
            LogMessage::Deprecated("a".into(), "b".into()).text(),
            "Deprecated: a. b"
        );
    }
}
