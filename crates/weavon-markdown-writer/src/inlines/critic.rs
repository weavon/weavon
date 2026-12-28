use super::*;

/// Returns the first class of a span that is a CriticMarkup kind:
/// `insertion`, `deletion`, `mark` or `comment`.
pub(super) fn critic_kind(attr: &Attr) -> Option<&'static str> {
    attr.classes.iter().find_map(|class| {
        ["insertion", "deletion", "mark", "comment"]
            .into_iter()
            .find(|kind| class == kind)
    })
}

/// Returns the CriticMarkup delimiters of a kind from [`critic_kind`].
pub(super) fn critic_marks(kind: &str) -> (&'static str, &'static str) {
    weavon_ast::match_name! { kind,
        "insertion" => ("{++", "++}"),
        "deletion" => ("{--", "--}"),
        "mark" => ("{==", "==}"),
        _ => ("{>>", "<<}"),
    }
}

/// Returns the key that pairs the start and the end mark of a comment:
/// the `comment-id` attribute, or the `id` attribute, or the identifier.
fn comment_key(attr: &Attr) -> Option<&str> {
    attr.get("comment-id")
        .or_else(|| attr.get("id"))
        .or_else(|| (!attr.id.is_empty()).then_some(attr.id.as_str()))
}

/// Returns `true` when the inlines contain a comment mark at any depth.
fn has_comment_mark(inlines: &[Inline]) -> bool {
    struct Finder(bool);
    impl weavon_ast::walk::Visitor for Finder {
        fn inline(&mut self, inline: &Inline) {
            if let Inline::Span(b) = inline
                && (b.0.has_class("comment-start") || b.0.has_class("comment-end"))
            {
                self.0 = true;
            }
        }
    }
    let mut finder = Finder(false);
    for inline in inlines {
        weavon_ast::walk::Walkable::query(inline, &mut finder);
    }
    finder.0
}

/// Returns the content of a span of the CriticMarkup kind `kind`.
fn critic_content<'i>(inline: Option<&'i Inline>, kind: &str) -> Option<&'i [Inline]> {
    match inline {
        Some(Inline::Span(b)) if critic_kind(&b.0) == Some(kind) => Some(&b.1),
        _ => None,
    }
}

/// Returns the old and the new text of a substitution: a deletion span
/// directly before an insertion span.
pub(super) fn critic_substitution<'i>(
    inline: &'i Inline,
    next: Option<&'i Inline>,
) -> Option<(&'i [Inline], &'i [Inline])> {
    Some((
        critic_content(Some(inline), "deletion")?,
        critic_content(next, "insertion")?,
    ))
}

/// Returns the range, the text and the index of the end mark of a comment. The
/// DOCX reader gives these spans for a Word comment. CriticMarkup comments
/// cannot overlap, so a range with another comment mark gives `None`.
pub(super) fn critic_comment(
    inlines: &[Inline],
    index: usize,
) -> Option<(&[Inline], &[Inline], usize)> {
    let Some(Inline::Span(start)) = inlines.get(index) else {
        return None;
    };
    if !start.0.has_class("comment-start") {
        return None;
    }
    let key = comment_key(&start.0)?;
    let rest = inlines.get(index + 1..)?;
    let offset = rest.iter().position(|inline| {
        matches!(inline, Inline::Span(b)
            if b.0.has_class("comment-end") && comment_key(&b.0) == Some(key))
    })?;
    let range = &rest[..offset];
    if has_comment_mark(range) || has_comment_mark(&start.1) {
        return None;
    }
    Some((range, &start.1, index + 1 + offset))
}

impl W<'_> {
    /// Renders a comment as CriticMarkup: `{==range==}{>>note<<}`, or
    /// `{>>note<<}` when the range is empty. A highlight that covers the
    /// whole range is the `{==…==}` form itself. A highlight of a part of
    /// the range stays a highlight in the range.
    pub(super) fn critic_note(&mut self, range: &[Inline], note: &[Inline]) -> Result<()> {
        if range.is_empty() {
            return self.enclosed(note, "{>>", "<<}");
        }
        // The notes of the comment take their numbers before the range.
        let note = self.tape(&mut |w| w.enclosed(note, "{>>", "<<}"))?;
        let range = match range {
            [Inline::Span(b)]
                if b.0.id.is_empty()
                    && b.0.attributes.is_empty()
                    && b.0.classes.as_slice() == ["mark"] =>
            {
                b.1.as_slice()
            }
            range => range,
        };
        let prev_highlight = self.in_critic_highlight;
        self.in_critic_highlight = true;
        self.enclosed(range, "{==", "==}")?;
        self.in_critic_highlight = prev_highlight;
        self.out.append(&note);
        Ok(())
    }

    /// Renders a CriticMarkup substitution: `{~~old~>new~~}`.
    pub(super) fn critic_pair(&mut self, old: &[Inline], new: &[Inline]) -> Result<()> {
        self.enclosed(old, "{~~", "~>")?;
        self.write_inlines(new, false)?;
        self.out.text("~~}");
        Ok(())
    }
}
