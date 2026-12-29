use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Format, Inline, MathType, Target};

use super::{Index, NOTE, REFERENCE, State, attrs, first_from, html_inlines, link, strong_span};

const MACRO_BYTES: &str = "footnote:footnoteref:latexmath:asciimath:stem:image:link:mailto:xref:pass:kbd:btn:menu:icon:http://https://ftp://";
const MACRO_OFF: [u8; 18] = [
    0, 9, 21, 31, 41, 46, 52, 57, 64, 69, 74, 78, 82, 87, 92, 99, 107, 113,
];

pub(super) fn macro_at(text: &str, colon_offset: usize) -> Option<(usize, &'static str)> {
    for idx in 0..MACRO_OFF.len() - 1 {
        let name = &MACRO_BYTES[usize::from(MACRO_OFF[idx])..usize::from(MACRO_OFF[idx + 1])];
        let prefix_len = name.len() - usize::from(name.ends_with("//")) * 2;
        if let Some(start) = (colon_offset + 1).checked_sub(prefix_len)
            && weavon_core::shared::str_from(text, start).starts_with(name)
        {
            return Some((start, name));
        }
    }
    None
}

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
        // Pandoc ends the text of a link or an image at the first `]`.
        let mode = self.context.compat_mode();
        let compat = mode.is_compat();
        let labelled = name.ends_with("//") || matches!(name, "image:" | "link:" | "mailto:");
        let close = if compat && labelled {
            first_from(&index.closers, open)
        } else {
            index.brackets.get(open).copied()
        };
        let Some(close) = close.filter(|close| *close < end) else {
            return Ok(None);
        };
        let value = weavon_core::shared::str_range(text, open + 1, close);
        let mut url = target.trim_matches('+').to_owned();

        let inline = weavon_ast::match_name! { name,
            "footnote:" | "footnoteref:" => {
                if name == "footnote:" && target.is_empty() {
                    Inline::Note(vec![Block::Para(self.inline_range(
                        text,
                        index,
                        open + 1,
                        close,
                        depth + 1,
                        false,
                    )?)])
                } else {
                    let key = if name == "footnoteref:" {
                        value.split(',').next().unwrap_or("").trim()
                    } else {
                        target
                    };
                    if !target.is_empty() && !value.is_empty() && name == "footnote:" {
                        let note =
                            self.inline_range(text, index, open + 1, close, depth + 1, false)?;
                        let key = weavon_data::concat2(NOTE, key);
                        if !self.definitions.contains_key(&key) {
                            self.define(key, note);
                        }
                    }
                    Inline::raw_inline(
                        Format(weavon_core::shared::text_from(NOTE)),
                        weavon_core::shared::text_from(key),
                    )
                }
            },
            "latexmath:" | "asciimath:" | "stem:" => {
                Inline::Math(MathType::InlineMath, weavon_core::shared::text_from(value))
            },
            "image:" => {
                let mut parsed = attrs::Attributes::default();
                parsed.label(value, compat, mode);
                let position = std::mem::take(&mut parsed.position);
                image(&url, &position, parsed.finish())
            },
            "xref:" => self.xref(&url, value, depth + 1)?,
            "pass:" => {
                let nodes = html_inlines(self.html(value, depth, true)?);
                return Ok(Some((close + 1, nodes)));
            },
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
            },
            "btn:" => strong_span("button", weavon_data::concat3("[", value, "]")),
            "menu:" => {
                let mut label = String::from(target.trim());
                for part in value.split('>') {
                    label.push_str("\u{a0}›\u{a0}");
                    label.push_str(part.trim());
                }
                strong_span("menu", label)
            },
            "icon:" => {
                let mut parsed = attrs::Attributes::default();
                parsed.parse(value, mode);
                parsed.add_classes("icon");
                Inline::image(
                    parsed.attr,
                    vec![],
                    Target::new(weavon_data::concat3("./images/icons/", &url, ".png"), ""),
                )
            },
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
            },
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

pub(in crate::reader) fn image(path: &str, position: &[String], mut attr: Attr) -> Inline {
    for (value, key) in position.iter().skip(1).zip(&["width", "height"]) {
        let end = value.bytes().take_while(u8::is_ascii_digit).count();
        if end > 0 {
            let number = weavon_core::shared::str_to(value, end);
            attr.attributes.retain(|(name, _)| name != key);
            attrs::set(&mut attr, key, &weavon_data::concat2(number, "px"));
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

pub(super) fn entity(text: &str) -> Option<(char, usize)> {
    let end = text.as_bytes().iter().take(35).position(|ch| *ch == b';')?;
    let name = weavon_core::shared::str_range(text, 1, end);
    let value = if let Some(number) = name.strip_prefix('#') {
        let (number, radix) = number
            .strip_prefix(['x', 'X'])
            .map_or((number, 10), |value| (value, 16));
        char::from_u32(u32::from_str_radix(number, radix).ok()?)?
    } else {
        weavon_core::shared::named_entity(name)?.chars().next()?
    };
    Some((value, end + 1))
}

pub(super) fn email_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '+' | '-')
}

pub(super) fn email(text: &str) -> Option<&str> {
    let local = text.find(|ch| !email_char(ch))?;
    let domain = weavon_core::shared::str_from(text, local).strip_prefix('@')?;
    let end = domain
        .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '.' | '-'))
        .unwrap_or(domain.len());
    let domain = weavon_core::shared::str_to(domain, end).trim_end_matches('.');
    let (host, top) = domain.rsplit_once('.')?;
    (!host.is_empty() && top.len() >= 2)
        .then(|| weavon_core::shared::str_to(text, local + 1 + domain.len()))
}

pub(super) fn angle_link(text: &str) -> Option<(&str, usize)> {
    let value = text.strip_prefix('<')?;
    let end = value.find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '<' | '>'))?;
    if value.as_bytes().get(end).copied().unwrap_or(0) != b'>' {
        return None;
    }
    let value = weavon_core::shared::str_to(value, end);
    has_scheme(value).then_some((value, end + 2))
}

pub(super) fn has_scheme(text: &str) -> bool {
    text.starts_with("http://") || text.starts_with("https://") || text.starts_with("ftp://")
}

pub(super) fn auto_link(url: &str) -> Inline {
    let label = vec![Inline::Str(weavon_core::shared::text_from(url))];
    Inline::link(Attr::default(), label, Target::new(url, ""))
}
