use weavon_ast::Attr;
use weavon_core::{HighlightMethod, LogMessage};
use weavon_highlight::{Color, Registry, Style, TokenType};
use weavon_layout::{Doc, literal};

use super::{Format, Renderer, enclosed};

impl Renderer<'_> {
    pub(super) fn code_block(&mut self, attr: &Attr, code: &str) -> Doc {
        let code = self.highlighted(attr, code).unwrap_or_else(|| {
            let lines = code.split('\n').map(|line| protect(&self.escape(line)));
            lines.collect::<Vec<_>>().join("\n")
        });
        let (start, end) = if self.format == Format::Man {
            (".IP\n.EX", ".EE")
        } else {
            (".IP\n.nf\n\\f[C]", "\\f[]\n.fi")
        };
        enclosed(literal(start), literal(code), end)
    }

    pub(super) fn highlighted(&mut self, attr: &Attr, code: &str) -> Option<String> {
        if self.options.highlight_method == HighlightMethod::None
            || self.options.highlight_style.is_none()
        {
            return None;
        }
        let limit = self.limit;
        let registry = self.syntax_registry();
        let result = registry.highlight_classes(&attr.classes, code, limit)?;
        match result {
            Ok(result) => {
                let mut out = String::new();
                for (index, tokens) in result.lines.into_iter().enumerate() {
                    if index > 0 {
                        out.push('\n');
                    }
                    let mut line = String::new();
                    for (kind, text) in tokens {
                        let text = self.escape(&text);
                        if self.format == Format::Ms {
                            weavon_data::push_slices(
                                &mut line,
                                &["\\*[", kind.name(), "Tok \"", &text, "\"]"],
                            );
                        } else if let Some(font) = man_token_font(kind) {
                            weavon_data::push_slices(
                                &mut line,
                                &["\\f[", font, "]", &text, "\\f[R]"],
                            );
                        } else {
                            line.push_str(&text);
                        }
                    }
                    out.push_str(&protect(&line));
                }
                self.highlighting = self.format == Format::Ms;
                Some(out)
            }
            Err(err) => {
                self.ctx.report(LogMessage::CouldNotHighlight(err.into()));
                None
            }
        }
    }

    fn syntax_registry(&mut self) -> &Registry {
        if self.options.syntax_definitions.is_empty() {
            return Registry::embedded();
        }
        if self.syntax.is_none() {
            let mut registry = Registry::embedded().clone();
            if let Err(err) = registry.add_definitions(
                self.options
                    .syntax_definitions
                    .iter()
                    .map(|file| (file.path.as_str(), file.bytes.as_ref())),
            ) {
                self.ctx.report(LogMessage::CouldNotHighlight(err.into()));
            }
            self.syntax = Some(registry);
        }
        self.syntax.as_ref().unwrap_or_else(|| Registry::embedded())
    }

    pub(super) fn highlighting_macros(&self) -> Option<String> {
        let style = self
            .options
            .highlight_theme
            .as_ref()
            .and_then(|file| {
                std::str::from_utf8(&file.bytes)
                    .ok()
                    .and_then(|text| Style::from_json(text).ok())
            })
            .or_else(|| {
                self.options
                    .highlight_style
                    .as_deref()
                    .and_then(Style::builtin)
            })
            .or_else(|| Style::builtin("pygments"))?;
        let mut colors = Vec::new();
        colors.extend(style.default_color);
        colors.extend(style.background_color);
        colors.extend(style.line_number_color);
        colors.extend(style.line_number_background_color);
        let mut macros = String::new();
        for token in TokenType::ALL {
            let style = style.token_styles.get(&token).copied().unwrap_or_default();
            weavon_data::push3(&mut macros, ".ds ", token.name(), "Tok \\&");
            if let Some(color) = style.color {
                colors.push(color);
                weavon_data::push3(&mut macros, "\\\\m[", &hex(color), "]");
            }
            if style.bold || style.italic {
                weavon_data::push_slices(
                    &mut macros,
                    &[
                        "\\\\f[C",
                        if style.bold { "B" } else { "" },
                        if style.italic { "I" } else { "" },
                        "]",
                    ],
                );
            }
            macros.push_str("\\\\$1");
            if style.bold || style.italic {
                macros.push_str("\\\\f[C]");
            }
            if style.color.is_some() {
                macros.push_str("\\\\m[]");
            }
            macros.push('\n');
        }
        let mut out = String::new();
        let mut used = Vec::new();
        for color in colors {
            if !used.contains(&color) {
                used.push(color);
                let color = hex(color);
                weavon_data::push_slices(&mut out, &[".defcolor ", &color, " rgb #", &color, "\n"]);
            }
        }
        out.push_str(macros.trim_end_matches('\n'));
        Some(out)
    }
}

fn protect(text: &str) -> String {
    let guard = if text.starts_with('.') { "\\&" } else { "" };
    weavon_data::concat2(guard, text)
}

fn hex(color: Color) -> String {
    weavon_data::wrap_rgb_hex("", color.r, color.g, color.b, "", false)
}

fn man_token_font(token: TokenType) -> Option<&'static str> {
    match token {
        TokenType::Keyword
        | TokenType::ControlFlow
        | TokenType::Import
        | TokenType::Alert
        | TokenType::Error => Some("B"),
        TokenType::Comment | TokenType::Documentation | TokenType::CommentVar => Some("I"),
        TokenType::Annotation | TokenType::Information | TokenType::Warning => Some("BI"),
        _ => None,
    }
}
