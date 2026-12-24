//! Inline markup cannot hold other markup, needs text between its marks, and
//! needs a space or a permitted character on each side.

use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Block, Caption, Format, Inline, MathType, MetaValue, Row, Text};
use weavon_core::{Context, FormatId};

use super::too_much_repeated;
use crate::CrateResult as Result;

pub(super) const NEW_INLINE_BYTES: usize = 256;
const FREE_NEW_INLINES: usize = 8;

pub(super) const EXTRA_TABLE_LEVELS: usize = 1;

/// `true` means that [`flatten`] changes nothing. `false` does not mean that
/// it changes something.
pub(super) fn is_flat(inlines: &[Inline], depth: usize) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    let mut last: Option<&Inline> = None;
    let mut last_is_plain = true;
    inlines.iter().all(|inline| {
        let before = last.replace(inline);
        let is_plain = match inline {
            Inline::Str(text) => !text.is_empty(),
            other => is_space(other),
        };
        if std::mem::replace(&mut last_is_plain, is_plain) && is_plain {
            return true;
        }
        let is_joined = before.is_none_or(|before| {
            (!is_markup(before) || can_follow(inline))
                && (!is_markup(inline) || can_precede(before))
                && !(is_display_math(before) && matches!(inline, Inline::Space))
        });
        is_joined && (is_plain || is_flat_inline(inline, depth))
    })
}

fn is_flat_inline(inline: &Inline, depth: usize) -> bool {
    match inline {
        Inline::Str(_) => return false,
        Inline::Note(blocks) => {
            return blocks.iter().all(|block| {
                matches!(block, Block::Plain(text) | Block::Para(text)
                    if is_flat(text, depth.saturating_sub(1)))
            });
        }
        Inline::Cite(b) => {
            let mut hidden = b.0.iter().flat_map(|cite| [&cite.prefix, &cite.suffix]);
            if !hidden.all(|text| is_flat(text, depth)) {
                return false;
            }
        }
        _ => {}
    }
    let Some(inner) = content(inline) else {
        return true;
    };
    let is_whole = |child: &Inline| {
        !holds_text_only(child) || matches!((inline, child), (Inline::Link(_), Inline::Image(_)))
    };
    let is_edge =
        |child: Option<&Inline>| !matches!(child, None | Some(Inline::Space | Inline::SoftBreak));
    if inner.is_empty() {
        return matches!(inline, Inline::Link(_) | Inline::Image(_));
    }
    (!holds_text_only(inline) || inner.iter().all(is_whole))
        && (!is_markup(inline) || is_edge(inner.first()) && is_edge(inner.last()))
        && is_flat(inner, depth)
}

pub(super) fn flatten(
    inlines: &[Inline],
    context: &Context,
    extra_bytes: &mut usize,
) -> Result<Vec<Inline>> {
    let mut visitor = Flatten {
        context,
        extra_bytes: *extra_bytes,
        result: Ok(()),
    };
    let mut out = inlines.to_vec();
    walk_mut(&mut out, &mut visitor);
    *extra_bytes = visitor.extra_bytes.min(*extra_bytes);
    visitor.result.map(|()| out)
}

struct Flatten<'a> {
    context: &'a Context,
    extra_bytes: usize,
    result: Result<()>,
}

impl VisitorMut for Flatten<'_> {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        if self.result.is_ok() {
            self.result = self.flatten_list(inlines);
        }
    }
}

