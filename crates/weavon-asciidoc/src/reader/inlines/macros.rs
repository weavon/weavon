use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Format, Inline, MathType, Target};

use super::{Index, NOTE, REFERENCE, State, attrs, html_inlines, inline_cost, link, strong_span};

pub(super) const MACROS: &[&str] = &[
    "footnote:",
    "footnoteref:",
    "latexmath:",
    "asciimath:",
    "stem:",
    "image:",
    "link:",
    "mailto:",
    "xref:",
    "pass:",
    "kbd:",
    "btn:",
    "menu:",
    "icon:",
    "http://",
    "https://",
    "ftp://",
];

impl State<'_> {
    pub(super) fn inline_macro(
        &mut self,
        text: &str,
        index: &Index,
        start: usize,
        end: usize,
        depth: usize,
    ) -> Result<Option<(usize, Vec<Inline>)>> {
        let Some(&(name, stop)) = index.macros.get(start).filter(|(_, stop)| *stop < end) else {
            return Ok(None);
        };
        let body = weavon_core::shared::str_range(text, start + name.len(), end);
        let (target, open) = if let Some(rest) = body.strip_prefix("pass:[")
            && let Some(close) = index
                .brackets
                .get(start + name.len() + 5)
                .filter(|i| **i < end)
            && weavon_core::shared::str_range(text, *close + 1, end).starts_with('[')
        {
            (
                weavon_core::shared::str_to(rest, close - start - name.len() - 6),
                *close + 1,
            )
        } else {
            (
                weavon_core::shared::str_range(text, start + name.len(), stop),
                stop,
            )
        };
        // The text of a link or an image has no brackets in compat mode.
        let mode = self.context.compat_mode();
        let compat = mode.is_compat();
        let labelled = name.ends_with("//") || matches!(name, "image:" | "link:" | "mailto:");
        let close = if compat && labelled {
            let label = weavon_core::shared::str_range(text, open, end);
            label.find(']').map(|close| open + close)
        } else {
            index.brackets.get(open).copied()
        };
        let Some(close) = close.filter(|close| *close < end) else {
            return Ok(None);
        };
        let value = weavon_core::shared::str_range(text, open + 1, close);
        let mut url = target.trim_matches('+').to_owned();

        let inline = match name {
            "footnote:" if target.is_empty() => Inline::Note(vec![Block::Para(
                self.inline_range(text, index, open + 1, close, depth + 1, false)?,
            )]),
            "footnote:" | "footnoteref:" => {
                let key = if name == "footnoteref:" {
                    value.split(',').next().unwrap_or("").trim()
                } else {
                    target
                };
                if !target.is_empty() && !value.is_empty() && name == "footnote:" {
                    let note = self.inline_range(text, index, open + 1, close, depth + 1, false)?;
                    let cost = inline_cost(&note);
                    if !self.notes.iter().any(|(k, _)| k.as_str() == key) {
                        self.notes
                            .push((weavon_core::shared::text_from(key), (note, cost)));
                    }
                }
                Inline::raw_inline(
                    Format(weavon_core::shared::text_from(NOTE)),
                    weavon_core::shared::text_from(key),
                )
            }
            "latexmath:" | "asciimath:" | "stem:" => {
                Inline::Math(MathType::InlineMath, weavon_core::shared::text_from(value))
            }
            "image:" => {
                let mut parsed = attrs::Attributes::default();
                parsed.label(value, compat, mode);
                let position = std::mem::take(&mut parsed.position);
                image(&url, &position, parsed.finish())
            }
            "xref:" => self.xref(&url, value, depth + 1)?,
            "pass:" => {
                let nodes = html_inlines(self.html(value, depth, true)?);
                return Ok(Some((close + 1, nodes)));
            }
            "kbd:" => {
                let mut nodes = Vec::new();
                for key in value.split('+') {
                    if !nodes.is_empty() {
                        nodes.push(Inline::Str(weavon_core::shared::text_from("+")));
                    }
                    self.mark(NodeKind::Span, key);
                    nodes.push(strong_span("kbd", key.into()));
                }
                return Ok(Some((close + 1, nodes)));
            }
            "btn:" => strong_span("button", weavon_data::concat3("[", value, "]")),
            "menu:" => strong_span(
                "menu",
                std::iter::once(target)
                    .chain(value.split('>'))
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join("\u{a0}›\u{a0}"),
            ),
            "icon:" => {
                let mut parsed = attrs::Attributes::default();
                parsed.parse(value, mode);
                parsed
                    .attr
                    .classes
                    .push(weavon_core::shared::text_from("icon"));
                Inline::image(
                    parsed.attr,
                    vec![],
                    Target::new(weavon_data::concat3("./images/icons/", &url, ".png"), ""),
                )
            }
            _ => {
                if !matches!(name, "link:" | "mailto:") {
                    url.insert_str(0, name);
                }
                let mut parsed = attrs::Attributes::default();
                let bare = name.ends_with("//");
                if compat && !bare || value.starts_with('"') || value.contains('=') {
                    parsed.label(value, compat && !bare, mode);
                } else {
                    parsed.position.push(value.trim_end().into());
                }
                let label = parsed.position.first().map_or("", String::as_str);
                let label = if label.is_empty() {
                    vec![Inline::Str(weavon_core::shared::text_from(url.as_str()))]
                } else if value.starts_with(label) {
                    self.inline_range(
                        text,
                        index,
                        open + 1,
                        open + 1 + label.len(),
                        depth + 1,
                        false,
                    )?
                } else {
                    self.inlines(label, depth + 1)?
                };
                let attr = parsed.finish();
                Inline::link(attr, label, Target::new(url, ""))
            }
        };
        if value.trim() != "" && name.starts_with("footnote") {
            self.mark(NodeKind::Para, value);
        }
        self.mark_inline(
            &inline,
            weavon_core::shared::str_range(text, start, close + 1),
        );
        Ok(Some((close + 1, vec![inline])))
    }

    pub(super) fn xref(&mut self, key: &str, label: &str, depth: usize) -> Result<Inline> {
        if label.is_empty() {
            return Ok(Inline::raw_inline(
                Format(weavon_core::shared::text_from(REFERENCE)),
                weavon_core::shared::text_from(key),
            ));
        }
        Ok(link(key, self.inlines(label.trim(), depth)?))
    }
}

/// An image with a text, a width, and a height from `position`.
pub(in crate::reader) fn image(path: &str, position: &[String], mut attr: Attr) -> Inline {
    for (key, value) in ["width", "height"].into_iter().zip(position.iter().skip(1)) {
        let number = value
            .split(|ch: char| !ch.is_ascii_digit())
            .next()
            .unwrap_or("");
        if !number.is_empty() {
            attr.attributes.retain(|(name, _)| name != key);
            attr.attributes.push((
                weavon_core::shared::text_from(key),
                weavon_core::shared::text_owned(weavon_data::concat2(number, "px")),
            ));
        }
    }
    let mut text = Vec::new();
    for line in position.first().map_or("", String::as_str).split('\n') {
        if !text.is_empty() {
            text.push(Inline::SoftBreak);
        }
        text.extend(super::plain_text(line));
    }
    Inline::image(attr, text, Target::new(path, ""))
}
