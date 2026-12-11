use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Inline, MathType, QuoteType, Target};
use weavon_core::WrapOption;
use weavon_core::shared::stringify;
use weavon_layout as layout;
use weavon_layout::{Doc, literal};

use super::vimdoc::{dimension_pixels, vim_help, vim_url};
use super::{Note, State};
use crate::Format;

impl<'a, 'd> State<'a, 'd> {
    pub(super) fn inlines(&mut self, xs: &'d [Inline]) -> Result<Doc> {
        let mut out = Doc::default();
        let mut index = 0;
        let mut after_star = false;
        while let Some(x) = xs.get(index) {
            let start = index;
            index += 1;
            if self.format == Format::Muse {
                let star_before = if is_empty_str(x) {
                    after_star
                } else {
                    std::mem::take(&mut after_star)
                };
                if start == 0 && !self.in_inline && matches!(x, Inline::Space | Inline::SoftBreak) {
                    out += literal("<verbatim></verbatim>");
                }
                if let Inline::Emph(_) | Inline::Strong(_) = x {
                    let (parts, end) = muse_emphasis_run(xs, start);
                    index = end;
                    let prev_inline = std::mem::replace(&mut self.in_inline, true);
                    let mut body = Doc::default();
                    for part in &parts {
                        body += self.inlines(part)?;
                    }
                    self.in_inline = prev_inline;
                    let previous = xs[..start].iter().rev().find(|x| !is_empty_str(x));
                    let next = xs[end..].iter().find(|x| !is_empty_str(x));
                    let tag = star_before || muse_emph_tag(previous, next) || muse_loose(&parts);
                    let (open, close) = match (matches!(x, Inline::Emph(_)), tag) {
                        (true, true) => ("<em>", "</em>"),
                        (true, false) => ("*", "*"),
                        (false, true) => ("<strong>", "</strong>"),
                        (false, false) => ("**", "**"),
                    };
                    after_star = !tag;
                    out += literal(open) + body + literal(close);
                    continue;
                }
                if matches!(x, Inline::Str(text) if text.strip_prefix('>').is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace)))
                    && (start == 0
                        || matches!(xs.get(start - 1), Some(Inline::LineBreak))
                        || self.options.wrap_text == WrapOption::WrapPreserve
                            && matches!(xs.get(start - 1), Some(Inline::SoftBreak)))
                {
                    out += literal("<verbatim></verbatim>");
                }
                if matches!(x, Inline::Space | Inline::SoftBreak)
                    && matches!(xs.get(index), Some(Inline::Note(_)))
                {
                    out += literal(" ");
                    continue;
                }
            }
            out += self.inline(x)?;
        }
        Ok(out)
    }

    pub(super) fn inline(&mut self, x: &'d Inline) -> Result<Doc> {
        use Format::*;
        let f = self.format;
        let doc = match x {
            Inline::Str(s) => literal(escape(f, s)),
            Inline::Space => {
                if matches!(f, T2t | Textile) {
                    literal(" ")
                } else {
                    self.breaking_space()
                }
            }
            Inline::SoftBreak => {
                if f == Textile {
                    literal(" ")
                } else if self.options.wrap_text == WrapOption::WrapPreserve {
                    layout::cr()
                } else if f == T2t {
                    literal(" ")
                } else {
                    self.breaking_space()
                }
            }
            Inline::LineBreak => match f {
                Muse if self.muse_single_line => literal("<br>"),
                Muse => literal("<br>") + layout::cr(),
                T2t => literal("\\\\\n"),
                Textile | Vimdoc => literal("\n"),
                _ => layout::cr(),
            },
            Inline::Emph(xs) => self.enclose(
                xs,
                match f {
                    Textile => ("_", "_"),
                    Muse => ("*", "*"),
                    T2t => ("//", "//"),
                    Haddock => ("/", "/"),
                    _ => ("", ""),
                },
            )?,
            Inline::Strong(xs) => self.enclose(
                xs,
                match f {
                    Textile => ("*", "*"),
                    Muse | T2t => ("**", "**"),
                    Haddock => ("__", "__"),
                    _ => ("", ""),
                },
            )?,
            Inline::Underline(xs) => self.enclose(
                xs,
                match f {
                    Textile => ("+", "+"),
                    T2t => ("__", "__"),
                    Muse => ("<u>", "</u>"),
                    Haddock => ("/", "/"),
                    _ => ("", ""),
                },
            )?,
            Inline::Strikeout(xs) => self.enclose(
                xs,
                match f {
                    Textile => ("-", "-"),
                    Muse => ("<del>", "</del>"),
                    T2t => ("--", "--"),
                    Haddock => ("~~", "~~"),
                    _ => ("", ""),
                },
            )?,
            Inline::Superscript(xs) => self.enclose(
                xs,
                match f {
                    Textile => ("[^", "^]"),
                    Muse | T2t => ("<sup>", "</sup>"),
                    _ => ("", ""),
                },
            )?,
            Inline::Subscript(xs) => self.enclose(
                xs,
                match f {
                    Textile => ("[~", "~]"),
                    Muse | T2t => ("<sub>", "</sub>"),
                    _ => ("", ""),
                },
            )?,
            Inline::SmallCaps(xs) => self.enclose(
                xs,
                if f == Muse {
                    ("<sc>", "</sc>")
                } else {
                    ("", "")
                },
            )?,
            Inline::Quoted(kind, xs) => {
                let quotes = match (f, kind) {
                    (Muse | T2t | Haddock, QuoteType::SingleQuote) => ("‘", "’"),
                    (Muse | T2t | Haddock, QuoteType::DoubleQuote) => ("“", "”"),
                    (_, QuoteType::SingleQuote) => ("'", "'"),
                    (_, QuoteType::DoubleQuote) => ("\"", "\""),
                };
                self.enclose(xs, quotes)?
            }
            Inline::Code(b) => {
                let (attr, s) = &**b;
                literal(match f {
                    Vimdoc if vim_help(s).is_some() => {
                        weavon_data::concat3("|", vim_help(s).unwrap_or(""), "|")
                    }
                    Textile => weavon_data::concat3("@", s, "@"),
                    Muse => {
                        if s.is_empty()
                            || s.contains('=')
                            || s.starts_with(char::is_whitespace)
                            || s.ends_with(char::is_whitespace)
                        {
                            weavon_data::concat3("<code>", s, "</code>")
                        } else {
                            weavon_data::concat3("=", s, "=")
                        }
                    }
                    T2t => weavon_data::concat3("``", s, "``"),
                    Haddock if attr.has_class("identifier") => weavon_data::concat3("'", s, "'"),
                    Haddock if attr.has_class("module") => weavon_data::concat3("\"", s, "\""),
                    Haddock => weavon_data::concat3("@", &(escape(f, s)), "@"),
                    Vimdoc => weavon_data::concat3("`", s, "`"),
                    _ => s.to_string(),
                })
            }
            Inline::Math(kind, s) if f == Muse => self.math(*kind, s)?,
            Inline::Math(kind, s) => literal(match f {
                Textile => weavon_data::concat3(
                    "<span class=\"math\">",
                    &(weavon_html::shared::escape_text(s, false).replace('"', "&quot;")),
                    "</span>",
                ),
                Haddock => {
                    if *kind == MathType::DisplayMath {
                        weavon_data::concat3("\\[", s, "\\]")
                    } else {
                        weavon_data::concat3("\\(", s, "\\)")
                    }
                }
                Vimdoc => weavon_data::concat3("`$", s, "$`"),
                T2t if *kind == MathType::DisplayMath => weavon_data::concat3("$$", s, "$$"),
                T2t => weavon_data::concat3("$", s, "$"),
                _ => s.to_string(),
            }),
            Inline::RawInline(b) => {
                let (format, s) = &**b;
                if f == Muse && format.as_str() != "muse" {
                    literal(weavon_data::concat5(
                        "<literal style=\"",
                        format.as_str(),
                        "\">",
                        s,
                        "</literal>",
                    ))
                } else if format.as_str() == "html" && f == Textile
                    || Format::get(format.as_str()) == Some(f)
                {
                    literal(s)
                } else {
                    Doc::default()
                }
            }
            Inline::Link(b) => {
                let (attr, xs, target) = &**b;
                self.link(attr, xs, target)?
            }
            Inline::Image(b) => {
                let (attr, xs, target) = &**b;
                self.image(attr, xs, target)?
            }
            Inline::Note(blocks) => {
                if f == T2t {
                    literal("(") + layout::chomp(self.blocks(blocks)?) + literal(")")
                } else {
                    self.notes.push(Note {
                        blocks,
                        compact: f == Textile && !self.list.is_empty(),
                    });
                    let n = self.notes.len();
                    literal(match f {
                        Haddock => weavon_data::wrap_u64("<#notes [", (n) as u64, "]>"),
                        Vimdoc => weavon_data::wrap_u64(" |footnote", (n) as u64, "|"),
                        _ => weavon_data::wrap_u64("[", (n) as u64, "]"),
                    })
                }
            }
            Inline::Span(b) if f == Textile && b.0.has_class("underline") => {
                let (_, xs) = &**b;
                self.enclose(xs, ("+", "+"))?
            }
            Inline::Span(b) if f == Muse && !b.0.is_empty() => {
                let (attr, xs) = &**b;
                let mut span = Doc::default();
                if !attr.id.is_empty() {
                    span += literal(weavon_data::concat2("#", &(attr.id)));
                    if !xs.is_empty() {
                        span += literal(" ");
                    }
                }
                if attr.id.is_empty() || !xs.is_empty() {
                    let open = attr.classes.first().map_or_else(
                        || "<class>".into(),
                        |class| weavon_data::concat3("<class name=\"", class, "\">"),
                    );
                    span += literal(open) + self.inlines(xs)? + literal("</class>");
                }
                span
            }
            Inline::Span(b) if f == Vimdoc && b.0.has_class("smallcaps") => {
                let (_, xs) = &**b;
                let doc = self.inlines(xs)?;
                literal(self.render_unwrapped(&doc)?.to_uppercase())
            }
            Inline::Span(b) if f == Haddock && !b.0.id.is_empty() && b.1.is_empty() => {
                let (attr, _) = &**b;
                literal(weavon_data::concat3("#", &(attr.id), "#"))
            }
            Inline::Span(b) => {
                let (_, xs) = &**b;
                self.inlines(xs)?
            }
            Inline::Cite(b) => {
                let (_, xs) = &**b;
                self.inlines(xs)?
            }
        };
        Ok(doc)
    }

    fn enclose(&mut self, xs: &'d [Inline], (before, after): (&str, &str)) -> Result<Doc> {
        let prev = std::mem::replace(&mut self.in_inline, true);
        let body = self.inlines(xs);
        self.in_inline = prev;
        Ok(literal(before) + body? + literal(after))
    }

    fn math(&mut self, kind: MathType, tex: &str) -> Result<Doc> {
        use weavon_archive::xml::{XmlLimits, XmlNode, XmlOptions, parse_fragment};
        let mut options = self.options.clone();
        options.template = None;
        options.wrap_text = WrapOption::WrapNone;
        options.html_math_method = weavon_core::HtmlMathMethod::PlainMath;
        let html = weavon_html::render_blocks(
            &[Block::Plain(vec![Inline::Math(
                kind,
                weavon_core::shared::text_from(tex),
            )])],
            &options,
            self.context,
        )?;
        let xml = parse_fragment(
            &html,
            &XmlLimits::from_limits(&self.context.limits),
            XmlOptions {
                html_entities: true,
                ..Default::default()
            },
        );
        let Ok(xml) = xml else {
            return Ok(literal(tex));
        };
        let mut out = Doc::default();
        let mut pending = xml
            .nodes
            .iter()
            .rev()
            .map(|node| (Some(node), ""))
            .collect::<Vec<_>>();
        while let Some((node, close)) = pending.pop() {
            match node {
                None if close == "*"
                    && matches!(pending.last(), Some((Some(XmlNode::Element(next)), _))
                    if matches!(next.name.local.as_str(), "em" | "i")) =>
                {
                    let next_emphasis = pending.pop();
                    if let Some((Some(XmlNode::Element(next)), _)) = next_emphasis {
                        pending.push((None, "*"));
                        pending.extend(next.children.iter().rev().map(|node| (Some(node), "")));
                    }
                }
                None => out += literal(close),
                Some(XmlNode::Text(text)) => {
                    if self.format == Format::Muse && text.contains(['=', '*', '[', ']']) {
                        out += literal(weavon_data::concat3("<verbatim>", text, "</verbatim>"));
                    } else {
                        out += literal(text);
                    }
                }
                Some(XmlNode::Element(element)) => {
                    let (start, close) = match (self.format, element.name.local.as_str()) {
                        (Format::Muse, "em" | "i") => ("*", "*"),
                        (_, "strong" | "b") => ("**", "**"),
                        (_, "sub") => ("<sub>", "</sub>"),
                        (_, "sup") => ("<sup>", "</sup>"),
                        _ => ("", ""),
                    };
                    out += literal(start);
                    pending.push((None, close));
                    pending.extend(element.children.iter().rev().map(|node| (Some(node), "")));
                }
            }
        }
        Ok(out)
    }

    fn link(&mut self, attr: &Attr, xs: &'d [Inline], target: &Target) -> Result<Doc> {
        let url = &target.url;
        let plain = stringify(xs);
        let auto = plain == *url || url.strip_prefix("mailto:") == Some(plain.as_str());
        let label = if self.format == Format::Haddock {
            let mut label = Doc::default();
            for x in xs {
                if let Inline::Image(b) = x {
                    let (_, alt, _) = &**b;
                    label += literal(stringify(alt));
                } else {
                    label += self.inline(x)?;
                }
            }
            label
        } else if self.format == Format::Muse {
            let mut label = Doc::default();
            for x in xs {
                if let Inline::Str(text) = x
                    && text.contains(['[', ']'])
                {
                    label += literal(weavon_data::concat3("<verbatim>", text, "</verbatim>"));
                } else {
                    label += self.inline(x)?;
                }
            }
            label
        } else {
            self.inlines(xs)?
        };
        Ok(match self.format {
            Format::Textile => {
                let label = if plain == *url { literal("$") } else { label };
                let classes = if attr.classes.is_empty() || plain == *url && attr.classes == ["uri"]
                {
                    String::new()
                } else {
                    weavon_data::concat3("(", &(attr.classes.join(" ")), ")")
                };
                layout::nowrap(
                    literal(weavon_data::concat2("\"", &classes))
                        + label
                        + literal(weavon_data::concat2("\":", url)),
                )
            }
            Format::Muse if auto && !url.starts_with("mailto:") || xs.is_empty() => {
                literal(weavon_data::concat3("[[", url, "]]"))
            }
            Format::Muse => literal(weavon_data::concat3("[[", url, "][")) + label + literal("]]"),
            Format::T2t if auto && url.starts_with("mailto:") => {
                literal(weavon_data::concat3("<", &plain, ">"))
            }
            Format::T2t if auto => literal(&plain),
            Format::T2t => {
                let url = url.strip_prefix('/').unwrap_or(url);
                layout::nowrap(literal("[") + label + literal(weavon_data::concat3(" ", url, "]")))
            }
            Format::Haddock if auto && !url.starts_with("mailto:") => {
                literal(weavon_data::concat3("<", url, ">"))
            }
            Format::Haddock => {
                layout::nowrap(literal(weavon_data::concat3("<", url, " ")) + label + literal(">"))
            }
            Format::Vimdoc => {
                if let Some(tag) = vim_url(url) {
                    let help = literal(weavon_data::concat3("|", &tag, "|"));
                    if auto || xs.is_empty() {
                        help
                    } else {
                        label + self.breaking_space() + help
                    }
                } else if url.starts_with('#') && weavon_core::shared::str_from(url, 1) == plain {
                    literal(weavon_data::concat3(
                        "|",
                        weavon_core::shared::str_from(url, 1),
                        "|",
                    ))
                } else if auto || xs.is_empty() {
                    literal(url.strip_prefix("mailto:").unwrap_or(url))
                } else {
                    label
                        + self.breaking_space()
                        + literal(url.strip_prefix("mailto:").unwrap_or(url))
                }
            }
            Format::Opml => label,
        })
    }

    fn image(&mut self, attr: &Attr, xs: &'d [Inline], target: &Target) -> Result<Doc> {
        let url = &target.url;
        let alt = if self.format == Format::Haddock {
            stringify(xs).into_string()
        } else {
            let doc = self.inlines(xs)?;
            self.render_unwrapped(&doc)?
        };
        let title: &str =
            if target.title.is_empty() || self.format == Format::Haddock && !alt.is_empty() {
                &alt
            } else {
                &target.title
            };
        let dimension = |name| {
            attr.get(name)
                .and_then(weavon_html::shared::Dimension::parse)
        };
        Ok(literal(match self.format {
            Format::Textile => {
                let (width, height) = (dimension("width"), dimension("height"));
                let style = if width.is_none() && height.is_none() {
                    String::new()
                } else {
                    let css = |value: Option<weavon_html::shared::Dimension>| {
                        value.map_or_else(
                            || "auto".into(),
                            |value| {
                                dimension_pixels(&value, self.options.dpi).map_or_else(
                                    || value.css(),
                                    |pixels| weavon_data::concat2(&pixels, "px"),
                                )
                            },
                        )
                    };
                    weavon_data::concat5("{width:", &css(width), ";height:", &css(height), ";}")
                };
                if title.is_empty() {
                    weavon_data::concat4("!", &style, url, "!")
                } else {
                    weavon_data::concat_slices(&["!", &style, url, "(", title, ")!"])
                }
            }
            Format::Muse => {
                if title.is_empty() {
                    weavon_data::concat3("[[", url, "]]")
                } else {
                    weavon_data::concat5("[[", url, "][", title, "]]")
                }
            }
            Format::T2t => {
                let pixels = |name| {
                    dimension(name).and_then(|value| dimension_pixels(&value, self.options.dpi))
                };
                let size = match (pixels("width"), pixels("height")) {
                    (width, Some(height)) => {
                        weavon_data::concat4("?", width.as_deref().unwrap_or("0"), "x", &height)
                    }
                    (Some(width), None) => weavon_data::concat2("?", &width),
                    (None, None) => String::new(),
                };
                if title.is_empty() {
                    weavon_data::concat4("[", url, &size, "]")
                } else {
                    weavon_data::concat_slices(&["[", url, &size, "|", title, "]"])
                }
            }
            Format::Haddock => {
                if title.is_empty() {
                    weavon_data::concat3("<<", url, ">>")
                } else {
                    weavon_data::concat5("<<", url, " ", title, ">>")
                }
            }
            _ => String::new(),
        }))
    }
}

