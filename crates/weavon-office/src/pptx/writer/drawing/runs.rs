use weavon_archive::xml::escape_xml_text_apos;
use weavon_ast::{
    Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, MathType, QuoteType, Text,
};
use weavon_core::LogMessage;

use super::*;

pub(super) fn length(value: Option<&str>, area: i64, dpi: i64) -> Option<i64> {
    let value = value?;
    let index = value
        .find(|ch: char| ch != '.' && !ch.is_ascii_digit())
        .unwrap_or(value.len());
    let (value, unit) = value.split_at(index);
    let value = weavon_data::parse_f64(value)?;
    let scale = weavon_ast::match_name! { unit,
        "%" => area as f64 / 100.0,
        "in" => 914_400.0,
        "cm" => 360_000.0,
        "mm" => 36_000.0,
        "pt" => 12_700.0,
        "" | "px" => 914_400.0 / dpi.max(1) as f64,
        _ => return None,
    };
    Some(((value * scale) as i64).clamp(1, area))
}

/// Returns the two parts of the name of a numbering scheme.
pub(super) fn number_style(list: ListAttributes) -> [&'static str; 2] {
    let style = match list.style {
        ListNumberStyle::LowerRoman => "romanLc",
        ListNumberStyle::UpperRoman => "romanUc",
        ListNumberStyle::LowerAlpha => "alphaLc",
        ListNumberStyle::UpperAlpha => "alphaUc",
        _ => "arabic",
    };
    let delim = match list.delim {
        ListNumberDelim::OneParen => "ParenR",
        ListNumberDelim::TwoParens => "ParenBoth",
        _ => "Period",
    };
    [style, delim]
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Style {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) strike: bool,
    pub(super) caps: bool,
    pub(super) code_font: Option<&'static str>,
    pub(super) color: Option<weavon_highlight::Color>,
    pub(super) baseline: i32,
    pub(super) size: u32,
    pub(super) link: Option<(usize, bool)>,
    pub(super) compact: bool,
}

