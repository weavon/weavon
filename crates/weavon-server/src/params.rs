use weavon_core::shared::{IntoText as _, is_haskell_alphanum};

use weavon_ast::json::{JsonKind, JsonValue, JsonWriter};
use weavon_ast::{Meta, SortCold as _, Text};
use weavon_core::{
    CaptionPosition, CiteMethod, HighlightMethod, HtmlMathMethod, ObfuscationMethod, ReaderOptions,
    ReferenceLocation, TopLevelDivision, TrackChanges, WrapOption, WriterOptions,
};

pub(crate) struct Params<'a> {
    pub text: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub template: Option<&'a str>,
    pub variables: Option<JsonValue<'a>>,
    pub metadata: Meta,
    pub files: Vec<(&'a str, &'a str)>,
    pub resource_path: Option<Vec<String>>,
    pub abbreviations: Option<&'a str>,
    pub preserve_tabs: bool,
    pub embed_resources: bool,
    pub citeproc: bool,
    pub reader: ReaderOptions,
    pub writer: WriterOptions,
}

impl<'a> Params<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            from: "markdown",
            to: "html",
            template: None,
            variables: None,
            metadata: Meta::default(),
            files: Vec::new(),
            resource_path: None,
            abbreviations: None,
            preserve_tabs: false,
            embed_resources: false,
            citeproc: false,
            reader: ReaderOptions::default(),
            writer: WriterOptions::default(),
        }
    }

    #[inline(never)]
    pub(crate) fn parse(value: JsonValue<'a>, path: &str) -> Result<Self, String> {
        if !value.is_object() {
            return Err(expected_error(
                path,
                "parsing Params failed, ",
                "Object",
                value,
            ));
        }
        let values = sorted_entries(value);
        let fields = Fields {
            values: &values,
            path,
        };
        fields
            .source()
            .and_then(|text| Self::with_fields(text, &fields))
            .map_err(|error| first_error(&fields, error))
    }

    fn with_fields(text: &'a str, fields: &Fields<'a, '_, '_>) -> Result<Self, String> {
        let mut params = Self::new(text);
        params.from = fields.text("from")?.unwrap_or(params.from);
        params.to = fields.text("to")?.unwrap_or(params.to);
        params.template = fields.str_field("template")?;
        params.variables = fields.object("variables", "Expecting MapVal")?;
        params.metadata = fields.metadata()?;
        params.files = fields.files()?;
        params.resource_path = fields.list("resource-path", |value, path| {
            string(value, path, "").map(str::to_owned)
        })?;
        params.abbreviations = fields.str_field("abbreviations")?;
        params.preserve_tabs = fields.flag("preserve-tabs")?;
        let self_contained = fields.flag("self-contained")?;
        params.embed_resources = fields
            .bool_field("embed-resources")?
            .unwrap_or(self_contained);
        params.citeproc = fields.flag("citeproc")?;
        // There is only one source per request, so file scope cannot split it.
        fields.flag("file-scope")?;
        fields.validate_ignored()?;
        params.reader = fields.reader()?;
        params.writer = fields.writer()?;
        Ok(params)
    }
}

/// The entries of an object as `aeson` keeps them: in the order of the keys, and
/// with the first of equal keys.
pub(crate) fn sorted_entries(object: JsonValue<'_>) -> Vec<(&str, JsonValue<'_>)> {
    let mut entries: Vec<_> = object.entries().collect();
    entries.sort_cold_by_key(|&(key, _)| key);
    entries.dedup_by_key(|&mut (key, _)| key);
    entries
}