fn muse_emph_tag(previous: Option<&Inline>, next: Option<&Inline>) -> bool {
    matches!(previous, Some(Inline::Str(text)) if text.ends_with(char::is_alphanumeric)
        && !muse_verbatim(text))
        || matches!(next, Some(Inline::Str(text)) if text.starts_with(char::is_alphanumeric)
            || muse_verbatim(text))
}

fn muse_emphasis_run(xs: &[Inline], start: usize) -> (Vec<&[Inline]>, usize) {
    let emph = matches!(xs.get(start), Some(Inline::Emph(_)));
    let mut parts = Vec::new();
    let mut end = start;
    for (i, x) in xs.iter().enumerate().skip(start) {
        match x {
            Inline::Emph(items) if emph => parts.push(items.as_slice()),
            Inline::Strong(items) if !emph => parts.push(items.as_slice()),
            x if is_empty_str(x) => continue,
            _ => break,
        }
        end = i + 1;
    }
    (parts, end)
}

fn is_empty_str(x: &Inline) -> bool {
    matches!(x, Inline::Str(text) if text.is_empty())
}

/// Tells whether emphasis contents are empty or start or end with white
/// space, which Muse cannot mark with `*`, so Pandoc writes a tag.
fn muse_loose(parts: &[&[Inline]]) -> bool {
    fn loose(x: Option<&Inline>, edge: fn(&str) -> Option<char>) -> bool {
        match x {
            None | Some(Inline::Space | Inline::SoftBreak) => true,
            Some(Inline::Str(text)) => edge(text).is_some_and(char::is_whitespace),
            _ => false,
        }
    }
    let nodes = || {
        parts
            .iter()
            .flat_map(|part| part.iter())
            .filter(|x| !is_empty_str(x))
    };
    loose(nodes().next(), |text| text.chars().next())
        || loose(nodes().next_back(), |text| text.chars().next_back())
}

