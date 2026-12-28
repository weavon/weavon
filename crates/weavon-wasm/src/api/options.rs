use std::collections::BTreeMap;

use weavon_ast::{MetaValue, OrderedMap, Text};
use weavon_core::{
    CaptionPosition, CiteMethod, CompatMode, HighlightMethod, HtmlMathMethod, ObfuscationMethod,
    ReaderOptions, ReferenceLocation, TopLevelDivision, TrackChanges, WrapOption, WriterOptions,
    templates::{Context as TemplateContext, Val},
};

use super::{ConvertRequest, Failure, MAX_NESTING_DEPTH, invalid};

/// Built-in syntax highlighting style names matching Pandoc / `weavon-cli`.
const HIGHLIGHT_STYLES: [&str; 8] = [
    "pygments",
    "tango",
    "espresso",
    "zenburn",
    "kate",
    "monochrome",
    "breezedark",
    "haddock",
];

fn exclusive_option<T>(
    first: Option<T>,
    first_name: &str,
    second: Option<T>,
    second_name: &str,
) -> Result<Option<T>, Failure> {
    match (first, second) {
        (Some(_), Some(_)) => Err(invalid(format!(
            "give {first_name} or {second_name}, not both."
        ))),
        (Some(v), None) | (None, Some(v)) => Ok(Some(v)),
        (None, None) => Ok(None),
    }
}

pub(super) struct RequestOptions {
    pub(super) mode: CompatMode,
    math: HtmlMathMethod,
    toc: bool,
    toc_depth: Option<i64>,
    columns: Option<i64>,
    tab_stop: Option<i64>,
    dpi: Option<i64>,
    slide_level: Option<i64>,
    wrap: Option<WrapOption>,
    email_obfuscation: Option<ObfuscationMethod>,
    top_level_division: Option<TopLevelDivision>,
    reference_location: Option<ReferenceLocation>,
    track_changes: Option<TrackChanges>,
    cite_method: Option<CiteMethod>,
    figure_caption_position: Option<CaptionPosition>,
    table_caption_position: Option<CaptionPosition>,
    id_prefix: Option<Text>,
    highlight_method: HighlightMethod,
    highlight_style: Option<Text>,
    listings: bool,
}

pub(super) fn parse_request_options(request: &ConvertRequest) -> Result<RequestOptions, Failure> {
    let compat_raw = exclusive_option(
        request.compat.as_deref(),
        "compat",
        request.compat_mode.as_deref(),
        "compat_mode",
    )?;
    let mode = compat_mode(compat_raw)?;
    let math_raw = exclusive_option(
        request.math.as_deref(),
        "math",
        request.html_math_method.as_deref(),
        "html_math_method",
    )?;
    let math = math_method(math_raw, mode)?;
    if !mode.is_native() && (request.main_content || request.clean || request.base_url.is_some()) {
        return Err(invalid(
            "main_content, clean and base_url need native mode. Remove compat or set it to \"native\".",
        ));
    }
    let toc = exclusive_option(
        request.toc,
        "toc",
        request.table_of_contents,
        "table_of_contents",
    )?
    .unwrap_or(false);
    let toc_depth = match request.toc_depth {
        Some(depth) if !(1..=6).contains(&depth) => {
            return Err(invalid("toc_depth must be between 1 and 6."));
        }
        other => other,
    };
    let columns = positive_option("columns", request.columns)?;
    let tab_stop = positive_option("tab_stop", request.tab_stop)?;
    let dpi = positive_option("dpi", request.dpi)?;
    let slide_level = match request.slide_level {
        Some(level) if !(0..=6).contains(&level) => {
            return Err(invalid("slide_level must be between 0 and 6."));
        }
        other => other,
    };
    let wrap = wrap_option(request.wrap.as_deref())?;
    let email_obfuscation = email_obfuscation_option(request.email_obfuscation.as_deref())?;
    let top_level_division = top_level_division_option(request.top_level_division.as_deref())?;
    let reference_location = reference_location_option(request.reference_location.as_deref())?;
    let track_changes = track_changes_option(request.track_changes.as_deref())?;
    let cite_method = cite_method_option(request.cite_method.as_deref())?;
    let figure_caption_position = caption_position_option(
        "figure_caption_position",
        request.figure_caption_position.as_deref(),
    )?;
    let table_caption_position = caption_position_option(
        "table_caption_position",
        request.table_caption_position.as_deref(),
    )?;
    let id_prefix = exclusive_option(
        request.id_prefix.as_deref(),
        "id_prefix",
        request.identifier_prefix.as_deref(),
        "identifier_prefix",
    )?
    .map(Text::from);
    let highlight_raw = exclusive_option(
        request.highlight_style.as_deref(),
        "highlight_style",
        request.syntax_highlighting.as_deref(),
        "syntax_highlighting",
    )?;
    let (highlight_method, highlight_style, listings) =
        highlight_options(highlight_raw, request.listings)?;
    Ok(RequestOptions {
        mode,
        math,
        toc,
        toc_depth,
        columns,
        tab_stop,
        dpi,
        slide_level,
        wrap,
        email_obfuscation,
        top_level_division,
        reference_location,
        track_changes,
        cite_method,
        figure_caption_position,
        table_caption_position,
        id_prefix,
        highlight_method,
        highlight_style,
        listings,
    })
}

