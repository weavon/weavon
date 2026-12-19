//! The inline list with the join rules of the `Inlines` monoid of
//! `pandoc-types` 1.23.1 (`Text.Pandoc.Builder`, BSD-3-Clause; see `NOTICE.md`).

use weavon_ast::Inline;
use weavon_core::shared::PushCold as _;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Inlines(pub Vec<Inline>);

impl Inlines {
    pub fn push(&mut self, inline: Inline) {
        let Some(last) = self.0.last_mut() else {
            self.0.push(inline);
            return;
        };
        match (last, inline) {
            (Inline::Space, Inline::Space)
            | (Inline::SoftBreak, Inline::Space | Inline::SoftBreak)
            | (Inline::LineBreak, Inline::Space | Inline::SoftBreak) => {}
            (last @ Inline::Space, Inline::SoftBreak) => *last = Inline::SoftBreak,
            (last @ (Inline::Space | Inline::SoftBreak), Inline::LineBreak) => {
                *last = Inline::LineBreak;
            }
            (Inline::Str(a), Inline::Str(b)) if !a.is_empty() && !b.is_empty() => a.push_str(&b),
            (Inline::Emph(a), Inline::Emph(b))
            | (Inline::Underline(a), Inline::Underline(b))
            | (Inline::Strong(a), Inline::Strong(b))
            | (Inline::Subscript(a), Inline::Subscript(b))
            | (Inline::Superscript(a), Inline::Superscript(b))
            | (Inline::Strikeout(a), Inline::Strikeout(b)) => a.extend(b),
            (_, inline) => self.0.push(inline),
        }
    }

    #[inline]
    pub fn push_str(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(Inline::Str(last)) = self.0.last_mut()
            && !last.is_empty()
        {
            last.push_str(text);
            return;
        }
        self.0.push(Inline::Str(weavon_ast::Text::new(text)));
    }

    #[inline]
    pub fn push_char(&mut self, ch: char) {
        if let Some(Inline::Str(last)) = self.0.last_mut()
            && !last.is_empty()
        {
            last.push_cold(ch);
            return;
        }
        let mut text = weavon_ast::Text::default();
        text.push_cold(ch);
        self.0.push(Inline::Str(text));
    }

    /// Appends a list. Only the two inlines at the border can join.
    pub fn append(&mut self, other: Inlines) {
        let mut rest = other.0.into_iter();
        if let Some(first) = rest.next() {
            self.push(first);
            self.0.extend(rest);
        }
    }

    /// Appends a list, draining `other` in place so its buffer can be reused.
    #[inline]
    pub fn append_from(&mut self, other: &mut Inlines) {
        let mut rest = other.0.drain(..);
        if let Some(first) = rest.next() {
            self.push(first);
            self.0.extend(rest);
        }
    }

    /// Drains all items into an exact-capacity vector, leaving `self.0` empty
    /// with its capacity intact for scratch reuse.
    #[inline]
    pub fn drain_exact(&mut self) -> Vec<Inline> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let mut exact = Vec::with_capacity(self.0.len());
        exact.append(&mut self.0);
        exact
    }

    /// Trims leading and trailing spaces/soft breaks and drains remaining items
    /// into an exact-capacity vector, leaving `self.0` empty with its capacity intact.
    #[inline]
    pub fn drain_trimmed_exact(&mut self) -> Vec<Inline> {
        weavon_core::shared::drain_trimmed_exact(&mut self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_rules_of_the_monoid() {
        let mut list = Inlines::default();
        list.push_str("a");
        list.push_str("b");
        list.push(Inline::Space);
        list.push(Inline::SoftBreak);
        list.push(Inline::Space);
        list.push(Inline::Emph(vec![Inline::Str("c".into())]));
        list.push(Inline::Emph(vec![Inline::Str("d".into())]));
        assert_eq!(
            list.0,
            vec![
                Inline::Str("ab".into()),
                Inline::SoftBreak,
                Inline::Emph(vec![Inline::Str("c".into()), Inline::Str("d".into())]),
            ]
        );
    }
}