impl Flatten<'_> {
    fn flatten_list(&mut self, inlines: &mut Vec<Inline>) -> Result<()> {
        let list = std::mem::take(inlines);
        let free = list
            .len()
            .saturating_mul(FREE_NEW_INLINES * NEW_INLINE_BYTES);
        self.extra_bytes = self.extra_bytes.saturating_add(free);
        let mut parts = Vec::with_capacity(list.len());
        for inline in list {
            if content(&inline).is_some_and(|content| !content.is_empty()) {
                self.divide(inline, &mut parts)?;
            } else {
                parts.push(inline);
            }
        }
        *inlines = self.separate(parts)?;
        Ok(())
    }

    fn charge(&mut self, text_bytes: usize) -> Result<()> {
        self.context.check_deadline()?;
        let left = self.extra_bytes.checked_sub(NEW_INLINE_BYTES + text_bytes);
        self.extra_bytes = left.ok_or_else(too_much_repeated)?;
        Ok(())
    }

    fn divide(&mut self, mut outer: Inline, out: &mut Vec<Inline>) -> Result<()> {
        let mut parts: Vec<Inline> = Vec::new();
        if holds_text_only(&outer) {
            let inner = content_mut(&mut outer).map(std::mem::take);
            let mut open = false;
            let mut repeated = false;
            for mut inline in inner.unwrap_or_default() {
                if matches!(
                    (&outer, &inline),
                    (_, Inline::Link(_)) | (Inline::Emph(_), Inline::Strong(_))
                ) {
                    open = matches!((&outer, &inline), (Inline::Link(a), Inline::Link(b))
                        if (&a.0, &a.2) == (&b.0, &b.2));
                    parts.push(inline);
                    continue;
                }
                if !open {
                    if std::mem::replace(&mut repeated, true) {
                        self.charge(address_size(&outer))?;
                    }
                    parts.push(outer.clone());
                    // The text shows no citations or attributes. The empty pair
                    // keeps the rule for a span that has attributes.
                    match &mut outer {
                        Inline::Cite(b) => b.0.clear(),
                        Inline::Span(b) => {
                            b.0 = Attr::default();
                            b.0.attributes.push(Default::default());
                        }
                        _ => {}
                    }
                    open = true;
                }
                let Some(target) = parts.last_mut().and_then(content_mut) else {
                    continue;
                };
                let whole = !holds_text_only(&inline)
                    || matches!((&outer, &inline), (Inline::Link(_), Inline::Image(_)));
                match content_mut(&mut inline).filter(|_| !whole) {
                    Some(inner) => target.append(inner),
                    None => target.push(inline),
                }
            }
        } else {
            parts.push(outer);
        }
        for mut part in parts {
            let mut edges = (false, false);
            if is_markup(&part)
                && let Some(inner) = content_mut(&mut part)
            {
                let is_space = |inline: Option<&Inline>| matches!(inline, Some(Inline::Space));
                edges = (is_space(inner.first()), is_space(inner.last()));
                let is_text =
                    |inline: &Inline| !matches!(inline, Inline::Space | Inline::SoftBreak);
                inner.truncate(inner.iter().rposition(is_text).map_or(0, |end| end + 1));
                inner.drain(..inner.iter().position(is_text).unwrap_or(0));
            }
            out.extend(edges.0.then_some(Inline::Space));
            out.push(part);
            out.extend(edges.1.then_some(Inline::Space));
        }
        Ok(())
    }

    fn separate(&mut self, mut parts: Vec<Inline>) -> Result<Vec<Inline>> {
        // Only the first display formula of a list takes the spaces after it.
        if let Some(math) = parts.iter().position(is_display_math) {
            let spaces = parts.iter().skip(math + 1);
            let spaces = spaces.take_while(|i| matches!(i, Inline::Space)).count();
            parts.drain(math + 1..=math + spaces);
        }
        let mut out: Vec<Inline> = Vec::with_capacity(parts.len());
        for inline in parts {
            let last = out.last();
            let dropped = match &inline {
                Inline::Str(text) => text.is_empty(),
                Inline::Link(_) | Inline::Image(_) => false,
                other => content(other).is_some_and(<[Inline]>::is_empty),
            };
            if dropped {
                continue;
            }
            if last.is_some_and(|last| {
                is_markup(last) && !can_follow(&inline) || is_markup(&inline) && !can_precede(last)
            }) {
                self.charge(0)?;
                out.push(separator());
            }
            out.push(inline);
        }
        Ok(out)
    }
}

fn address_size(outer: &Inline) -> usize {
    let (Inline::Link(b) | Inline::Image(b)) = outer else {
        return 0;
    };
    let (attr, _, target) = &**b;
    let size = |text: &Text| text.len() + size_of::<Text>();
    let mut sum = size(&attr.id) + size(&target.url) + size(&target.title);
    for class in &attr.classes {
        sum += size(class);
    }
    for (name, value) in &attr.attributes {
        sum += size(name) + size(value);
    }
    sum
}

