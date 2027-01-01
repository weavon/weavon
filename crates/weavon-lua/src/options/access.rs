//! The options as typed slots. The tables [`Parts::slot`], [`Parts::names`] and
//! [`Parts::show`] name each option of Lua one time, and [`Slot`] reads, sets
//! and shows a value of each type.

use std::fmt::Debug;

use mlua::{Lua, Table, Value};
use weavon_ast::SortCold as _;
use weavon_ast::join_text;
use weavon_core::{
    Abbreviations, CaptionPosition, CiteMethod, Extension, Extensions, HighlightMethod,
    HtmlMathMethod, LoadedFile, ObfuscationMethod, ReferenceLocation, Text, TopLevelDivision,
    TrackChanges, WrapOption, WriterOptions,
};
use weavon_highlight::{Color, Style};
use weavon_templates::{Context as TemplateContext, Template, Val};

use super::Options;
use crate::peek::{Budget, Cx, LuaText as _, Peek, PeekError, mismatch};
use crate::push;

/// Pandoc 3.14 library default abbreviations for `pandoc.ReaderOptions{}`.
pub(super) fn library_default_abbreviations() -> &'static str {
    cold!(
        "Capt. Dr. Gen. Gov. Hon. M.A. M.D. Mr. \
        Mrs. Ms. Ph.D. Pres. Prof. Rep. Rev. Sen. Sgt. St. cf. ch. cp. e.g. i.e. p. pp. sec. vol. vs."
    )
}

/// Options, and the names of the extensions that Lua reads back. The names are
/// `None` when the extensions come from a format and not from Lua.
#[derive(Clone)]
pub(super) struct Parts {
    pub(super) options: Options,
    pub(super) extensions: Option<Vec<Text>>,
}