/// Returns the error of the field that Pandoc checks first. `error` is the error
/// of one of the fields.
#[cold]
#[inline(never)]
fn first_error(fields: &Fields<'_, '_, '_>, error: String) -> String {
    const ORDER: &str = "tab-stop preserve-tabs standalone from to table-of-contents list-of-figures \
        list-of-tables shift-heading-level-by template variables metadata output-file input-files \
        number-sections number-offset section-divs incremental self-contained embed-resources \
        link-images html-q-tags syntax-highlighting top-level-division abbreviations reference-doc \
        epub-subdirectory epub-metadata epub-fonts epub-cover-image epub-title-page toc-depth \
        dump-args ignore-args verbosity trace log-file fail-if-warnings reference-links \
        reference-location figure-caption-position table-caption-position dpi wrap columns filters \
        email-obfuscation identifier-prefix indented-code-classes data-dir cite-method pdf-engine \
        pdf-engine-opts slide-level setext-headers list-tables ascii default-image-extension \
        extract-media track-changes file-scope title-prefix css ipynb-output include-before-body \
        include-after-body include-in-header resource-path request-headers no-check-certificate eol \
        strip-comments csl bibliography sandbox text files citeproc";
    ORDER
        .split(' ')
        .find_map(|name| {
            if name == "text" {
                return fields.source().err();
            }
            let field = fields.values.iter().find(|(key, _)| *key == name)?;
            let alone = Fields {
                values: std::slice::from_ref(field),
                path: fields.path,
            };
            Params::with_fields("", &alone).err()
        })
        .unwrap_or(error)
}

/// The error text of the server for `error`, the error of a decoder that read
/// `root` from its own text. The path of the error comes after `path`. The
/// decoder names an entry of an object by its place, and the server by its key.
fn error_at(path: &str, root: JsonValue<'_>, error: &str) -> String {
    let Some(mut rest) = error.strip_prefix("Error in $") else {
        return say!("Error in {}: {}", path, error);
    };
    let mut path = path.to_owned();
    let mut value = Some(root);
    loop {
        if let Some((index, after)) = rest
            .strip_prefix('[')
            .and_then(|rest| rest.split_once(']'))
            .and_then(|(index, after)| Some((index.parse::<usize>().ok()?, after)))
        {
            if let Some(object) = value.filter(JsonValue::is_object) {
                let Some((key, item)) = object.entries().nth(index) else {
                    break;
                };
                path = path_key(&path, key);
                value = Some(item);
                rest = after.strip_prefix("[1]").unwrap_or(after);
            } else {
                path = weavon_ast::join_text!(path, "[", index, "]");
                value = value.and_then(|value| value.items().nth(index));
                rest = after;
            }
        } else if let Some(after) = rest.strip_prefix(".c") {
            path.push_str(".c");
            value = value.and_then(|value| value.lookup("c"));
            rest = after;
        } else {
            break;
        }
    }
    weavon_data::concat3("Error in ", &path, rest)
}

struct Fields<'a, 'm, 'p> {
    values: &'m [(&'a str, JsonValue<'a>)],
    path: &'p str,
}