pub(super) fn nests_within(blocks: &[Block], depth: usize) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    let text = |inlines: &[Inline]| inlines_nest_within(inlines, depth);
    let items = |items: &[Vec<Block>]| items.iter().all(|blocks| nests_within(blocks, depth));
    let rows = |rows: &[Row]| {
        let mut cells = rows.iter().flat_map(|row| &row.cells);
        let depth = depth.saturating_sub(EXTRA_TABLE_LEVELS);
        cells.all(|cell| nests_within(&cell.content, depth))
    };
    let caption = |caption: &Caption| {
        caption.short.iter().all(|inlines| text(inlines)) && nests_within(&caption.long, depth)
    };
    blocks.iter().all(|block| match block {
        Block::Plain(inlines) | Block::Para(inlines) => text(inlines),
        Block::Header(b) => text(&b.2),
        Block::LineBlock(lines) => lines.iter().all(|line| text(line)),
        Block::BlockQuote(blocks) => nests_within(blocks, depth),
        Block::Div(b) => nests_within(&b.1, depth),
        Block::BulletList(list) => items(list),
        Block::OrderedList(b) => items(&b.1),
        Block::DefinitionList(list) => {
            let mut list = list.iter();
            list.all(|(term, definitions)| text(term) && items(definitions))
        }
        Block::Figure(b) => caption(&b.1) && nests_within(&b.2, depth),
        Block::Table(table) => {
            let mut bodies = table.bodies.iter();
            caption(&table.caption)
                && rows(&table.head.rows)
                && bodies.all(|body| rows(&body.head) && rows(&body.body))
                && rows(&table.foot.rows)
        }
        Block::CodeBlock(_) | Block::RawBlock(_) | Block::HorizontalRule => true,
    })
}

pub(super) fn meta_nests_within(value: &MetaValue, depth: usize) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    match value {
        MetaValue::MetaMap(map) => map.values().all(|value| meta_nests_within(value, depth)),
        MetaValue::MetaList(list) => list.iter().all(|value| meta_nests_within(value, depth)),
        MetaValue::MetaInlines(inlines) => inlines_nest_within(inlines, depth),
        MetaValue::MetaBlocks(blocks) => nests_within(blocks, depth),
        MetaValue::MetaBool(_) | MetaValue::MetaString(_) => true,
    }
}

pub(super) fn inlines_nest_within(inlines: &[Inline], depth: usize) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    inlines.iter().all(|inline| match inline {
        Inline::Str(_) | Inline::Space => true,
        Inline::Note(blocks) => nests_within(blocks, depth),
        Inline::Cite(b) => {
            let mut parts = b.0.iter().flat_map(|cite| [&cite.prefix, &cite.suffix]);
            parts.all(|part| inlines_nest_within(part, depth)) && inlines_nest_within(&b.1, depth)
        }
        other => content(other).is_none_or(|inner| inlines_nest_within(inner, depth)),
    })
}

fn content(inline: &Inline) -> Option<&[Inline]> {
    match inline {
        Inline::Emph(content)
        | Inline::Underline(content)
        | Inline::Strong(content)
        | Inline::Strikeout(content)
        | Inline::Superscript(content)
        | Inline::Subscript(content)
        | Inline::SmallCaps(content)
        | Inline::Quoted(_, content) => Some(content),
        Inline::Cite(b) => Some(&b.1),
        Inline::Span(b) => Some(&b.1),
        Inline::Link(b) | Inline::Image(b) => Some(&b.1),
        _ => None,
    }
}

fn content_mut(inline: &mut Inline) -> Option<&mut Vec<Inline>> {
    match inline {
        Inline::Emph(content)
        | Inline::Underline(content)
        | Inline::Strong(content)
        | Inline::Strikeout(content)
        | Inline::Superscript(content)
        | Inline::Subscript(content)
        | Inline::SmallCaps(content)
        | Inline::Quoted(_, content) => Some(content),
        Inline::Cite(b) => Some(&mut b.1),
        Inline::Span(b) => Some(&mut b.1),
        Inline::Link(b) | Inline::Image(b) => Some(&mut b.1),
        _ => None,
    }
}

fn holds_text_only(inline: &Inline) -> bool {
    match inline {
        Inline::Quoted(..) => false,
        Inline::Span(b) => !b.0.attributes.is_empty(),
        other => content(other).is_some(),
    }
}