enum Run<'a> {
    Inline(&'a Inline, usize, Style),
    Text(&'a str, Style),
}

impl<'c> Builder<'_, '_, 'c> {
    /// Pandoc writes `Courier`, which is not a font of Windows.
    pub(super) fn code_font(&self) -> &'static str {
        if self.reference.imported {
            "Courier"
        } else {
            "Courier New"
        }
    }

    /// Writes `prefix` and the runs of `inlines` to `xml`.
    pub(super) fn runs(
        &mut self,
        xml: &mut String,
        inlines: &'c [Inline],
        depth: usize,
        base: Style,
        prefix: &str,
    ) -> Result<()> {
        let mut work: Vec<_> = inlines
            .iter()
            .rev()
            .map(|inline| Run::Inline(inline, depth, base))
            .collect();
        let mut out = RunWriter::new(xml, base);
        out.text(prefix, base);
        let limit = super::super::output_limit(self.state.context);
        let max_depth = self.state.context.limits.max_nesting_depth;
        while let Some(item) = work.pop() {
            if out.size() as u64 > limit {
                return Err(crate::BoxError::from(crate::app_err(
                    "PPTX exceeds the output limit",
                )));
            }
            let (text, style) = match item {
                Run::Text(text, style) => (text, style),
                Run::Inline(inline, level, mut style) => {
                    check_depth(level, max_depth)?;
                    let children = match inline {
                        Inline::Str(text) => {
                            out.text(text, style);
                            continue;
                        }
                        Inline::Code(b) => {
                            let (_, text) = &**b;
                            style.code_font = Some(self.code_font());
                            out.text(text, style);
                            continue;
                        }
                        Inline::Space | Inline::SoftBreak => {
                            out.text(" ", style);
                            continue;
                        }
                        Inline::LineBreak => {
                            out.xml("<a:br />");
                            continue;
                        }
                        Inline::Emph(children) => {
                            style.italic = true;
                            children
                        }
                        Inline::Strong(children) => {
                            style.bold = true;
                            children
                        }
                        Inline::Underline(children) => {
                            style.underline = true;
                            children
                        }
                        Inline::Strikeout(children) => {
                            style.strike = true;
                            children
                        }
                        Inline::SmallCaps(children) => {
                            style.caps = true;
                            children
                        }
                        Inline::Superscript(children) => {
                            style.baseline = 30000;
                            children
                        }
                        Inline::Subscript(children) => {
                            style.baseline = -25000;
                            children
                        }
                        Inline::Image(b) => {
                            let (_, children, _) = &**b;
                            children
                        }
                        Inline::Span(b) => {
                            let (_, children) = &**b;
                            children
                        }
                        Inline::Cite(b) => {
                            let (_, children) = &**b;
                            children
                        }
                        Inline::Link(b) => {
                            let (_, children, target) = &**b;
                            if !self.suppress_notes {
                                style.link = if let Some(name) = target.url.strip_prefix('#') {
                                    let slide = self.state.heading_slides.get(name).copied();
                                    slide.map(|slide| self.slide_link(slide))
                                } else {
                                    Some((
                                        self.add_rel("hyperlink", target.url.to_string(), true),
                                        false,
                                    ))
                                };
                            }
                            children
                        }
                        Inline::Quoted(kind, children) => {
                            let (left, right) = match kind {
                                QuoteType::SingleQuote => ("‘", "’"),
                                QuoteType::DoubleQuote => ("“", "”"),
                            };
                            work.push(Run::Text(right, style));
                            work.extend(
                                children
                                    .iter()
                                    .rev()
                                    .map(|child| Run::Inline(child, level + 1, style)),
                            );
                            out.text(left, style);
                            continue;
                        }
                        Inline::Math(kind, text) => {
                            self.push_math(&mut out, style, *kind, text);
                            continue;
                        }
                        Inline::Note(blocks) => {
                            if !self.suppress_notes {
                                self.state.endnotes.push(blocks);
                                let number = self.state.endnotes.len().to_string();
                                style.baseline = 30000;
                                style.link = Some(self.slide_link(self.state.endnote_slide));
                                out.text(&number, style);
                            }
                            continue;
                        }
                        Inline::RawInline(b) => {
                            let (Format(format), raw) = &**b;
                            if format == "openxml" {
                                self.raw(raw)?;
                                self.has_math |= raw.contains("<a14:m>");
                                out.xml(raw);
                            }
                            continue;
                        }
                    };
                    work.extend(
                        children
                            .iter()
                            .rev()
                            .map(|child| Run::Inline(child, level + 1, style)),
                    );
                    continue;
                }
            };
            out.text(text, style);
        }
        out.close();
        if out.size() as u64 > limit {
            return Err(crate::BoxError::from(crate::app_err(
                "PPTX exceeds the output limit",
            )));
        }
        Ok(())
    }

    fn push_math(&mut self, out: &mut RunWriter<'_>, style: Style, kind: MathType, text: &Text) {
        match weavon_math::to_omml(kind, text, self.state.context.limits.max_nesting_depth) {
            Ok(math) => {
                self.has_math = true;
                out.xml("<a14:m>");
                // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> declares the math namespace on the outer math element.
                let namespace =
                    r#" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">"#;
                if kind == MathType::DisplayMath {
                    for part in [
                        "<m:oMathPara",
                        namespace,
                        r#"<m:oMathParaPr><m:jc m:val="center" /></m:oMathParaPr>"#,
                        &math,
                        "</m:oMathPara>",
                    ] {
                        out.xml(part);
                    }
                } else if let Some(rest) = math.strip_prefix("<m:oMath>") {
                    for part in ["<m:oMath", namespace, rest] {
                        out.xml(part);
                    }
                } else {
                    out.xml(&math);
                }
                out.xml("</a14:m>");
            }
            Err(error) => {
                self.state
                    .context
                    .report(LogMessage::CouldNotConvertTexMath(
                        text.clone(),
                        weavon_core::shared::text_owned(error.detail(text)),
                    ));
                let delimiter = if kind == MathType::DisplayMath {
                    "$$"
                } else {
                    "$"
                };
                out.close();
                out.text(&weavon_data::concat3(delimiter, text, delimiter), style);
                out.close();
            }
        }
    }
}

