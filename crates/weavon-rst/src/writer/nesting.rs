//! Inline markup cannot hold other markup, needs text between its marks, and
//! needs a space or a permitted character on each side.

use weavon_ast::walk::{VisitorMut, walk_mut};
use weavon_ast::{Format, Inline, MathType};
use weavon_core::FormatId;

pub(super) fn flatten(inlines: &[Inline]) -> Vec<Inline> {
    struct Flatten;
    impl VisitorMut for Flatten {
        fn inlines(&mut self, inlines: &mut Vec<Inline>) {
            *inlines = flatten_level(std::mem::take(inlines));
        }
    }
    let mut out = inlines.to_vec();
    walk_mut(&mut out, &mut Flatten);
    out
}

fn flatten_level(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut parts = Vec::with_capacity(inlines.len());
    for inline in inlines {
        if content(&inline).is_some_and(|content| !content.is_empty()) {
            divide(inline, &mut parts);
        } else {
            parts.push(inline);
        }
    }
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

fn divide(mut outer: Inline, out: &mut Vec<Inline>) {
    let mut parts: Vec<Inline> = Vec::new();
    if holds_text_only(&outer) {
        let inner = content_mut(&mut outer).map(std::mem::take);
        let mut open = false;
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
                parts.push(outer.clone());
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
            let is_text = |inline: &Inline| !matches!(inline, Inline::Space | Inline::SoftBreak);
            inner.truncate(inner.iter().rposition(is_text).map_or(0, |end| end + 1));
            inner.drain(..inner.iter().position(is_text).unwrap_or(0));
        }
        out.extend(edges.0.then_some(Inline::Space));
        out.push(part);
        out.extend(edges.1.then_some(Inline::Space));
    }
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