pub(super) fn reader_options(
    request: &ConvertRequest,
    options: &RequestOptions,
    from_spec: &weavon_core::FormatSpec,
    standalone: bool,
) -> Result<ReaderOptions, Failure> {
    let mode = options.mode;
    let mut reader_options = ReaderOptions::default();
    reader_options.extensions = from_spec.extensions_with_mode(mode)?;
    reader_options.standalone = standalone;
    reader_options.native_features = mode.is_native();
    reader_options.preserve_yaml_types &= mode.is_native();
    if let Some(cols) = options.columns {
        reader_options.columns = cols;
    }
    if let Some(stop) = options.tab_stop {
        reader_options.tab_stop = stop;
    }
    reader_options.strip_comments = request.strip_comments;
    if let Some(ext) = &request.default_image_extension {
        reader_options.default_image_extension = ext.as_str().into();
    }
    if let Some(changes) = options.track_changes {
        reader_options.track_changes = changes;
    }
    if let Some(classes) = &request.indented_code_classes {
        reader_options.indented_code_classes =
            classes.iter().map(|class| class.as_str().into()).collect();
    }
    Ok(reader_options)
}

pub(super) fn writer_options(
    request: &ConvertRequest,
    options: RequestOptions,
    to_spec: &weavon_core::FormatSpec,
    pdf: bool,
) -> Result<WriterOptions, Failure> {
    let mode = options.mode;
    let mut writer_options = WriterOptions::default();
    if !pdf {
        writer_options.extensions = to_spec.extensions_with_mode(mode)?;
    }
    writer_options.native_features = mode.is_native();
    writer_options.html_math_method = options.math;
    writer_options.table_of_contents = options.toc;
    if let Some(depth) = options.toc_depth {
        writer_options.toc_depth = depth;
    }
    let number_sections = request
        .number_sections
        .unwrap_or(request.number_offset.is_some());
    writer_options.number_sections = number_sections;
    if let Some(offset) = &request.number_offset {
        writer_options.number_offset = offset.clone();
    }
    if let Some(wrap) = options.wrap {
        writer_options.wrap_text = wrap;
    }
    if let Some(cols) = options.columns {
        writer_options.columns = cols;
    }
    if let Some(stop) = options.tab_stop {
        writer_options.tab_stop = stop;
    }
    writer_options.prefer_ascii = request.ascii;
    writer_options.highlight_method = options.highlight_method;
    writer_options.highlight_style = options.highlight_style;
    writer_options.listings = options.listings;
    if let Some(dpi) = options.dpi {
        writer_options.dpi = dpi;
    }
    writer_options.section_divs = request.section_divs;
    if let Some(obfuscation) = options.email_obfuscation {
        writer_options.email_obfuscation = obfuscation;
    }
    if let Some(prefix) = options.id_prefix {
        writer_options.identifier_prefix = prefix;
    }
    if let Some(division) = options.top_level_division {
        writer_options.top_level_division = division;
    }
    writer_options.reference_links = request.reference_links;
    if let Some(location) = options.reference_location {
        writer_options.reference_location = location;
    }
    writer_options.setext_headers = request.setext_headers;
    writer_options.html_q_tags = request.html_q_tags;
    writer_options.incremental = request.incremental;
    writer_options.slide_level = options.slide_level;
    writer_options.list_of_figures = request.list_of_figures;
    writer_options.list_of_tables = request.list_of_tables;
    if let Some(method) = options.cite_method {
        writer_options.cite_method = method;
    }
    writer_options.list_tables = request.list_tables;
    if let Some(pos) = options.figure_caption_position {
        writer_options.figure_caption_position = pos;
    }
    if let Some(pos) = options.table_caption_position {
        writer_options.table_caption_position = pos;
    }
    Ok(writer_options)
}