/// Joins neighbours of one style to one run.
struct RunWriter<'x> {
    out: &'x mut String,
    start: usize,
    /// The end of the last complete run.
    closed: usize,
    /// The bytes of text in the open run, before the escape.
    pending: usize,
    style: Style,
}

impl<'x> RunWriter<'x> {
    fn new(out: &'x mut String, style: Style) -> Self {
        Self {
            start: out.len(),
            closed: out.len(),
            out,
            pending: 0,
            style,
        }
    }

    fn text(&mut self, text: &str, style: Style) {
        if self.style != style {
            self.close();
            self.style = style;
        }
        if self.pending == 0 && !text.is_empty() {
            open_run(self.out, style);
        }
        self.pending += text.len();
        escape_content(text, self.out);
    }

    fn close(&mut self) {
        if self.pending != 0 {
            self.out.push_str(RUN_END);
            self.pending = 0;
        }
        self.closed = self.out.len();
    }

    fn xml(&mut self, xml: &str) {
        self.close();
        self.out.push_str(xml);
        self.closed = self.out.len();
    }

    /// The size of the complete runs and of the text in the open run.
    fn size(&self) -> usize {
        (self.closed - self.start).saturating_add(self.pending)
    }
}

const RUN_END: &str = "</a:t></a:r>";

pub(super) fn push_run(xml: &mut String, text: &str, style: Style) {
    open_run(xml, style);
    escape_content(text, xml);
    xml.push_str(RUN_END);
}

/// Writes a run up to its text.
fn open_run(xml: &mut String, style: Style) {
    xml.push_str("<a:r><a:rPr");
    for (enabled, attribute) in [
        (style.bold, r#" b="1""#),
        (style.italic, r#" i="1""#),
        (style.underline, r#" u="sng""#),
        (style.strike, r#" strike="sngStrike""#),
        (style.caps, r#" cap="small""#),
    ] {
        if enabled {
            xml.push_str(attribute);
        }
    }
    if style.baseline != 0 {
        weavon_data::push_wrap_i64(xml, " baseline=\"", i64::from(style.baseline), "\"");
    }
    if style.size != 0 {
        weavon_data::push_wrap_u64(xml, " sz=\"", u64::from(style.size), "\"");
    }
    if style.compact && style.color.is_none() && style.code_font.is_none() && style.link.is_none() {
        xml.push_str(" /><a:t>");
        return;
    }
    xml.push('>');
    if let Some(color) = style.color {
        let weavon_highlight::Color { r, g, b } = color;
        xml.push_str("<a:solidFill><a:srgbClr val=\"");
        weavon_data::push_rgb_hex(xml, r, g, b, true);
        xml.push_str("\" /></a:solidFill>");
    }
    if let Some(font) = style.code_font {
        weavon_data::push3(xml, "<a:latin typeface=\"", font, "\" />");
    }
    if let Some((id, slide)) = style.link {
        let action = if slide {
            r#" action="ppaction://hlinksldjump""#
        } else {
            ""
        };
        weavon_data::push_wrap_u64(xml, "<a:hlinkClick r:id=\"rId", id as u64, "\"");
        weavon_data::push2(xml, action, " />");
    }
    xml.push_str("</a:rPr><a:t>");
}

pub(in crate::pptx::writer) fn escape_content(mut text: &str, xml: &mut String) {
    // U+FFFE and U+FFFF start with the byte 0xEF.
    let special = |byte| matches!(byte, b'&' | b'<' | b'>' | b'"' | b'\'' | 0..=0x1f | 0xef);
    while let Some(at) = text.bytes().position(special) {
        let (plain, rest) = text.split_at(at);
        let length = rest.chars().next().map_or(0, char::len_utf8);
        let (escaped, rest) = rest.split_at(length);
        xml.push_str(plain);
        escape_xml_text_apos(escaped, xml);
        text = rest;
    }
    xml.push_str(text);
}
