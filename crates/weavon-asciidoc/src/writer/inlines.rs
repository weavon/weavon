use weavon_ast::ucd::{GeneralCategory, general_category_15_1};
use weavon_ast::{Attr, Block, Inline, MathType, QuoteType, Target};
use weavon_core::WrapOption;
use weavon_layout::{Doc, Trailing, chomp, chomp_trailing, cr, empty, hcat, literal, space, text};

use super::{Dialect, Renderer};

impl Renderer<'_> {
    pub(super) fn inlines(&self, inlines: &[Inline], in_link: bool, in_table: bool) -> Doc {
        if self.options.native_features {
            hcat(inlines.iter().enumerate().map(|(index, inline)| {
                let before = index.checked_sub(1).and_then(|i| inlines.get(i));
                let after = inlines.get(index + 1);
                let adjacent = before.is_some_and(|item| joins_markup(item, true))
                    || after.is_some_and(|item| joins_markup(item, false));
                self.inline(inline, in_link, in_table, adjacent)
            }))
        } else {
            hcat(
                paired_inlines(inlines)
                    .map(|(inline, adjacent)| self.inline(inline, in_link, in_table, adjacent)),
            )
        }
    }

    /// Places display math on separate lines within a paragraph.
    pub(super) fn paragraph(&self, mut inlines: &[Inline], in_table: bool) -> Doc {
        let mut out = empty();
        while let Some(index) = inlines
            .iter()
            .position(|node| matches!(node, Inline::Math(MathType::DisplayMath, _)))
        {
            out = out.above(chomp(self.inlines(&inlines[..index], false, in_table)));
            out = out.above_blank(self.inlines(&inlines[index..=index], false, in_table));
            inlines = inlines.get(index + 1..).unwrap_or_default();
            while matches!(inlines.first(), Some(Inline::Space | Inline::SoftBreak)) {
                inlines = inlines.get(1..).unwrap_or_default();
            }
        }
        out.above(self.inlines(inlines, false, in_table))
    }

    fn inline(&self, inline: &Inline, in_link: bool, in_table: bool, adjacent: bool) -> Doc {
        let wrap = |open: &str, body: &[Inline], close: &str| {
            hcat([
                literal(open),
                self.inlines(body, in_link, in_table),
                literal(close),
            ])
        };
        let format = |open: &str, body: Doc, close: &str| {
            delimit(open, body, close, self.options.native_features)
        };
        let formatted = |open: &str, body: &[Inline], close: &str| {
            format(open, self.inlines(body, in_link, in_table), close)
        };
        match inline {
            Inline::Str(value) => {
                let escaped = escape(value, in_link, in_table);
                let words = escaped.split(' ').enumerate().flat_map(|(index, word)| {
                    (index > 0)
                        .then(space)
                        .into_iter()
                        .chain(std::iter::once(text(word)))
                });
                hcat(words)
            }
            Inline::Space => space(),
            Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => cr(),
            Inline::SoftBreak => space(),
            Inline::LineBreak => hcat([literal(" +"), cr()]),
            Inline::Strong(body) => {
                let mark = if adjacent { "**" } else { "*" };
                formatted(mark, body, mark)
            }
            Inline::Emph(body) => self.emph(body, adjacent, in_link, in_table),
            Inline::Strikeout(body) => formatted("[line-through]#", body, "#"),
            Inline::Underline(body) => formatted("[.underline]#", body, "#"),
            Inline::Superscript(body) | Inline::Subscript(body) => {
                let mark = if matches!(inline, Inline::Superscript(_)) {
                    "^"
                } else {
                    "~"
                };
                let body = self.inlines(body, in_link, in_table);
                // Asciidoctor does not see `^a b^` as a superscript, but it
                // does see `^a<U+00A0>b^`. Pandoc keeps the plain spaces, so
                // the substitution is native-only.
                if self.options.native_features {
                    let body = non_breaking(&body.render(None));
                    literal(weavon_data::concat3(mark, &body, mark))
                } else {
                    delimit(mark, body, mark, false)
                }
            }
            Inline::SmallCaps(body) => formatted("[smallcaps]#", body, "#"),
            Inline::Cite(b) => {
                let (_, body) = &**b;
                self.inlines(body, in_link, in_table)
            }
            Inline::Quoted(kind, body) => {
                let (open, close) = match (self.dialect == Dialect::Legacy, kind) {
                    (true, QuoteType::DoubleQuote) => ("``", "''"),
                    (true, QuoteType::SingleQuote) => ("`", "'"),
                    (false, QuoteType::DoubleQuote) => ("\"`", "`\""),
                    (false, QuoteType::SingleQuote) => ("'`", "`'"),
                };
                wrap(open, body, close)
            }
            Inline::Code(b) => {
                let (_, code) = &**b;
                let value = if self.dialect == Dialect::Legacy {
                    code.replace('`', "\\'")
                } else {
                    escape(code, false, in_table)
                };
                literal(weavon_data::concat3("`", &value, "`"))
            }
            Inline::Math(MathType::InlineMath, value) if self.dialect == Dialect::Legacy => {
                literal(weavon_data::concat3("latexmath:[$", value, "$]"))
            }
            Inline::Math(MathType::InlineMath, value) => {
                literal(weavon_data::concat3("latexmath:[", value, "]"))
            }
            Inline::Math(MathType::DisplayMath, value) => {
                let value = if self.dialect == Dialect::Legacy {
                    weavon_data::concat3("\\[", value, "\\]")
                } else {
                    value.to_string()
                };
                literal(weavon_data::concat3(
                    "[latexmath]\n++++\n",
                    &value,
                    "\n++++",
                ))
            }
            Inline::RawInline(b) if b.0.0.eq_ignore_ascii_case("asciidoc") => {
                let (_, value) = &**b;
                literal(value)
            }
            Inline::RawInline(..) => empty(),
            Inline::Link(b) => {
                let (_, body, target) = &**b;
                self.link(body, target, in_table)
            }
            Inline::Image(b) => {
                let (attr, body, target) = &**b;
                self.image(attr, body, target, false, in_link, in_table)
            }
            Inline::Note(blocks) => match blocks.as_slice() {
                [Block::Para(body) | Block::Plain(body)] => wrap("footnote:[", body, "]"),
                [] => literal("footnote:[]"),
                _ => literal("[multiblock footnote omitted]"),
            },
            Inline::Span(b) => {
                let (attr, body) = &**b;
                if attr.id.is_empty() && attr.classes.is_empty() {
                    return self.inlines(body, in_link, in_table);
                }
                if body.is_empty() && !attr.id.is_empty() && self.options.native_features {
                    return literal(weavon_data::concat3("[[", &(attr.id), "]]"));
                }
                let mut styles = Vec::new();
                if !attr.id.is_empty() {
                    styles.push(weavon_data::concat2("#", &(attr.id)));
                }
                styles.extend(
                    attr.classes
                        .iter()
                        .map(|class| weavon_data::concat2(".", class)),
                );
                let mark = if adjacent { "##" } else { "#" };
                if attr.id.is_empty() && attr.classes == ["mark"] {
                    wrap(mark, body, mark)
                } else {
                    wrap(
                        &weavon_data::concat4("[", &(styles.join(" ")), "]", mark),
                        body,
                        mark,
                    )
                }
            }
        }
    }

    /// Writes emphasis around strong as strong around emphasis, because
    /// Asciidoctor cannot open a constrained `*` right after `_`. The new
    /// emphasis is written the same way, so the swap repeats at every level.
    fn emph(&self, body: &[Inline], adjacent: bool, in_link: bool, in_table: bool) -> Doc {
        let native = self.options.native_features;
        match body {
            [Inline::Strong(inner)] => {
                let mark = if adjacent { "**" } else { "*" };
                let inner = self.emph(inner, false, in_link, in_table);
                delimit(mark, inner, mark, native)
            }
            _ => {
                let mark = if adjacent { "__" } else { "_" };
                delimit(mark, self.inlines(body, in_link, in_table), mark, native)
            }
        }
    }

    fn link(&self, body: &[Inline], target: &Target, in_table: bool) -> Doc {
        let url = &target.url;
        let autolink = body.len() == 1
            && matches!(&body[0], Inline::Str(label)
            if label == url.strip_prefix("mailto:").unwrap_or(url));
        let explicit =
            url.contains("--") || url.contains("__") || url.contains('[') || url.contains(']');
        if autolink && !explicit {
            return literal(url.strip_prefix("mailto:").unwrap_or(url));
        }
        let prefix = if explicit {
            weavon_data::concat3("link:++", url, "++[")
        } else if ["http://", "https://", "ftp://", "mailto:"]
            .iter()
            .any(|prefix| url.starts_with(prefix))
        {
            weavon_data::concat2(url, "[")
        } else {
            weavon_data::concat3("link:", url, "[")
        };
        hcat([
            literal(prefix),
            if autolink {
                empty()
            } else {
                self.inlines(body, true, in_table)
            },
            literal("]"),
        ])
    }

    pub(super) fn image(
        &self,
        attr: &Attr,
        body: &[Inline],
        target: &Target,
        figure: bool,
        in_link: bool,
        in_table: bool,
    ) -> Doc {
        let prefix = if figure { "image::" } else { "image:" };
        let mut options = Vec::new();
        if !target.title.is_empty() {
            options.push(weavon_data::concat3(
                "title=\"",
                &(target.title.replace('"', "&quot;")),
                "\"",
            ));
        }
        for key in ["width", "height"] {
            if let Some(value) = attr
                .get(key)
                .and_then(|value| dimension(key, value, self.options.dpi))
            {
                options.push(value);
            }
        }
        let alt = self.inlines(body, in_link, in_table);
        let options = if options.is_empty() {
            String::new()
        } else {
            weavon_data::concat2(",", &(options.join(",")))
        };
        literal(weavon_data::concat3(prefix, &(target.url), "["))
            + alt
            + literal(weavon_data::concat2(&options, "]"))
    }
}