fn muse_verbatim(text: &str) -> bool {
    text.contains(['*', '=', '#', '<', '|'])
}

fn escape(format: Format, s: &str) -> String {
    if format == Format::Muse && muse_verbatim(s) {
        let text = s.replace("</verbatim>", "<</verbatim><verbatim>/verbatim>");
        return weavon_data::concat3("<verbatim>", &text, "</verbatim>");
    }
    let mut out = String::new();
    for c in s.chars() {
        let replacement = match (format, c) {
            (Format::Textile, '<') => "&lt;",
            (Format::Textile, '>') => "&gt;",
            (Format::Textile, '&') => "&amp;",
            (Format::Textile, '"') => "&quot;",
            (Format::Textile, '*' | '+' | '-' | '@' | '_' | '|') => {
                out.push_str(&weavon_data::wrap_u64("&#", u64::from(c as u32), ";"));
                continue;
            }
            (Format::Textile | Format::Vimdoc, '’') => "'",
            (Format::Vimdoc, '—') => "---",
            (Format::Vimdoc, '–') => "--",
            (Format::Vimdoc, '…') => "...",
            (Format::Textile, '—') => " -- ",
            (Format::Textile, '–') => " - ",
            (Format::Textile, '…') => "...",
            (Format::Haddock, '/' | '\'' | '`' | '"' | '@' | '<' | '\\') => {
                out.push('\\');
                out.push(c);
                continue;
            }
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(replacement);
    }
    out
}
