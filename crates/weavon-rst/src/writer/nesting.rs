//! Inline markup cannot hold other markup, needs text between its marks, and
//! needs a space or a permitted character on each side.

use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Attr, Block, Caption, Format, Inline, MathType, Row, Text};
use weavon_core::FormatId;

/// Returns `None` when the copies of link addresses need more than `left` bytes.
pub(super) fn flatten(inlines: &[Inline], left: &mut usize) -> Option<Vec<Inline>> {
    let mut visitor = Flatten { left: Some(*left) };
    let mut out = inlines.to_vec();
    walk_mut(&mut out, &mut visitor);
    *left = visitor.left?;
    Some(out)
}

struct Flatten {
    left: Option<usize>,
}

impl VisitorMut for Flatten {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        let level = std::mem::take(inlines);
        let mut parts = Vec::with_capacity(level.len());
        for inline in level {
            if content(&inline).is_some_and(|content| !content.is_empty()) {
                self.divide(inline, &mut parts);
            } else {
                parts.push(inline);
            }
        }
        *inlines = separate(parts);
    }
}

impl Flatten {
    fn divide(&mut self, mut outer: Inline, out: &mut Vec<Inline>) {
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
                        let left = self
                            .left
                            .and_then(|left| left.checked_sub(address_size(&outer)));
                        self.left = left;
                        if left.is_none() {
                            return;
                        }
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
    }
}

fn address_size(outer: &Inline) -> usize {
    let (Inline::Link(b) | Inline::Image(b)) = outer else {
        return 0;
    };
    let (attr, _, target) = &**b;
    let texts = [&attr.id, &target.url, &target.title].into_iter();
    let texts = texts.chain(&attr.classes);
    let texts = texts.chain(attr.attributes.iter().flat_map(|(k, v)| [k, v]));
    texts.map(|text| text.len() + size_of::<Text>()).sum()
}

pub(super) fn nests_within(blocks: &[Block], depth: usize) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    let text = |inlines: &[Inline]| inlines_nest_within(inlines, depth);
    let items = |items: &[Vec<Block>]| items.iter().all(|blocks| nests_within(blocks, depth));
    let rows = |rows: &[Row]| {
        let mut cells = rows.iter().flat_map(|row| &row.cells);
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

pub(super) fn inlines_nest_within(inlines: &[Inline], depth: usize) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return false;
    };
    inlines.iter().all(|inline| match inline {
        Inline::Note(blocks) => nests_within(blocks, depth),
        Inline::Cite(b) => {
            let mut parts = b.0.iter().flat_map(|cite| [&cite.prefix, &cite.suffix]);
            parts.all(|part| inlines_nest_within(part, depth)) && inlines_nest_within(&b.1, depth)
        }
        other => content(other).is_none_or(|inner| inlines_nest_within(inner, depth)),
    })
}

fn separate(mut parts: Vec<Inline>) -> Vec<Inline> {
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
            out.push(separator());
        }
        out.push(inline);
    }
    out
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
    use weavon_ast::{Citation, CitationMode, Target};

    use super::*;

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
            let parts = flatten(&[outer], &mut 0).unwrap();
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