/// One option in the options of `weavon-core`.
pub(super) enum Slot<'a> {
    Flag(&'a mut bool),
    Number(&'a mut i64),
    OptionalNumber(&'a mut Option<i64>),
    Numbers(&'a mut Vec<i64>),
    Text(&'a mut Text),
    /// A text that Pandoc decodes from JSON.
    JsonText(&'a mut Text),
    OptionalText(&'a mut Option<Text>),
    Texts(&'a mut Vec<Text>),
    Extensions(&'a mut Extensions, &'a mut Option<Vec<Text>>),
    /// A set: a table from each name to `true`, without a metatable.
    Set(&'a mut Abbreviations),
    Choice(&'a mut dyn Choice),
    Math(&'a mut HtmlMathMethod),
    Highlight(&'a mut WriterOptions),
    Variables(&'a mut TemplateContext),
    Template(&'a mut Option<Template>),
}

impl Parts {
    /// The option with a name of Lua.
    pub(super) fn slot(&mut self, key: &str) -> Option<Slot<'_>> {
        use Slot::{
            Choice, Flag, JsonText, Number, Numbers, OptionalNumber, OptionalText, Text, Texts,
        };
        Some(match &mut self.options {
            Options::Reader(o) => weavon_ast::match_name! { key,
                "abbreviations" => Slot::Set(&mut o.abbreviations),
                "columns" => Number(&mut o.columns),
                "default_image_extension" => Text(&mut o.default_image_extension),
                "extensions" => Slot::Extensions(&mut o.extensions, &mut self.extensions),
                "indented_code_classes" => Texts(&mut o.indented_code_classes),
                "standalone" => Flag(&mut o.standalone),
                "strip_comments" => Flag(&mut o.strip_comments),
                "tab_stop" => Number(&mut o.tab_stop),
                "track_changes" => Choice(&mut o.track_changes),
                _ => return None,
            },
            Options::Writer(o) => weavon_ast::match_name! { key,
                "chunk_template" => JsonText(&mut o.chunk_template),
                "cite_method" => Choice(&mut o.cite_method),
                "columns" => Number(&mut o.columns),
                "dpi" => Number(&mut o.dpi),
                "email_obfuscation" => Choice(&mut o.email_obfuscation),
                "epub_chapter_level" | "split_level" => Number(&mut o.split_level),
                "epub_fonts" => Texts(&mut o.epub_fonts),
                "epub_metadata" => OptionalText(&mut o.epub_metadata),
                "epub_subdirectory" => JsonText(&mut o.epub_subdirectory),
                "epub_title_page" => Flag(&mut o.epub_title_page),
                "extensions" => Slot::Extensions(&mut o.extensions, &mut self.extensions),
                "figure_caption_position" => Choice(&mut o.figure_caption_position),
                "highlight_method" => Slot::Highlight(o),
                "html_math_method" => Slot::Math(&mut o.html_math_method),
                "html_q_tags" => Flag(&mut o.html_q_tags),
                "identifier_prefix" => Text(&mut o.identifier_prefix),
                "incremental" => Flag(&mut o.incremental),
                "link_images" => Flag(&mut o.link_images),
                "list_of_figures" => Flag(&mut o.list_of_figures),
                "list_of_tables" => Flag(&mut o.list_of_tables),
                "list_tables" => Flag(&mut o.list_tables),
                "number_offset" => Numbers(&mut o.number_offset),
                "number_sections" => Flag(&mut o.number_sections),
                "prefer_ascii" => Flag(&mut o.prefer_ascii),
                "reference_doc" => OptionalText(&mut o.reference_doc),
                "reference_links" => Flag(&mut o.reference_links),
                "reference_location" => Choice(&mut o.reference_location),
                "section_divs" => Flag(&mut o.section_divs),
                "setext_headers" => Flag(&mut o.setext_headers),
                "slide_level" => OptionalNumber(&mut o.slide_level),
                "tab_stop" => Number(&mut o.tab_stop),
                "table_caption_position" => Choice(&mut o.table_caption_position),
                "table_of_contents" => Flag(&mut o.table_of_contents),
                "template" => Slot::Template(&mut o.template),
                "toc_depth" => Number(&mut o.toc_depth),
                "top_level_division" => Choice(&mut o.top_level_division),
                "variables" => Slot::Variables(&mut o.variables),
                "wrap_text" => Choice(&mut o.wrap_text),
                _ => return None,
            },
        })
    }

    /// The names of all options, in the order of the loop `pairs`.
    pub(super) fn names(&self) -> std::str::Split<'static, char> {
        match self.options {
            Options::Reader(_) => cold!(
                "abbreviations columns default_image_extension extensions \
                indented_code_classes standalone strip_comments tab_stop track_changes"
            ),
            Options::Writer(_) => cold!(
                "chunk_template cite_method columns dpi email_obfuscation epub_chapter_level \
                epub_fonts epub_metadata epub_subdirectory epub_title_page extensions \
                figure_caption_position highlight_method html_math_method html_q_tags \
                identifier_prefix incremental link_images list_of_figures list_of_tables \
                list_tables number_offset number_sections prefer_ascii reference_doc \
                reference_links reference_location section_divs setext_headers slide_level \
                split_level tab_stop table_caption_position table_of_contents template \
                toc_depth top_level_division variables wrap_text"
            ),
        }
        .split(' ')
    }

    pub(super) fn set(&mut self, cx: &Cx, key: &str, value: &Value) -> Peek<()> {
        let slot = self.slot(key).ok_or_else(unknown_property)?;
        slot.set(cx, value)
    }

    /// The text of `tostring`. A name between `<` and `>` stands for the value
    /// of that option.
    pub(super) fn show(&mut self, max_depth: usize) -> String {
        let form = match self.options {
            Options::Reader(_) => cold!(
                "ReaderOptions {readerExtensions = Extensions (fromList <extensions>), \
                readerStandalone = <standalone>, readerColumns = <columns>, \
                readerTabStop = <tab_stop>, \
                readerIndentedCodeClasses = <indented_code_classes>, \
                readerAbbreviations = fromList <abbreviations>, \
                readerDefaultImageExtension = <default_image_extension>, \
                readerTrackChanges = <track_changes>, \
                readerStripComments = <strip_comments>, readerTypstInputs = []}"
            ),
            Options::Writer(_) => cold!(
                "WriterOptions {writerTemplate = <template>, \
                writerVariables = Context {unContext = fromList []}, \
                writerTabStop = <tab_stop>, writerTableOfContents = <table_of_contents>, \
                writerListOfFigures = <list_of_figures>, writerListOfTables = <list_of_tables>, \
                writerIncremental = <incremental>, writerMathMethod = <html_math_method>, \
                writerNumberSections = <number_sections>, writerNumberOffset = <number_offset>, \
                writerSectionDivs = <section_divs>, \
                writerExtensions = Extensions (fromList <extensions>), \
                writerReferenceLinks = <reference_links>, writerDpi = <dpi>, \
                writerWrapText = <wrap_text>, writerColumns = <columns>, \
                writerEmailObfuscation = <email_obfuscation>, \
                writerIdentifierPrefix = <identifier_prefix>, writerCiteMethod = <cite_method>, \
                writerHtmlQTags = <html_q_tags>, writerSlideLevel = <slide_level>, \
                writerTopLevelDivision = <top_level_division>, \
                writerHighlightMethod = <highlight_method>, \
                writerSetextHeaders = <setext_headers>, writerListTables = <list_tables>, \
                writerEpubSubdirectory = <epub_subdirectory>, \
                writerEpubMetadata = <epub_metadata>, writerEpubFonts = <epub_fonts>, \
                writerEpubTitlePage = <epub_title_page>, writerSplitLevel = <split_level>, \
                writerChunkTemplate = PathTemplate {unPathTemplate = <chunk_template>}, \
                writerTOCDepth = <toc_depth>, writerReferenceDoc = <reference_doc>, \
                writerReferenceLocation = <reference_location>, \
                writerFigureCaptionPosition = <figure_caption_position>, \
                writerTableCaptionPosition = <table_caption_position>, \
                writerSyntaxMap = fromList [], writerPreferAscii = <prefer_ascii>, \
                writerLinkImages = <link_images>}"
            ),
        };
        let mut shown = String::new();
        for piece in form.split('>') {
            let (text, name) = piece.split_once('<').unwrap_or((piece, ""));
            shown.push_str(text);
            if let Some(slot) = self.slot(name) {
                shown.push_str(&slot.show(max_depth));
            }
        }
        shown
    }
}

impl Slot<'_> {
    pub(super) fn get(self, cx: &Cx) -> Peek<Value> {
        let lua = cx.lua;
        let texts = |items: &[Text]| push::list(lua, items, |lua, item| push::text(lua, item));
        Ok(match self {
            Slot::Flag(flag) => Value::Boolean(*flag),
            Slot::Number(number) => Value::Integer(*number),
            Slot::OptionalNumber(number) => number.map_or(Value::Nil, Value::Integer),
            Slot::Numbers(numbers) => {
                push::list(lua, numbers, |_, number| Ok(Value::Integer(*number)))?
            }
            Slot::Text(text) | Slot::JsonText(text) | Slot::OptionalText(Some(text)) => {
                push::text(lua, text)?
            }
            Slot::OptionalText(None) | Slot::Template(None) => Value::Nil,
            Slot::Texts(items) | Slot::Extensions(_, Some(items)) => texts(items)?,
            Slot::Extensions(extensions, None) => {
                let names = crate::formats::extension_names(*extensions);
                push::list(lua, &names, |lua, name| push::text(lua, name))?
            }
            Slot::Set(items) => {
                let table = lua.create_table()?;
                for item in items.iter() {
                    push::set_value(&table, item, Value::Boolean(true))?;
                }
                Value::Table(table)
            }
            Slot::Choice(choice) => {
                let (_, names) = choice.names();
                let name = names.split(' ').nth(choice.position());
                push::text(lua, name.unwrap_or_default())?
            }
            Slot::Math(method) => {
                let (name, _, url) = math_names(method);
                let Some(url) = url.filter(|url| !url.is_empty()) else {
                    return push::text(lua, name);
                };
                let table = lua.create_table()?;
                push::set_text(lua, &table, "method", name)?;
                push::set_text(lua, &table, "url", url)?;
                Value::Table(table)
            }
            Slot::Highlight(options) => match highlight(options) {
                Highlight::Name(name) => push::text(lua, name)?,
                Highlight::Style(style) => push_highlight_style(lua, &style)?,
            },
            Slot::Variables(context) => Value::Table(push_context(lua, context, 1, cx.max_depth)?),
            // Pandoc passes a compiled `Template` userdata (with partials already resolved).
            Slot::Template(Some(template)) => crate::template::userdata(lua, template.clone())?,
        })
    }

    fn show(self, max_depth: usize) -> String {
        let quote = |text: &Text| crate::show::show_text(text, max_depth);
        let list = |items: Vec<String>| join_text!("[", items.join(","), "]");
        match self {
            Slot::Flag(true) => "True".into(),
            Slot::Flag(false) => "False".into(),
            Slot::Number(number) => number.to_string(),
            Slot::OptionalNumber(Some(number)) => join_text!("Just ", number),
            Slot::OptionalNumber(None) | Slot::OptionalText(None) | Slot::Template(None) => {
                "Nothing".into()
            }
            Slot::Numbers(numbers) => list(numbers.iter().map(i64::to_string).collect()),
            Slot::Text(text) | Slot::JsonText(text) => quote(text),
            Slot::OptionalText(Some(text)) => join_text!("Just ", quote(text)),
            Slot::Texts(items) => list(items.iter().map(quote).collect()),
            Slot::Extensions(extensions, names) => {
                let mut shown = Vec::new();
                for name in crate::formats::extension_names(*extensions) {
                    shown.push(join_text!("Ext_", name));
                }
                for name in names.iter().flatten() {
                    if Extension::from_name(name).is_none() {
                        shown.push(say!("CustomExtension {}", quote(name)));
                    }
                }
                list(shown)
            }
            Slot::Set(items) => list(items.iter().map(|item| quote(&Text::from(item))).collect()),
            Slot::Choice(choice) => format!("{choice:?}"),
            Slot::Math(method) => match math_names(method) {
                (_, shown, Some(url)) => join_text!(shown, " ", quote(url)),
                (_, shown, None) => shown.into(),
            },
            Slot::Highlight(options) => {
                match (highlight_kind(options), &options.highlight_method) {
                    ("idiomatic", _) => "IdiomaticHighlighting".into(),
                    ("none", _) => "NoHighlighting".into(),
                    (_, HighlightMethod::Style(style)) => join_text!("Skylighting ", quote(style)),
                    _ => "DefaultHighlighting".into(),
                }
            }
            // The value of `writerVariables` is a fixed text.
            Slot::Variables(_) => String::new(),
            Slot::Template(Some(_)) => "Just (Template)".into(),
        }
    }

    fn set(self, cx: &Cx, value: &Value) -> Peek<()> {
        let text = || cx.text(value).map_err(PeekError::thrown);
        let texts = || cx.list(value, Cx::text).map_err(PeekError::thrown);
        match self {
            Slot::Flag(flag) => *flag = truthy(value),
            Slot::Number(number) => *number = cx.integral(value).map_err(PeekError::thrown)?,
            Slot::OptionalNumber(number) => *number = cx.integral(value).ok(),
            Slot::Numbers(numbers) => {
                *numbers = cx.list(value, Cx::integral).map_err(PeekError::thrown)?;
            }
            Slot::Text(slot) => *slot = text()?,
            Slot::JsonText(slot) => *slot = json_text(value)?,
            Slot::OptionalText(slot) => *slot = cx.text(value).ok(),
            Slot::Texts(slot) => *slot = texts()?,
            Slot::Extensions(extensions, names) => {
                let mut standard = Extensions::empty();
                let mut custom = Vec::new();
                for name in texts()? {
                    match Extension::from_name(&name) {
                        Some(extension) => standard.enable(extension),
                        None => custom.push(name),
                    }
                }
                custom.sort_cold();
                custom.dedup();
                let mut all = Vec::new();
                for name in crate::formats::extension_names(standard) {
                    all.push(Text::from(name));
                }
                all.append(&mut custom);
                *names = Some(all);
                *extensions = standard;
            }
            Slot::Set(items) => *items = text_set(cx, value)?,
            Slot::Choice(choice) => {
                let (label, names) = choice.names();
                let position = match value {
                    Value::String(name) => {
                        let name = name.as_bytes();
                        names
                            .split(' ')
                            .position(|known| *name == *known.as_bytes())
                    }
                    _ => None,
                };
                choice.set(position.ok_or_else(|| unknown_choice(label, value))?);
            }
            Slot::Math(method) => *method = math_method(cx, value)?,
            Slot::Highlight(options) => set_highlight(cx, options, value)?,
            Slot::Variables(context) => {
                *context =
                    crate::template::context(cx, value).map_err(PeekError::thrown_if_failure)?;
            }
            Slot::Template(template) => {
                *template = match crate::template::extract_template(cx, value) {
                    Err(error) if !error.is_failure() => return Err(error),
                    template => template.ok(),
                };
            }
        }
        Ok(())
    }
}

/// An option type with fixed names.
pub(super) trait Choice: Debug {
    /// The type in the error text of Pandoc, for example `Unknown wrap method
    /// "bad"`, and the names of the values. The first name of each value is the
    /// name that Lua reads. The names of all values repeat in the same order
    /// for the names that <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> also accepts as input.
    fn names(&self) -> (&'static str, &'static str);
    fn position(&self) -> usize;
    /// Sets the value of the name at `position`.
    fn set(&mut self, position: usize);
}

macro_rules! choices {
    ($($type:ident [$($value:ident)*] $label:literal $names:expr;)*) => {$(
        impl Choice for $type {
            fn names(&self) -> (&'static str, &'static str) {
                ($label, $names)
            }

            fn position(&self) -> usize {
                let values = [$($type::$value),*];
                values.iter().position(|value| value == self).unwrap_or_default()
            }

            fn set(&mut self, position: usize) {
                if let Some(value) = [$($type::$value),*].into_iter().cycle().nth(position) {
                    *self = value;
                }
            }
        }
    )*};
}

choices! {
    CaptionPosition [CaptionAbove CaptionBelow] "caption position" "above below";
    CiteMethod [Citeproc Natbib Biblatex] "citation method:" "citeproc natbib biblatex";
    ObfuscationMethod [NoObfuscation ReferenceObfuscation JavascriptObfuscation]
        "obfuscation method" "none references javascript";
    ReferenceLocation [EndOfBlock EndOfSection EndOfDocument] "reference location"
        cold!("end-of-block end-of-section end-of-document block section document");
    TopLevelDivision [TopLevelPart TopLevelChapter TopLevelSection TopLevelDefault]
        "top level division"
        cold!("top-level-part top-level-chapter top-level-section top-level-default part chapter section default");
    TrackChanges [AcceptChanges RejectChanges AllChanges] "track changes"
        cold!("accept-changes reject-changes all-changes accept reject all AcceptChanges RejectChanges AllChanges");
    WrapOption [WrapAuto WrapNone WrapPreserve] "wrap method"
        cold!("wrap-auto wrap-none wrap-preserve auto none preserve");
}

#[cold]
#[inline(never)]
fn unknown_choice(label: &str, value: &Value) -> PeekError {
    if label == "track changes" {
        return PeekError::throw("all choices failed".into());
    }
    let shown = match value {
        Value::String(text) => {
            let mut quoted = String::new();
            crate::json::write_string(&mut quoted, &text.text());
            quoted
        }
        Value::Integer(number) => number.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Boolean(on) => on.to_string(),
        other => json_kind(other).to_string(),
    };
    PeekError::throw(say!("failed to decode: Unknown {} {}", label, shown))
}

pub(super) fn unknown_property() -> PeekError {
    PeekError::throw(cold!("Cannot set unknown property.").into())
}

fn truthy(value: &Value) -> bool {
    !matches!(value, Value::Nil | Value::Boolean(false))
}

fn text_set(cx: &Cx, value: &Value) -> Peek<Abbreviations> {
    let Value::Table(set) = value else {
        return Err(PeekError::throw(say!(
            "{}\n\twhile retrieving Set",
            mismatch(cx.lua, "table", value).text()
        )));
    };
    let mut items = Vec::new();
    for pair in set.pairs::<Value, Value>() {
        let (item, member) = pair?;
        if truthy(&member) {
            items.push(cx.text(&item).map_err(PeekError::thrown)?);
        }
    }
    Ok(items.into_iter().collect())
}

fn json_text(value: &Value) -> Peek<Text> {
    match value {
        Value::String(text) => Ok(text.text()),
        other => Err(PeekError::throw(say!(
            "failed to decode: parsing Text failed, expected String, but encountered {}",
            json_kind(other)
        ))),
    }
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Integer(_) | Value::Number(_) => "Number",
        Value::Boolean(_) => "Boolean",
        Value::Table(_) => "Object",
        _ => "Null",
    }
}

/// The name of a math method in Lua and in the text of `tostring`, and its URL.
fn math_names(method: &HtmlMathMethod) -> (&'static str, &'static str, Option<&Text>) {
    match method {
        HtmlMathMethod::PlainMath => ("plain", "PlainMath", None),
        HtmlMathMethod::WebTex(url) => ("webtex", "WebTeX", Some(url)),
        HtmlMathMethod::GladTex => ("gladtex", "GladTeX", None),
        HtmlMathMethod::MathMl => ("mathml", "MathML", None),
        HtmlMathMethod::MathJax(url) => ("mathjax", "MathJax", Some(url)),
        HtmlMathMethod::KaTex(url) => ("katex", "KaTeX", Some(url)),
        HtmlMathMethod::MathSvg => ("mathsvg", "MathSVG", None),
    }
}

/// Reads a math method. `mathsvg` is a native method: it needs native mode
/// and no URL. In compatibility mode it gives the error of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->,
/// which shows each value that is not a method as JSON.
fn math_method(cx: &Cx, value: &Value) -> Peek<HtmlMathMethod> {
    if let Some(method) = known_math_method(cx, value)? {
        return Ok(method);
    }
    let shown = crate::json::encode_to_string(cx, value)?;
    Err(PeekError::throw(say!(
        "failed to decode: Unknown HTML math method {}",
        shown
    )))
}

fn known_math_method(cx: &Cx, value: &Value) -> Peek<Option<HtmlMathMethod>> {
    let (name, given) = match value {
        Value::Table(table) => {
            let Value::String(method) = push::raw_get_value(table, "method")? else {
                return Ok(None);
            };
            let url = match push::raw_get_value(table, "url")? {
                Value::Nil => None,
                Value::String(url) => Some(url.text()),
                _ => return Ok(None),
            };
            (method.text(), url)
        }
        Value::String(name) => (name.text(), None),
        _ => return Ok(None),
    };
    let url = given.unwrap_or_else(|| {
        HtmlMathMethod::default_url(&name)
            .unwrap_or_default()
            .into()
    });
    Ok(match name.as_str() {
        "plain" => Some(HtmlMathMethod::PlainMath),
        "mathml" => Some(HtmlMathMethod::MathMl),
        "gladtex" => Some(HtmlMathMethod::GladTex),
        "webtex" => Some(HtmlMathMethod::WebTex(url)),
        "mathjax" => Some(HtmlMathMethod::MathJax(url)),
        "katex" => Some(HtmlMathMethod::KaTex(url)),
        "mathsvg" if url.is_empty() && is_native(cx) => Some(HtmlMathMethod::MathSvg),
        _ => None,
    })
}

/// Returns `true` when the run is in native mode. A state outside a run
/// counts as compatibility mode.
fn is_native(cx: &Cx) -> bool {
    cx.lua
        .app_data_ref::<Budget>()
        .is_some_and(|budget| budget.compat.is_native())
}

/// A highlighting method in its Lua form: a name, or a table with the style.
enum Highlight<'a> {
    Name(&'a str),
    Style(Box<Style>),
}

fn highlight_kind(options: &WriterOptions) -> &'static str {
    match options.highlight_method {
        _ if options.listings => "idiomatic",
        HighlightMethod::Idiomatic => "idiomatic",
        HighlightMethod::None => "none",
        _ if options.highlight_style.is_none() => "none",
        _ => "default",
    }
}

fn highlight(options: &WriterOptions) -> Highlight<'_> {
    let kind = highlight_kind(options);
    let style = match &options.highlight_method {
        HighlightMethod::Style(style) => Some(style),
        _ => (options.highlight_style.as_ref())
            .filter(|style| *style != "pygments" && *style != "default"),
    };
    let Some(style) = style.filter(|_| kind == "default") else {
        return Highlight::Name(kind);
    };
    let theme = options.highlight_theme.as_ref();
    theme
        .and_then(|loaded| std::str::from_utf8(&loaded.bytes).ok())
        .and_then(|json| Style::from_json(json).ok())
        .or_else(|| Style::builtin(style))
        .map_or(Highlight::Name(style), |style| {
            Highlight::Style(Box::new(style))
        })
}

fn set_highlight(cx: &Cx, options: &mut WriterOptions, value: &Value) -> Peek<()> {
    let (method, style, theme) = match value {
        Value::String(name) if name.as_bytes() == b"default" => {
            let style = Text::from("pygments");
            (HighlightMethod::Default, Some(style), None)
        }
        Value::String(name) if name.as_bytes() == b"none" => (HighlightMethod::None, None, None),
        Value::String(name) if name.as_bytes() == b"idiomatic" => {
            (HighlightMethod::Idiomatic, None, None)
        }
        Value::Table(_) => {
            let json = crate::json::encode_to_string(cx, value)?;
            let style = Style::from_json(&json)
                .map_err(|error| PeekError::throw(say!("failed to decode: {}", error)))?;
            // A style table that Lua read and did not change keeps the name of
            // its style.
            if matches!(highlight(options), Highlight::Style(current) if *current == style) {
                return Ok(());
            }
            let label = Text::from("custom.theme");
            let theme = LoadedFile {
                path: label.clone(),
                bytes: std::sync::Arc::from(json.into_bytes()),
            };
            let method = HighlightMethod::Style(label.clone());
            (method, Some(label), Some(theme))
        }
        value => {
            return Err(PeekError::throw(say!(
                "failed to decode: Unknown highlighting method {}",
                cx.text(value).unwrap_or_else(|_| json_kind(value).into())
            )));
        }
    };
    options.listings = matches!(method, HighlightMethod::Idiomatic);
    options.highlight_method = method;
    options.highlight_style = style;
    options.highlight_theme = theme;
    Ok(())
}

fn push_highlight_style(lua: &Lua, style: &Style) -> Peek<Value> {
    let table = lua.create_table()?;
    let set_colors = |table: &Table, colors: &[(&str, Option<Color>)]| -> Peek<()> {
        for (name, color) in colors {
            let color = match color {
                Some(color) => push::text(lua, &color.to_string())?,
                None => crate::json::null(),
            };
            push::set_value(table, name, color)?;
        }
        Ok(())
    };
    let colors = [
        ("text-color", style.default_color),
        ("background-color", style.background_color),
        ("line-number-color", style.line_number_color),
        (
            "line-number-background-color",
            style.line_number_background_color,
        ),
    ];
    set_colors(&table, &colors)?;
    let styles = lua.create_table()?;
    for (token, style) in style.token_styles.iter() {
        let entry = lua.create_table()?;
        let colors = [
            ("text-color", style.color),
            ("background-color", style.background),
        ];
        set_colors(&entry, &colors)?;
        let flags = [
            ("bold", style.bold),
            ("italic", style.italic),
            ("underline", style.underline),
        ];
        for (name, flag) in flags {
            push::set_value(&entry, name, Value::Boolean(flag))?;
        }
        push::set_value(&styles, token.name(), Value::Table(entry))?;
    }
    push::set_value(&table, "text-styles", Value::Table(styles))?;
    Ok(Value::Table(table))
}

/// Converts a template value to Lua. The depth limit applies to lists and maps.
fn push_template_value(lua: &Lua, value: &Val, level: usize, max_depth: usize) -> Peek<Value> {
    Ok(match value {
        Val::Simple(doc) => {
            crate::layout::userdata(lua, doc.as_layout().clone()).map_err(PeekError::thrown)?
        }
        Val::List(items) => {
            let level = inner_level(level, max_depth)?;
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                values.push(push_template_value(lua, item, level, max_depth)?);
            }
            Value::Table(push::seq(lua, values)?)
        }
        Val::Map(context) => Value::Table(push_context(
            lua,
            context,
            inner_level(level, max_depth)?,
            max_depth,
        )?),
        Val::Bool(value) => Value::Boolean(*value),
        Val::Null => Value::Nil,
    })
}

fn inner_level(level: usize, max_depth: usize) -> Peek<usize> {
    if level >= max_depth {
        return Err(PeekError::throw(crate::peek::depth_message(max_depth)));
    }
    crate::bridge::ensure_stack(0)?;
    Ok(level + 1)
}

pub(super) fn push_context(
    lua: &Lua,
    context: &TemplateContext,
    level: usize,
    max_depth: usize,
) -> Peek<Table> {
    let table = crate::template::context_table(lua)?;
    for (name, value) in &context.0 {
        push::set_value(
            &table,
            name.as_str(),
            push_template_value(lua, value, level, max_depth)?,
        )?;
    }
    Ok(table)
}