fn dimension(key: &str, value: &str, dpi: i64) -> Option<String> {
    if !value.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let boundary = value
        .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(boundary);
    let number = number
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())?;
    let pixels = match unit.trim_start_matches(' ') {
        "%" => return Some(format!("scaled{key}={number:.1}%")),
        "" | "px" => number,
        "in" | "inch" => number * dpi as f64,
        "cm" => number * 0.393_700_787 * dpi as f64,
        "mm" => number * 0.039_370_078_7 * dpi as f64,
        "pt" => number * (dpi as f64 / 72.0),
        "pc" => number * (dpi as f64 / 6.0),
        "em" => number * (16.5 / 96.0) * dpi as f64,
        _ => return None,
    };
    Some(weavon_data::concat3(
        key,
        "=",
        &weavon_data::i64_str(pixels as i64),
    ))
}

/// Closes formatting before trailing whitespace: `**a** y`. Pandoc does the
/// same with a trailing hard break, `**a +**`, but Asciidoctor only sees
/// ` +` at the end of a line, so native mode keeps the break inside.
fn delimit(open: &str, body: Doc, close: &str, break_inside: bool) -> Doc {
    let (body, trailing) = chomp_trailing(body);
    if break_inside && trailing == Trailing::Break {
        return hcat([literal(open), body, cr(), literal(close)]);
    }
    let after = match trailing {
        Trailing::Nothing => empty(),
        Trailing::Space => space(),
        Trailing::Break => cr(),
    };
    hcat([literal(open), body, literal(close), after])
}

