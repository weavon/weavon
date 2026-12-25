use std::collections::BTreeMap;
use weavon_core::shared::IntoText as _;

use weavon_ast::json::{JsonKind, JsonValue};
use weavon_ast::{MetaValue, Text};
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
    pub metadata: BTreeMap<Text, MetaValue>,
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
            metadata: BTreeMap::new(),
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
        let entries = value
            .as_object()
            .ok_or_else(|| expected_error(path, "parsing Params failed, ", "Object", value))?;
        let mut values: Vec<(&'a str, JsonValue<'a>)> = Vec::new();
        for (key, item) in entries {
            if let Some(slot) = values.iter_mut().find(|(k, _)| *k == key) {
                slot.1 = item;
            } else {
                values.push((key, item));
            }
        }
        let fields = Fields {
            values: &values,
            path,
        };
        let text = values
            .iter()
            .find(|(k, _)| *k == "text")
            .map(|(_, v)| *v)
            .ok_or_else(|| say!("Error in {}: key \"text\" not found", path))?;
        let text = text.as_str().ok_or_else(|| {
            expected_error(
                &weavon_data::concat2(path, ".text"),
                "parsing Text failed, ",
                "String",
                text,
            )
        })?;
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

struct Fields<'a, 'm, 'p> {
    values: &'m [(&'a str, JsonValue<'a>)],
    path: &'p str,
}

impl<'a> Fields<'a, '_, '_> {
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
        self.str_field("output-file")?;
        self.flag("fail-if-warnings")?;
        for key in [
            "input-files",
            "include-before-body",
            "include-after-body",
            "include-in-header",
        ] {
            self.list(key, |value, path| string(value, path, ""))?;
        }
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
        if let Some(value) = self.value("eol") {
            let path = self.path("eol");
            match value.as_str() {
                Some("lf" | "crlf" | "native") => {}
                Some(value) => {
                    return Err(say!(
                        "Error in {}: When parsing Text.Pandoc.App.Opt.LineEnding expected a String with the tag of a constructor but got {}.",
                        &path,
                        value
                    ));
                }
                None => {
                    return Err(say!(
                        "Error in {}: When parsing Text.Pandoc.App.Opt.LineEnding expected String but got {}.",
                        &path,
                        value.type_name()
                    ));
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn files(&self) -> Result<Vec<(&'a str, &'a str)>, String> {
        let path = self.path("files");
        let Some(object) = self.object("files", "parsing Map failed")? else {
            return Ok(Vec::new());
        };
        let mut out: Vec<(&'a str, &'a str)> = Vec::new();
        for (name, value) in object.entries() {
            let text = value.as_str().ok_or_else(|| {
                expected_error(
                    &path_key(&path, name),
                    "parsing Blob failed, ",
                    "String",
                    value,
                )
            })?;
            if let Some(slot) = out.iter_mut().find(|(k, _)| *k == name) {
                slot.1 = text;
            } else {
                out.push((name, text));
            }
        }
        Ok(out)
    }

    #[inline(never)]
    fn metadata(&self) -> Result<BTreeMap<Text, MetaValue>, String> {
        let path = self.path("metadata");
        let Some(object) = self.object("metadata", "parsing Map ~Text failed")? else {
            return Ok(BTreeMap::new());
        };
        let mut out = BTreeMap::new();
        for (name, value) in object.entries() {
            let path = path_key(&path, name);
            if !value.is_object() {
                return Err(say!(
                    "Error in {}: When parsing Text.Pandoc.Definition.MetaValue expected Object but got {}.",
                    &path,
                    value.type_name()
                ));
            }
            let decoded =
                weavon_ast::json::value_from_json_with_limit(&value.to_compact_json(), 64)
                    .map_err(|error| {
                        let error = error.to_string();
                        error.strip_prefix("Error in $").map_or_else(
                            || say!("Error in {}: {}", &path, &error),
                            |rest| weavon_data::concat3("Error in ", &path, rest),
                        )
                    })?;
            out.insert(name.into_text(), decoded);
        }
        Ok(out)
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
    if key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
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

    #[test]
    fn writer_error_precedence_matches_pandoc_for_invalid_field_pairs() {
        let parse_err = |json: &str| {
            let tape = weavon_ast::json::parse_value(json, 128).unwrap();
            Params::parse(tape.root(), "$").err().unwrap()
        };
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
                let err = parse_err(&body);
                assert!(
                    err.contains(other),
                    "list-tables + {other} expected {other}, got: {err}"
                );
            }
            for body in [
                format!(r#"{{"text":"a","link-images":{a},"{other}":{b}}}"#),
                format!(r#"{{"text":"a","{other}":{b},"link-images":{a}}}"#),
            ] {
                let err = parse_err(&body);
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
                let err = parse_err(&body);
                assert!(
                    err.contains("toc-depth"),
                    "toc-depth + {caption} expected toc-depth, got: {err}"
                );
            }
        }
    }
}