pub(super) fn convert_metadata_map(
    map: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<(String, MetaValue)>, Failure> {
    let mut out = Vec::with_capacity(map.len());
    for (key, value) in map {
        out.push((key.clone(), json_to_meta(value, 0)?));
    }
    Ok(out)
}

fn json_to_meta(value: &serde_json::Value, depth: usize) -> Result<MetaValue, Failure> {
    if depth > MAX_NESTING_DEPTH {
        return Err(invalid("metadata nesting is too deep."));
    }
    Ok(match value {
        serde_json::Value::Null => MetaValue::MetaString(Text::default()),
        serde_json::Value::Bool(b) => MetaValue::MetaBool(*b),
        serde_json::Value::Number(n) => MetaValue::MetaString(n.to_string().into()),
        serde_json::Value::String(s) => MetaValue::MetaString(s.as_str().into()),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_meta(item, depth + 1)?);
            }
            MetaValue::MetaList(out)
        }
        serde_json::Value::Object(map) => {
            let mut out = OrderedMap::new();
            for (k, v) in map {
                out.insert(Text::from(k.as_str()), json_to_meta(v, depth + 1)?);
            }
            MetaValue::MetaMap(out)
        }
    })
}

pub(super) fn convert_variables_map(
    map: &BTreeMap<String, serde_json::Value>,
) -> Result<Vec<(String, Val)>, Failure> {
    let mut out = Vec::with_capacity(map.len());
    for (key, value) in map {
        out.push((key.clone(), json_to_val(value, 0)?));
    }
    Ok(out)
}

fn json_to_val(value: &serde_json::Value, depth: usize) -> Result<Val, Failure> {
    if depth > MAX_NESTING_DEPTH {
        return Err(invalid("variables nesting is too deep."));
    }
    Ok(match value {
        serde_json::Value::Null => Val::Null,
        serde_json::Value::Bool(b) => Val::Bool(*b),
        serde_json::Value::Number(n) => Val::text(n.to_string()),
        serde_json::Value::String(s) => Val::text(s.clone()),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_val(item, depth + 1)?);
            }
            Val::List(out)
        }
        serde_json::Value::Object(map) => {
            let mut out = OrderedMap::default();
            for (k, v) in map {
                out.insert(k.clone(), json_to_val(v, depth + 1)?);
            }
            Val::Map(TemplateContext(out))
        }
    })
}

fn positive_option(name: &str, value: Option<i64>) -> Result<Option<i64>, Failure> {
    match value {
        Some(n) if n < 1 => Err(invalid(format!("{name} must be a positive integer."))),
        other => Ok(other),
    }
}

pub(super) fn compat_mode(value: Option<&str>) -> Result<CompatMode, Failure> {
    match value {
        None => Ok(CompatMode::Native),
        Some(value) => CompatMode::parse(value).ok_or_else(|| {
            invalid(
                "compat must be \"native\", \"pandoc\", \"pandoc-3.15\", \"pandoc-3.14\" or \"pandoc-3.13\".",
            )
        }),
    }
}

/// Decodes `math` / `html_math_method`. SVG math is a native feature, so
/// compat mode refuses `svg` / `mathsvg`.
fn math_method(value: Option<&str>, mode: CompatMode) -> Result<HtmlMathMethod, Failure> {
    let Some(raw) = value else {
        return Ok(HtmlMathMethod::MathMl);
    };
    let (name, custom_url) = match raw.split_once(':') {
        Some((name, url)) => (name, Some(url)),
        None => (raw, None),
    };
    match (name, custom_url) {
        ("mathml", None) => Ok(HtmlMathMethod::MathMl),
        ("plain", None) => Ok(HtmlMathMethod::PlainMath),
        ("gladtex", None) => Ok(HtmlMathMethod::GladTex),
        ("mathjax", url) => Ok(HtmlMathMethod::MathJax(
            url.unwrap_or(HtmlMathMethod::DEFAULT_MATHJAX_URL).into(),
        )),
        ("katex", url) => Ok(HtmlMathMethod::KaTex(
            url.unwrap_or(HtmlMathMethod::DEFAULT_KATEX_URL).into(),
        )),
        ("webtex", url) => Ok(HtmlMathMethod::WebTex(
            url.unwrap_or(HtmlMathMethod::DEFAULT_WEBTEX_URL).into(),
        )),
        ("svg" | "mathsvg", None) if mode.is_native() => Ok(HtmlMathMethod::MathSvg),
        ("svg" | "mathsvg", None) => Err(invalid(
            "math \"svg\" needs native mode. Remove compat or set it to \"native\".",
        )),
        _ => Err(invalid(
            "math must be \"plain\", \"mathml\", \"mathjax\", \"katex\", \"webtex\", \"gladtex\", or \"svg\".",
        )),
    }
}

fn wrap_option(value: Option<&str>) -> Result<Option<WrapOption>, Failure> {
    match value {
        None => Ok(None),
        Some("auto") => Ok(Some(WrapOption::WrapAuto)),
        Some("none") => Ok(Some(WrapOption::WrapNone)),
        Some("preserve") => Ok(Some(WrapOption::WrapPreserve)),
        Some(_) => Err(invalid("wrap must be \"auto\", \"none\" or \"preserve\".")),
    }
}

