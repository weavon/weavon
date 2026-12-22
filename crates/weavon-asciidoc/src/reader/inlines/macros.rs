use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Format, Inline, MathType, Target, Text};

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
        let Some(close) = index
            .brackets
            .get(open)
            .copied()
            .filter(|close| *close < end)
        else {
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
            "image:" => self.image(&url, value, depth + 1)?,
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
                parsed.parse(value);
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
                let mut attr = Attr::default();
                let label = if value.is_empty() {
                    vec![Inline::Str(weavon_core::shared::text_from(url.as_str()))]
                } else if value.starts_with('"')
                    && let Some((label, options)) =
                        weavon_core::shared::str_from(value, 1).split_once('"')
                {
                    let mut parsed = attrs::Attributes::default();
                    parsed.parse(options.trim_start_matches(','));
                    attr = parsed.finish();
                    self.inlines(label, depth + 1)?
                } else {
                    self.inline_range(text, index, open + 1, close, depth + 1, false)?
                };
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

    pub(in crate::reader) fn image(
        &mut self,
        path: &str,
        value: &str,
        _depth: usize,
    ) -> Result<Inline> {
        let mut fields = attrs::fields(value);
        let mut label = String::new();
        let mut attr = Attr::default();
        let mut title = String::new();
        for (index, field) in fields.by_ref().enumerate() {
            let field = field.trim();
            let (key, value) = field.split_once('=').unwrap_or({
                (
                    match index {
                        0 => "alt",
                        1 => "width",
                        2 => "height",
                        _ => "",
                    },
                    field,
                )
            });
            let value = attrs::unquote(value);
            match key {
                "alt" => label = value.into(),
                "title" => title = value.into(),
                "width" | "height" => {
                    let number =
                        value.trim_end_matches(|ch: char| !ch.is_ascii_digit() && ch != '.');
                    if !number.is_empty() {
                        attr.attributes.push((
                            weavon_core::shared::text_from(key),
                            weavon_core::shared::text_owned(weavon_data::concat2(number, "px")),
                        ));
                    }
                }
                "role" => attr.classes.extend(value.split_whitespace().map(Text::new)),
                _ if !key.is_empty() => attr.attributes.push((
                    weavon_core::shared::text_from(key),
                    weavon_core::shared::text_from(value),
                )),
                _ => {}
            }
        }
        Ok(Inline::image(
            attr,
            label
                .split_whitespace()
                .enumerate()
                .flat_map(|(i, word)| {
                    (i > 0)
                        .then_some(Inline::Space)
                        .into_iter()
                        .chain(std::iter::once(Inline::Str(
                            weavon_core::shared::text_from(word),
                        )))
                })
                .collect(),
            Target::new(path, title),
        ))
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