impl<'a> Fields<'a, '_, '_> {
    /// The input text of the request.
    fn source(&self) -> Result<&'a str, String> {
        let (_, text) = self
            .values
            .iter()
            .find(|(key, _)| *key == "text")
            .ok_or_else(|| say!("Error in {}: key \"text\" not found", self.path))?;
        string(*text, &self.path("text"), "parsing Text failed, ")
    }

    fn path(&self, key: &str) -> String {
        path_key(self.path, key)
    }

    #[inline(never)]
    fn value(&self, key: &str) -> Option<JsonValue<'a>> {
        self.values
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
            .filter(|value| !value.is_null())
    }

    #[inline(never)]
    fn str_field(&self, key: &str) -> Result<Option<&'a str>, String> {
        self.value(key)
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| self.type_error(key, "String", value))
            })
            .transpose()
    }

    #[inline(never)]
    fn bool_field(&self, key: &str) -> Result<Option<bool>, String> {
        self.value(key)
            .map(|value| {
                value
                    .as_bool()
                    .ok_or_else(|| self.type_error(key, "Bool", value))
            })
            .transpose()
    }

    #[inline(never)]
    fn text(&self, key: &str) -> Result<Option<&'a str>, String> {
        self.value(key)
            .map(|value| string(value, &self.path(key), "parsing Text failed, "))
            .transpose()
    }

    #[inline(never)]
    fn integer(&self, key: &str) -> Result<Option<i64>, String> {
        self.value(key)
            .map(|value| integer(value, &self.path(key)))
            .transpose()
    }

    #[inline(never)]
    fn array_entries(
        &self,
        key: &str,
    ) -> Result<Option<(String, weavon_ast::json::JsonItems<'a>)>, String> {
        let Some(value) = self.value(key) else {
            return Ok(None);
        };
        let path = self.path(key);
        let values = value
            .as_array()
            .ok_or_else(|| expected_error(&path, "parsing [] failed, ", "Array", value))?;
        Ok(Some((path, values)))
    }

    fn list<T>(
        &self,
        key: &str,
        parse: impl Fn(JsonValue<'a>, &str) -> Result<T, String>,
    ) -> Result<Option<Vec<T>>, String> {
        let Some((path, values)) = self.array_entries(key)? else {
            return Ok(None);
        };
        let mut out = Vec::new();
        for (i, value) in values.enumerate() {
            out.push(parse(value, &weavon_ast::join_text!(path, "[", i, "]"))?);
        }
        Ok(Some(out))
    }

    #[cold]
    #[inline(never)]
    fn type_error(&self, key: &str, expected: &str, value: JsonValue<'_>) -> String {
        expected_error(&self.path(key), "", expected, value)
    }

    #[inline(never)]
    fn flag(&self, key: &str) -> Result<bool, String> {
        Ok(self.bool_field(key)?.unwrap_or(false))
    }

    #[inline(never)]
    fn apply_flags(&self, flags: &mut [(&str, &mut bool)]) -> Result<(), String> {
        for (key, slot) in flags {
            **slot = self.flag(key)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn apply_integers(&self, ints: &mut [(&str, &mut i64)]) -> Result<(), String> {
        for (key, slot) in ints {
            if let Some(v) = self.integer(key)? {
                **slot = v;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn object(&self, key: &str, diagnostic: &str) -> Result<Option<JsonValue<'a>>, String> {
        self.value(key)
            .map(|value| {
                if value.is_object() {
                    Ok(value)
                } else {
                    let path = self.path(key);
                    if key == "variables" {
                        Err(say!("Error in {}: {}", &path, diagnostic))
                    } else {
                        Err(expected_error(
                            &path,
                            &weavon_data::concat2(diagnostic, ", "),
                            "Object",
                            value,
                        ))
                    }
                }
            })
            .transpose()
    }

    #[inline(never)]
    fn validate_ignored(&self) -> Result<(), String> {
        for key in [
            "output-file",
            "epub-subdirectory",
            "epub-metadata",
            "epub-cover-image",
            "log-file",
            "data-dir",
            "pdf-engine",
            "extract-media",
            "csl",
        ] {
            self.str_field(key)?;
        }
        for key in [
            "fail-if-warnings",
            "list-of-figures",
            "list-of-tables",
            "epub-title-page",
            "dump-args",
            "ignore-args",
            "trace",
            "no-check-certificate",
            "sandbox",
        ] {
            self.flag(key)?;
        }
        for key in [
            "input-files",
            "include-before-body",
            "include-after-body",
            "include-in-header",
            "epub-fonts",
            "pdf-engine-opts",
            "css",
            "bibliography",
        ] {
            self.list(key, |value, path| string(value, path, ""))?;
        }
        self.text("title-prefix")?;
        self.integer("shift-heading-level-by")?;
        if self.integer("split-level").is_err() {
            self.integer("epub-chapter-level")?;
        }
        self.list("request-headers", |value, path| {
            let text = value.to_compact_json();
            weavon_ast::json::value_from_json::<(Text, Text)>(&text)
                .map_err(|error| error_at(path, value, &error.to_string()))
        })?;
        if let Some(value) = self.value("verbosity")
            && !matches!(value.as_str(), Some("ERROR" | "WARNING" | "INFO"))
        {
            return Err(say!("Error in {}: mzero", &self.path("verbosity")));
        }
        self.constructor(
            "ipynb-output",
            "IpynbOutput",
            &["IpynbOutputAll", "IpynbOutputNone", "IpynbOutputBest"],
        )?;
        self.list("filters", |value, path| {
            let valid = value.is_string()
                || value
                    .lookup("type")
                    .and_then(|v| v.as_str())
                    .is_some_and(|kind| {
                        kind == "citeproc"
                            || matches!(kind, "lua" | "json")
                                && value.lookup("path").is_some_and(|v| v.is_string())
                    });
            if valid {
                Ok(())
            } else {
                Err(expected_error(
                    path,
                    "parsing Filter failed, ",
                    "String",
                    value,
                ))
            }
        })?;
        self.constructor("eol", "LineEnding", &["lf", "crlf", "native"])
    }

    /// Checks a field whose value is the name of a constructor of `kind`.
    fn constructor(&self, key: &str, kind: &str, names: &[&str]) -> Result<(), String> {
        let Some(value) = self.value(key) else {
            return Ok(());
        };
        let (expected, got) = match value.as_str() {
            Some(name) if names.contains(&name) => return Ok(()),
            Some(name) => (cold!("a String with the tag of a constructor"), name),
            None => ("String", value.type_name()),
        };
        Err(say!(
            "Error in {}: When parsing Text.Pandoc.App.Opt.{} expected {} but got {}.",
            &self.path(key),
            kind,
            expected,
            got
        ))
    }

    #[inline(never)]
    fn files(&self) -> Result<Vec<(&'a str, &'a str)>, String> {
        let path = self.path("files");
        let Some(object) = self.object("files", "parsing Map failed")? else {
            return Ok(Vec::new());
        };
        let mut out: Vec<(&'a str, &'a str)> = Vec::new();
        for (name, value) in sorted_entries(object) {
            out.push((
                name,
                string(value, &path_key(&path, name), "parsing Blob failed, ")?,
            ));
        }
        Ok(out)
    }

    /// Reads an object, or an array of pairs of a key and a value.
    #[inline(never)]
    fn metadata(&self) -> Result<Meta, String> {
        let Some(value) = self.value("metadata") else {
            return Ok(Meta::default());
        };
        let mut writer = JsonWriter::new();
        writer.aeson_value(value);
        let text = writer.into_string();
        weavon_ast::json::value_from_json_with_limit(&text, 64).map_err(|error| {
            let path = self.path("metadata");
            let error = error.to_string();
            weavon_ast::json::parse_value(&text, 64).map_or_else(
                |_| say!("Error in {}: {}", &path, &error),
                |tape| error_at(&path, tape.root(), &error),
            )
        })
    }

    #[cold]
    #[inline(never)]
    fn choice_error(&self, key: &str, error: &str, value: JsonValue<'_>) -> String {
        say!(
            "Error in {}: {} {}",
            &self.path(key),
            error,
            &value.to_compact_json()
        )
    }

    #[inline(never)]
    fn choice_index(
        &self,
        key: &str,
        error: &str,
        names: &[&str],
    ) -> Result<Option<usize>, String> {
        let Some(value) = self.value(key) else {
            return Ok(None);
        };
        names
            .iter()
            .position(|name| Some(*name) == value.as_str())
            .map(Some)
            .ok_or_else(|| self.choice_error(key, error, value))
    }

    #[inline(never)]
    fn reader(&self) -> Result<ReaderOptions, String> {
        let mut options = ReaderOptions::default();
        self.apply_flags(&mut [
            ("standalone", &mut options.standalone),
            ("strip-comments", &mut options.strip_comments),
        ])?;
        self.apply_integers(&mut [
            ("tab-stop", &mut options.tab_stop),
            ("columns", &mut options.columns),
        ])?;
        options.indented_code_classes = self
            .list("indented-code-classes", |value, path| {
                string(value, path, "parsing Text failed, ").map(weavon::ast::Text::new)
            })?
            .unwrap_or_default();
        options.default_image_extension = self
            .str_field("default-image-extension")?
            .map(Into::into)
            .unwrap_or_default();
        if let Some(idx) = self.choice_index(
            "track-changes",
            cold!("Unknown track changes method"),
            &["accept", "reject", "all"],
        )? {
            options.track_changes = [
                TrackChanges::AcceptChanges,
                TrackChanges::RejectChanges,
                TrackChanges::AllChanges,
            ][idx];
        }
        Ok(options)
    }

    #[inline(never)]
    fn caption(&self, key: &str, default: CaptionPosition) -> Result<CaptionPosition, String> {
        match self.choice_index(key, cold!("Unknown caption position"), &["above", "below"])? {
            Some(0) => Ok(CaptionPosition::CaptionAbove),
            Some(_) => Ok(CaptionPosition::CaptionBelow),
            None => Ok(default),
        }
    }

    #[inline(never)]
    fn math_method(&self) -> HtmlMathMethod {
        let Some(value) = self.value("html-math-method") else {
            return HtmlMathMethod::default();
        };
        if value
            .lookup("url")
            .is_some_and(|url| !url.is_string() && !url.is_null())
        {
            return HtmlMathMethod::default();
        }
        let method = value
            .as_str()
            .or_else(|| value.lookup("method").and_then(|v| v.as_str()));
        let url = value.lookup("url").and_then(|v| v.as_str());
        match method {
            Some("plain") => HtmlMathMethod::PlainMath,
            Some("gladtex") => HtmlMathMethod::GladTex,
            Some("mathjax") => HtmlMathMethod::MathJax(
                url.unwrap_or(HtmlMathMethod::DEFAULT_MATHJAX_URL)
                    .into_text(),
            ),
            Some("webtex") => HtmlMathMethod::WebTex(
                url.unwrap_or(HtmlMathMethod::DEFAULT_WEBTEX_URL)
                    .into_text(),
            ),
            Some("katex") => {
                HtmlMathMethod::KaTex(url.unwrap_or(HtmlMathMethod::DEFAULT_KATEX_URL).into_text())
            }
            _ => HtmlMathMethod::default(),
        }
    }

    #[inline(never)]
    fn writer(&self) -> Result<WriterOptions, String> {
        let mut options = WriterOptions::default();
        self.apply_flags(&mut [
            ("table-of-contents", &mut options.table_of_contents),
            ("number-sections", &mut options.number_sections),
            ("section-divs", &mut options.section_divs),
            ("incremental", &mut options.incremental),
            ("html-q-tags", &mut options.html_q_tags),
            ("reference-links", &mut options.reference_links),
            ("ascii", &mut options.prefer_ascii),
            ("link-images", &mut options.link_images),
        ])?;
        options.setext_headers = self
            .bool_field("setext-headers")?
            .unwrap_or(options.setext_headers);
        options.reference_doc = self.str_field("reference-doc")?.map(Into::into);
        self.apply_integers(&mut [
            ("dpi", &mut options.dpi),
            ("columns", &mut options.columns),
            ("tab-stop", &mut options.tab_stop),
            ("toc-depth", &mut options.toc_depth),
        ])?;
        options.figure_caption_position =
            self.caption("figure-caption-position", options.figure_caption_position)?;
        options.table_caption_position =
            self.caption("table-caption-position", options.table_caption_position)?;
        options.list_tables = self.flag("list-tables")?;
        options.html_math_method = self.math_method();
        options.slide_level = self.integer("slide-level")?;
        options.number_offset = self
            .list("number-offset", integer)?
            .unwrap_or(options.number_offset);
        options.identifier_prefix = self
            .str_field("identifier-prefix")?
            .map(Into::into)
            .unwrap_or_default();
        if let Some(idx) = self.choice_index(
            "wrap",
            cold!("Unknown wrap method"),
            &["auto", "none", "preserve"],
        )? {
            options.wrap_text = [
                WrapOption::WrapAuto,
                WrapOption::WrapNone,
                WrapOption::WrapPreserve,
            ][idx];
        }
        if let Some(idx) = self.choice_index(
            "cite-method",
            cold!("Unknown citation method:"),
            &["citeproc", "natbib", "biblatex"],
        )? {
            options.cite_method = [
                CiteMethod::Citeproc,
                CiteMethod::Natbib,
                CiteMethod::Biblatex,
            ][idx];
        }
        if let Some(idx) = self.choice_index(
            "email-obfuscation",
            cold!("Unknown obfuscation method"),
            &["none", "references", "javascript"],
        )? {
            options.email_obfuscation = [
                ObfuscationMethod::NoObfuscation,
                ObfuscationMethod::ReferenceObfuscation,
                ObfuscationMethod::JavascriptObfuscation,
            ][idx];
        }
        if let Some(idx) = self.choice_index(
            "top-level-division",
            cold!("Unknown top level division"),
            &["default", "part", "chapter", "section"],
        )? {
            options.top_level_division = [
                TopLevelDivision::TopLevelDefault,
                TopLevelDivision::TopLevelPart,
                TopLevelDivision::TopLevelChapter,
                TopLevelDivision::TopLevelSection,
            ][idx];
        }
        if let Some(idx) = self.choice_index(
            "reference-location",
            cold!("Unknown reference location"),
            &["block", "section", "document"],
        )? {
            options.reference_location = [
                ReferenceLocation::EndOfBlock,
                ReferenceLocation::EndOfSection,
                ReferenceLocation::EndOfDocument,
            ][idx];
        }
        if let Some(style) = self.text("syntax-highlighting")? {
            options.listings = style == "idiomatic";
            (options.highlight_method, options.highlight_style) = match style {
                "default" => (HighlightMethod::Default, Some("pygments".into_text())),
                "none" => (HighlightMethod::None, None),
                "idiomatic" => (HighlightMethod::Idiomatic, None),
                style => (
                    HighlightMethod::Style(style.into_text()),
                    Some(if style.ends_with(".theme") {
                        style.into_text()
                    } else {
                        style.to_ascii_lowercase().into()
                    }),
                ),
            };
        }
        Ok(options)
    }
}

#[cold]
#[inline(never)]
fn expected_error(path: &str, prefix: &str, expected: &str, value: JsonValue<'_>) -> String {
    say!(
        "Error in {}: {}expected {}, but encountered {}",
        path,
        prefix,
        expected,
        value.type_name()
    )
}

#[inline(never)]
fn string<'a>(value: JsonValue<'a>, path: &str, prefix: &str) -> Result<&'a str, String> {
    value
        .as_str()
        .ok_or_else(|| expected_error(path, prefix, "String", value))
}

#[inline(never)]
fn integer(value: JsonValue<'_>, path: &str) -> Result<i64, String> {
    if let Some(integer) = value.as_i64() {
        return Ok(integer);
    }
    let JsonKind::Number(raw) = value.kind() else {
        return Err(expected_error(
            path,
            "parsing Int failed, ",
            "Number",
            value,
        ));
    };
    if let Ok(number) = raw.parse::<f64>()
        && number.fract() == 0.0
        && number >= i64::MIN as f64
        && number < -(i64::MIN as f64)
    {
        Ok(number as i64)
    } else {
        Err(say!(
            "Error in {}: parsing Int failed, value is either floating or will cause over or underflow {}",
            path,
            raw
        ))
    }
}

fn path_key(path: &str, key: &str) -> String {
    if key.starts_with(|c: char| is_haskell_alphanum(c) && !c.is_numeric())
        && key.chars().all(is_haskell_alphanum)
    {
        weavon_ast::join_text!(path, ".", key)
    } else {
        let escaped = key.replace('\\', "\\\\").replace('\'', "\\'");
        weavon_ast::join_text!(path, "['", escaped, "']")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_options_reach_the_writer() -> Result<(), String> {
        let tape = weavon_ast::json::parse_value(
            r#"{
                "text":"", "dpi":144, "setext-headers":true, "ascii":true,
                "table-caption-position":"below", "figure-caption-position":"above",
                "syntax-highlighting":"idiomatic",
                "html-math-method":{"method":"webtex", "url":"images/"}
            }"#,
            128,
        )
        .map_err(|e| e.to_string())?;
        let writer = Params::parse(tape.root(), "$")?.writer;
        assert_eq!(writer.dpi, 144);
        assert!(writer.setext_headers && writer.prefer_ascii && writer.listings);
        assert_eq!(writer.table_caption_position, CaptionPosition::CaptionBelow);
        assert_eq!(
            writer.figure_caption_position,
            CaptionPosition::CaptionAbove
        );
        assert_eq!(
            writer.html_math_method,
            HtmlMathMethod::WebTex("images/".into())
        );
        Ok(())
    }

    fn error(json: &str) -> String {
        let tape = weavon_ast::json::parse_value(json, 128).unwrap();
        Params::parse(tape.root(), "$").err().unwrap()
    }

    #[test]
    fn a_metadata_error_names_the_key_or_the_place_of_the_value() {
        let value = "parsing MetaValue failed, expected Object, but encountered";
        for (metadata, expected) in [
            (r#"{"title":"T"}"#, format!(".title: {value} String")),
            (r#"{"z":1,"a":"b"}"#, format!(".a: {value} String")),
            (r#"{"a b":"c"}"#, format!("['a b']: {value} String")),
            (r#"{"a_b":1}"#, format!("['a_b']: {value} Number")),
            (r#"{"\u00e9":1}"#, format!(".\u{e9}: {value} Number")),
            (
                r#"{"m":{"t":"MetaList","c":[{"t":"MetaMap","c":{"z":1,"b":2}}]}}"#,
                format!(".m.c[0].c.b: {value} Number"),
            ),
            (
                r#"{"m":{"t":"MetaMap","c":[["k","v"]]}}"#,
                format!(".m.c[0][1]: {value} String"),
            ),
            (r#"[["a",1]]"#, format!("[0][1]: {value} Number")),
            (
                r#"["a"]"#,
                "[0]: parsing (a, b) failed, expected Array, but encountered String".into(),
            ),
            (
                "1",
                ": parsing Map ~Text failed, expected Object, but encountered Number".into(),
            ),
        ] {
            let body = format!(r#"{{"text":"x","metadata":{metadata}}}"#);
            assert_eq!(error(&body), format!("Error in $.metadata{expected}"));
        }
    }

    #[test]
    fn metadata_has_the_order_of_an_array_and_sorted_keys_of_an_object() {
        let keys = |metadata: &str| {
            let body = format!(r#"{{"text":"x","metadata":{metadata}}}"#);
            let tape = weavon_ast::json::parse_value(&body, 128).unwrap();
            let meta = Params::parse(tape.root(), "$").ok().unwrap().metadata;
            let entries = meta.0.iter().map(|(key, value)| match value {
                weavon_ast::MetaValue::MetaBool(flag) => format!("{key}={flag}"),
                _ => panic!("the value is not a boolean"),
            });
            entries.collect::<Vec<_>>().join(" ")
        };
        let flag = |flag: bool| format!(r#"{{"t":"MetaBool","c":{flag}}}"#);
        let (yes, no) = (flag(true), flag(false));
        assert_eq!(
            keys(&format!(r#"{{"b":{yes},"a":{no},"b":{no}}}"#)),
            "a=false b=true"
        );
        assert_eq!(
            keys(&format!(r#"[["b",{yes}],["a",{no}],["b",{no}]]"#)),
            "b=false a=false"
        );
    }

    #[test]
    fn the_first_of_two_equal_fields_counts() {
        let tape =
            weavon_ast::json::parse_value(r#"{"text":"a","files":{"f":"1","f":2},"text":1}"#, 128)
                .unwrap();
        let params = Params::parse(tape.root(), "$").ok().unwrap();
        assert_eq!((params.text, params.files), ("a", vec![("f", "1")]));
    }

    #[test]
    fn a_field_that_the_server_does_not_use_must_have_its_type() {
        for (field, value, expected) in [
            (
                "list-of-tables",
                "1",
                "expected Bool, but encountered Number",
            ),
            (
                "extract-media",
                "true",
                "expected String, but encountered Boolean",
            ),
            (
                "epub-fonts",
                "{}",
                "parsing [] failed, expected Array, but encountered Object",
            ),
            (
                "title-prefix",
                "[]",
                "parsing Text failed, expected String, but encountered Array",
            ),
            (
                "shift-heading-level-by",
                r#""a""#,
                "parsing Int failed, expected Number, but encountered String",
            ),
        ] {
            assert_eq!(
                error(&format!(r#"{{"text":"x","{field}":{value}}}"#)),
                format!("Error in $['{field}']: {expected}")
            );
        }
        assert_eq!(
            error(r#"{"text":"x","verbosity":"info"}"#),
            "Error in $.verbosity: mzero"
        );
        assert_eq!(
            error(r#"{"text":"x","request-headers":[["a","b"],[1,"c"]]}"#),
            "Error in $['request-headers'][1][0]: parsing Text failed, expected String, but encountered Number"
        );
    }

    #[test]
    fn the_error_is_that_of_the_first_field_in_the_order_of_pandoc() {
        for (body, field) in [
            (r#"{"text":1,"metadata":1}"#, ".metadata"),
            (r#"{"text":1,"files":1}"#, ".text"),
            (r#"{"files":1}"#, ": key \"text\" not found"),
            (r#"{"columns":"a"}"#, ".columns"),
            (r#"{"text":"x","columns":"a","wrap":1}"#, ".wrap"),
            (r#"{"text":"x","citeproc":1,"files":1}"#, ".files"),
            (r#"{"text":"x","from":1,"tab-stop":"a"}"#, "['tab-stop']"),
        ] {
            let error = error(body);
            assert!(error.starts_with(&format!("Error in ${field}")), "{error}");
        }
    }

    #[test]
    fn writer_error_precedence_matches_pandoc_for_invalid_field_pairs() {
        let bad_val = |key: &str| {
            if key == "reference-doc" {
                r#"{"q":1}"#
            } else {
                r#""q""#
            }
        };
        let five = [
            "setext-headers",
            "reference-doc",
            "dpi",
            "figure-caption-position",
            "table-caption-position",
        ];
        for other in five {
            let a = bad_val("list-tables");
            let b = bad_val(other);
            for body in [
                format!(r#"{{"text":"a","list-tables":{a},"{other}":{b}}}"#),
                format!(r#"{{"text":"a","{other}":{b},"list-tables":{a}}}"#),
            ] {
                let err = error(&body);
                assert!(
                    err.contains(other),
                    "list-tables + {other} expected {other}, got: {err}"
                );
            }
            for body in [
                format!(r#"{{"text":"a","link-images":{a},"{other}":{b}}}"#),
                format!(r#"{{"text":"a","{other}":{b},"link-images":{a}}}"#),
            ] {
                let err = error(&body);
                assert!(
                    err.contains("link-images"),
                    "link-images + {other} expected link-images, got: {err}"
                );
            }
        }
        for caption in ["figure-caption-position", "table-caption-position"] {
            for body in [
                format!(r#"{{"text":"a","toc-depth":"q","{caption}":"q"}}"#),
                format!(r#"{{"text":"a","{caption}":"q","toc-depth":"q"}}"#),
            ] {
                let err = error(&body);
                assert!(
                    err.contains("toc-depth"),
                    "toc-depth + {caption} expected toc-depth, got: {err}"
                );
            }
        }
    }
}