/// Replaces spaces with U+00A0, except the space of a ` +` hard break,
/// which Asciidoctor needs to see the break.
fn non_breaking(text: &str) -> String {
    let lines = text.split('\n').map(|line| match line.strip_suffix(" +") {
        Some(words) => weavon_data::concat2(&words.replace(' ', "\u{a0}"), " +"),
        None => line.replace(' ', "\u{a0}"),
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Pandoc's rule: neighbours pair up from left to right. A pair whose left
/// item does not end in a word separator uses unconstrained markup on both
/// items when the right item does not start with one either. Each item
/// belongs to at most one pair.
fn paired_inlines(inlines: &[Inline]) -> impl Iterator<Item = (&Inline, bool)> {
    let mut rest = inlines;
    let mut pending = None;
    std::iter::from_fn(move || {
        if let Some(item) = pending.take() {
            return Some(item);
        }
        let (first, tail) = rest.split_first()?;
        match tail.split_first() {
            Some((next, after)) if !separates_words(first, true) => {
                let joined = !separates_words(next, false);
                pending = Some((next, joined));
                rest = after;
                Some((first, joined))
            }
            _ => {
                rest = tail;
                Some((first, false))
            }
        }
    })
}

fn separates_words(inline: &Inline, at_end: bool) -> bool {
    match inline {
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => true,
        Inline::Link(_) | Inline::Image(_) => at_end,
        Inline::Str(text) => {
            let mut chars = text.chars();
            let edge = if at_end {
                chars.next_back()
            } else {
                chars.next()
            };
            edge.is_some_and(|ch| {
                let category = general_category_15_1(ch);
                ('\t'..='\r').contains(&ch)
                    || category == GeneralCategory::Space
                    || category.is_punctuation()
            })
        }
        _ => false,
    }
}

fn joins_markup(inline: &Inline, before: bool) -> bool {
    match inline {
        Inline::Str(text) => {
            let mut chars = text.chars();
            let edge = if before {
                chars.next_back()
            } else {
                chars.next()
            };
            edge.is_some_and(char::is_alphanumeric)
        }
        Inline::Link(b) if before => {
            let (_, body, target) = &**b;
            matches!(body.as_slice(), [Inline::Str(label)]
                if label == target.url.strip_prefix("mailto:").unwrap_or(&target.url))
        }
        Inline::Space | Inline::SoftBreak | Inline::LineBreak => false,
        _ => true,
    }
}

fn escape(value: &str, in_link: bool, in_table: bool) -> String {
    let mut output = String::new();
    let mut passthrough = false;
    for ch in value.chars() {
        let special = matches!(
            ch,
            '*' | '_' | '`' | '#' | '{' | '[' | ']' | '<' | '>' | '\\'
        ) || ch == '|' && !in_table;
        if special != passthrough {
            output.push_str("++");
            passthrough = special;
        }
        match ch {
            '+' => output.push_str("{plus}"),
            '|' if in_table => output.push_str("{vbar}"),
            ',' if in_link => output.push_str("&#44;"),
            _ => output.push(ch),
        }
    }
    if passthrough {
        output.push_str("++");
    }
    output
}