fn email_obfuscation_option(value: Option<&str>) -> Result<Option<ObfuscationMethod>, Failure> {
    match value {
        None => Ok(None),
        Some("none") => Ok(Some(ObfuscationMethod::NoObfuscation)),
        Some("references") => Ok(Some(ObfuscationMethod::ReferenceObfuscation)),
        Some("javascript") => Ok(Some(ObfuscationMethod::JavascriptObfuscation)),
        Some(_) => Err(invalid(
            "email_obfuscation must be \"none\", \"references\" or \"javascript\".",
        )),
    }
}

fn top_level_division_option(value: Option<&str>) -> Result<Option<TopLevelDivision>, Failure> {
    match value {
        None => Ok(None),
        Some("default") => Ok(Some(TopLevelDivision::TopLevelDefault)),
        Some("section") => Ok(Some(TopLevelDivision::TopLevelSection)),
        Some("chapter") => Ok(Some(TopLevelDivision::TopLevelChapter)),
        Some("part") => Ok(Some(TopLevelDivision::TopLevelPart)),
        Some(_) => Err(invalid(
            "top_level_division must be \"default\", \"section\", \"chapter\" or \"part\".",
        )),
    }
}

fn reference_location_option(value: Option<&str>) -> Result<Option<ReferenceLocation>, Failure> {
    match value {
        None => Ok(None),
        Some("block") => Ok(Some(ReferenceLocation::EndOfBlock)),
        Some("section") => Ok(Some(ReferenceLocation::EndOfSection)),
        Some("document") => Ok(Some(ReferenceLocation::EndOfDocument)),
        Some(_) => Err(invalid(
            "reference_location must be \"block\", \"section\" or \"document\".",
        )),
    }
}

fn track_changes_option(value: Option<&str>) -> Result<Option<TrackChanges>, Failure> {
    match value {
        None => Ok(None),
        Some("accept") => Ok(Some(TrackChanges::AcceptChanges)),
        Some("reject") => Ok(Some(TrackChanges::RejectChanges)),
        Some("all") => Ok(Some(TrackChanges::AllChanges)),
        Some(_) => Err(invalid(
            "track_changes must be \"accept\", \"reject\" or \"all\".",
        )),
    }
}

fn cite_method_option(value: Option<&str>) -> Result<Option<CiteMethod>, Failure> {
    match value {
        None => Ok(None),
        Some("citeproc") => Ok(Some(CiteMethod::Citeproc)),
        Some("natbib") => Ok(Some(CiteMethod::Natbib)),
        Some("biblatex") => Ok(Some(CiteMethod::Biblatex)),
        Some(_) => Err(invalid(
            "cite_method must be \"citeproc\", \"natbib\" or \"biblatex\".",
        )),
    }
}

fn caption_position_option(
    name: &str,
    value: Option<&str>,
) -> Result<Option<CaptionPosition>, Failure> {
    match value {
        None => Ok(None),
        Some("above") => Ok(Some(CaptionPosition::CaptionAbove)),
        Some("below") => Ok(Some(CaptionPosition::CaptionBelow)),
        Some(_) => Err(invalid(format!("{name} must be \"above\" or \"below\"."))),
    }
}

fn highlight_options(
    style: Option<&str>,
    listings: bool,
) -> Result<(HighlightMethod, Option<Text>, bool), Failure> {
    match style {
        None if listings => Ok((HighlightMethod::Idiomatic, None, true)),
        None => Ok((
            HighlightMethod::Default,
            Some(Text::from("pygments")),
            false,
        )),
        Some("none") => Ok((HighlightMethod::None, None, listings)),
        Some("default") => Ok((
            HighlightMethod::Default,
            Some(Text::from("pygments")),
            listings,
        )),
        Some("idiomatic") => Ok((HighlightMethod::Idiomatic, None, true)),
        Some(name) => {
            let lower = name.to_ascii_lowercase();
            if HIGHLIGHT_STYLES.contains(&lower.as_str()) {
                Ok((
                    HighlightMethod::Style(lower.as_str().into()),
                    Some(lower.into()),
                    listings,
                ))
            } else {
                Err(invalid(format!(
                    "unknown highlight style \"{name}\". Expected \"none\", \"default\", \"idiomatic\", or a built-in style ({}).",
                    HIGHLIGHT_STYLES.join(", ")
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Failure, compat_mode};

    #[test]
    fn compat_mode_error_names_pandoc_alias() {
        assert!(compat_mode(Some("pandoc")).unwrap().is_compat());
        let Failure::InvalidArg(message) = compat_mode(Some("bogus")).unwrap_err() else {
            panic!("expected InvalidArg");
        };
        assert!(
            message.contains("\"pandoc\""),
            "expected \"pandoc\" in error: {message}"
        );
    }
}
