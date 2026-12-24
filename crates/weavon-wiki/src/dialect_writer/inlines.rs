use crate::CrateResult as Result;
use weavon_ast::{Attr, Inline, MathType, QuoteType};
use weavon_core::WrapOption;
use weavon_core::shared::stringify;

use super::{Dialect, Renderer, anchor};
use crate::inline::url_start;

impl Renderer<'_> {
    pub(super) fn inlines(&mut self, inlines: &[Inline], depth: usize) -> Result<()> {
        self.depth(depth)?;
        for inline in inlines {
            self.inline(inline, depth)?;
        }
        Ok(())
    }

    fn inline(&mut self, inline: &Inline, depth: usize) -> Result<()> {
        let x = self.dialect == Dialect::XWiki;
        let (open, items, close) = match inline {
            Inline::Emph(items) => ("//", items, "//"),
            Inline::Strong(items) => ("**", items, "**"),
            Inline::Underline(items) => ("__", items, "__"),
            Inline::Strikeout(items) => {
                let mark = if x { "--" } else { "~~" };
                (mark, items, mark)
            }
            Inline::Superscript(items) => {
                if x {
                    ("^^", items, "^^")
                } else {
                    ("^{", items, "}")
                }
            }
            Inline::Subscript(items) => {
                if x {
                    (",,", items, ",,")
                } else {
                    ("_{", items, "}")
                }
            }
            Inline::SmallCaps(items) => ("", items, ""),
            Inline::Cite(b) => ("", &b.1, ""),
            Inline::Quoted(QuoteType::SingleQuote, items) => ("‘", items, "’"),
            Inline::Quoted(QuoteType::DoubleQuote, items) => ("“", items, "”"),
            Inline::Span(b) => {
                let (attr, items) = &**b;
                if x {
                    self.write(&anchor(attr))?;
                }
                return self.inlines(items, depth + 1);
            }
            Inline::Link(b) => {
                let (_, items, target) = &**b;
                let url = &target.url;
                if x {
                    if matches!(items.as_slice(), [Inline::Str(text)] if text == url)
                        && url_start(url)
                    {
                        self.depth(depth + 1)?;
                        return self.write(url);
                    }
                    self.write("[[")?;
                    self.inlines(items, depth + 1)?;
                    return self.write_parts(&[">>", url, "]]"]);
                }
                self.depth(depth + 1)?;
                if let [Inline::Str(label)] = items.as_slice() {
                    if url.starts_with("mailto:") {
                        return self.write_parts(&["<", label, ">"]);
                    }
                    if label == url {
                        return self.write(label);
                    }
                    let target = url.strip_prefix('/').unwrap_or(url);
                    return if self.table_depth > 0 {
                        self.write_parts(&["[[", target, "]]"])
                    } else {
                        self.write_parts(&["[[", target, "|", label, "]]"])
                    };
                }
                let _ = self.capture_inlines(items, depth + 1)?;
                let label = stringify(items);
                let target = url.strip_prefix('/').unwrap_or(url);
                return if self.table_depth > 0 {
                    self.write_parts(&["[[", target, "]]"])
                } else {
                    self.write_parts(&["[[", target, "|", &label, "]]"])
                };
            }
            Inline::Image(b) => {
                let (attr, items, target) = &**b;
                let label = self.capture_inlines(items, depth + 1)?;
                let text = self.image(attr, label, &target.url, &target.title);
                return self.write(&text);
            }
            Inline::Note(blocks) => {
                let (open, close) = if x {
                    ("{{footnote}}", "{{/footnote}}")
                } else {
                    (" **{Note:** ", "**}**")
                };
                self.write(open)?;
                let _ = self.blocks(blocks, depth + 1)?;
                return self.write(close);
            }
            Inline::Str(value) => {
                let escaped = self.escape(value)?;
                return self.write(&escaped);
            }
            Inline::Space => return self.write(" "),
            Inline::SoftBreak => {
                return self.write(
                    if !x && self.options.wrap_text == WrapOption::WrapPreserve {
                        "\n"
                    } else {
                        " "
                    },
                );
            }
            Inline::LineBreak => return self.write(if x { "\\\\" } else { "\n" }),
            Inline::Code(b) => {
                let (attr, text) = &**b;
                if x {
                    self.write("{{code")?;
                    if let Some(lang) = attr
                        .classes
                        .iter()
                        .find(|class| crate::writer::is_highlight_language(class))
                    {
                        self.write_parts(&[" language=\"", lang, "\""])?;
                    }
                    return self.write_parts(&["}}", text, "{{/code}}"]);
                }
                return self.write_parts(&["''", text, "''"]);
            }
            Inline::Math(kind, text) => {
                let text = text.replace('\n', " ");
                if x {
                    return self.write_parts(&["{{formula}}", &text, "{{/formula}}"]);
                }
                let mark = if *kind == MathType::DisplayMath {
                    "$$"
                } else {
                    "$"
                };
                return self.write_parts(&[mark, &text, mark]);
            }
            Inline::RawInline(b) if b.0.as_str() == if x { "xwiki" } else { "zimwiki" } => {
                return self.write(&b.1);
            }
            Inline::RawInline(_) => return Ok(()),
        };
        self.write(open)?;
        self.inlines(items, depth + 1)?;
        self.write(close)
    }

    fn escape(&self, value: &str) -> Result<String> {
        let x = self.dialect == Dialect::XWiki;
        self.output_size(value.len())?;
        let mut escaped = String::new();
        let mut start = 0;
        let mut len = value.len();
        for (at, &byte) in value.as_bytes().iter().enumerate() {
            if at < start {
                continue;
            }
            if x && byte == b'~' {
                len = len.saturating_add(1);
                self.output_size(len)?;
                escaped.push_str(weavon_core::shared::str_range(value, start, at));
                escaped.push_str("~~");
                start = at + 1;
            } else if (if x {
                matches!(byte, b'*' | b'-' | b'/' | b',' | b'^')
            } else {
                matches!(byte, b'*' | b'/' | b'_' | b'~')
            }) && value.as_bytes().get(at + 1) == Some(&byte)
            {
                len = len.saturating_add(if x { 2 } else { 4 });
                self.output_size(len)?;
                escaped.push_str(weavon_core::shared::str_range(value, start, at));
                let ch = char::from(byte);
                if x {
                    escaped.extend(['~', ch, '~', ch]);
                } else {
                    escaped.extend(['\'', '\'', ch, ch, '\'', '\'']);
                }
                start = at + 2;
            }
        }
        escaped.push_str(weavon_core::shared::str_from(value, start));
        Ok(escaped)
    }

    pub(super) fn quote(&self, body: &str, after: usize) -> Result<String> {
        let x = self.dialect == Dialect::XWiki;
        let content = if x {
            body
        } else if body.is_empty() {
            return Ok(String::new());
        } else {
            body.strip_suffix('\n').unwrap_or(body)
        };
        let lines = content.bytes().filter(|&b| b == b'\n').count() + 1;
        let prefix = if x { ">" } else { "> " };
        let final_marker = x && after > 1 && !body.ends_with('\n');
        let len = body
            .len()
            .saturating_add(lines.saturating_mul(prefix.len()))
            .saturating_add(2 * usize::from(final_marker));
        self.output_size(len)?;
        let mut text = String::with_capacity(len);
        for (i, line) in content.split('\n').enumerate() {
            if i > 0 {
                text.push('\n');
            }
            text.push_str(prefix);
            text.push_str(line);
        }
        if final_marker {
            text.push_str("\n>");
        }
        Ok(text)
    }

    pub(super) fn image(&self, attr: &Attr, label: String, target: &str, title: &str) -> String {
        if self.dialect == Dialect::XWiki {
            let mut options = Vec::new();
            if !label.is_empty() {
                options.push(weavon_data::concat3("alt=\"", &label, "\""));
            }
            if !title.is_empty() {
                options.push(weavon_data::concat3("title=\"", title, "\""));
            }
            let options = if options.is_empty() {
                String::new()
            } else {
                weavon_data::concat2("||", &(options.join(" ")))
            };
            weavon_data::concat4("[[image:", target, &options, "]]")
        } else {
            let width = dimensions(attr.get("width"), self.options.dpi);
            let height = dimensions(attr.get("height"), self.options.dpi);
            let size = match (width, height) {
                (None, None) => String::new(),
                (Some(width), None) => weavon_data::prefix_u64("?", width),
                (width, Some(height)) => weavon_data::concat4(
                    "?",
                    &weavon_data::u64_str(width.unwrap_or(0)),
                    "x",
                    &weavon_data::u64_str(height),
                ),
            };
            let label = if title.is_empty() { &label } else { title };
            if label.is_empty() {
                weavon_data::concat4("{{", target, &size, "}}")
            } else {
                weavon_data::concat_slices(&["{{", target, &size, "|", label, "}}"])
            }
        }
    }
}

fn dimensions(value: Option<&str>, dpi: i64) -> Option<u64> {
    let value = value?;
    let end = value
        .find(|c: char| !matches!(c, '0'..='9' | '.'))
        .unwrap_or(value.len());
    let size = weavon_core::shared::str_to(value, end)
        .parse::<f64>()
        .ok()?;
    let factor = weavon_ast::match_name! { weavon_core::shared::str_from(value, end),
        "" | "px" => 1.0,
        "in" => dpi as f64,
        "cm" => dpi as f64 / 2.54,
        "mm" => dpi as f64 / 25.4,
        "pt" => dpi as f64 / 72.0,
        _ => return None,
    };
    let pixels = size * factor;
    (pixels.is_finite() && pixels >= 0.0).then_some(pixels.round() as u64)
}