fn is_markup(inline: &Inline) -> bool {
    match inline {
        Inline::Cite(_) | Inline::Span(_) => {
            content(inline).is_some_and(|content| content.first().is_some_and(is_markup))
        }
        Inline::Code(_) | Inline::Math(..) => true,
        other => holds_text_only(other),
    }
}

fn is_display_math(inline: &Inline) -> bool {
    matches!(inline, Inline::Math(MathType::DisplayMath, _))
}

fn can_precede(inline: &Inline) -> bool {
    match inline {
        Inline::Str(text) => {
            text.ends_with(|c: char| c.is_whitespace() || "\"'(-/:<[{\u{2013}\u{2014}".contains(c))
        }
        other => is_space(other),
    }
}

fn can_follow(inline: &Inline) -> bool {
    match inline {
        Inline::Str(text) => text.starts_with(|c: char| {
            c.is_whitespace() || "!\"'),-./:;>?\\]}\u{2013}\u{2014}".contains(c)
        }),
        other => is_space(other),
    }
}

/// Ends markup and shows as nothing.
fn separator() -> Inline {
    let format = Format(FormatId::Rst.as_str().into());
    Inline::RawInline(Box::new((format, "\\ ".into())))
}

fn is_space(inline: &Inline) -> bool {
    matches!(
        inline,
        Inline::Space | Inline::SoftBreak | Inline::LineBreak
    )
}

#[cfg(test)]
mod tests {
    use weavon_ast::{Citation, CitationMode, MathType, Target};

    use super::*;

    #[test]
    fn flat_inlines_are_those_that_flatten_keeps() {
        let string = |text: &str| Inline::Str(text.into());
        let plain = [
            string("a"),
            string("."),
            string(""),
            Inline::Space,
            Inline::SoftBreak,
            Inline::LineBreak,
            Inline::code(Attr::default(), "c".into()),
            Inline::Math(MathType::DisplayMath, "m".into()),
        ];
        let wrap = |inner: Vec<Inline>| {
            [
                Inline::Emph(inner.clone()),
                Inline::Strong(inner.clone()),
                Inline::span(Attr::default(), inner.clone()),
                Inline::Note(vec![Block::Para(inner.clone())]),
                Inline::image(Attr::default(), inner.clone(), Target::new("i", "")),
                Inline::link(Attr::default(), inner, Target::new("u", "")),
            ]
        };
        let one = plain.iter().flat_map(|inline| wrap(vec![inline.clone()]));
        let one = [wrap(vec![]).to_vec(), one.collect()].concat();
        let two = one.iter().flat_map(|inline| wrap(vec![inline.clone()]));
        let all = [plain.to_vec(), one.clone(), two.collect()].concat();
        let mut flat = 0;
        for first in &all {
            for second in &all {
                let text = [first.clone(), second.clone(), string("b")];
                if is_flat(&text, 16) {
                    flat += 1;
                    let kept = flatten(&text, &Context::pure(), &mut usize::MAX.clone()).unwrap();
                    assert_eq!(kept, text);
                }
            }
        }
        assert!(flat > 1000, "{flat}");
    }

    #[test]
    fn a_divided_span_or_citation_keeps_one_copy_of_its_hidden_text() {
        let string = |text: &str| Inline::Str(text.into());
        let link = || Inline::link(Attr::default(), vec![string("x")], Target::new("u", ""));
        let text = (0..4_000).flat_map(|_| [link(), string("a")]);
        let text = text.collect::<Vec<_>>();
        let mut attr = Attr::default();
        attr.attributes.push(("k".into(), "v".into()));
        let citation = Citation {
            id: "c".into(),
            prefix: vec![string("p")],
            suffix: Vec::new(),
            mode: CitationMode::NormalCitation,
            note_num: 0,
            hash: 0,
        };
        let cite = Inline::Cite(Box::new((vec![citation], text.clone())));
        for outer in [Inline::span(attr, text), cite] {
            let parts = flatten(&[outer], &Context::pure(), &mut 0).unwrap();
            let hidden = parts.iter().filter(|part| match part {
                Inline::Span(b) => b.0.get("k").is_some(),
                Inline::Cite(b) => !b.0.is_empty(),
                _ => false,
            });
            assert_eq!(hidden.count(), 1);
            assert!(parts.len() > 8_000);
        }
    }
}
