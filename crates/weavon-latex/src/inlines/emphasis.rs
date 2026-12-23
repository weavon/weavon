use super::*;
use crate::shared::inlines_deeper;
use weavon_ast::walk::{VisitorMut, Walkable as _};

fn emphasized(inline: &Inline) -> Option<&[Inline]> {
    match inline {
        Inline::Emph(inlines)
        | Inline::Strong(inlines)
        | Inline::Underline(inlines)
        | Inline::Strikeout(inlines) => Some(inlines),
        _ => None,
    }
}

/// `true` when a note that is not one paragraph splits an emphasis command.
/// The note is in the command or in an emphasis command in it.
fn is_split(inline: &Inline, budget: usize) -> bool {
    let (Some(inlines), Some(budget)) = (emphasized(inline), budget.checked_sub(1)) else {
        return false;
    };
    inlines
        .iter()
        .any(|child| splits(child) || is_split(child, budget))
}

fn splits(inline: &Inline) -> bool {
    matches!(inline, Inline::Note(blocks) if is_complex_note(blocks))
}

/// The commands and the notes of an emphasis command that a note splits, or
/// `None` for other inlines. An inline with more than `depth` levels stays as
/// it is, because the writer then returns the error for its depth.
pub(super) fn split_emphasis(inline: &Inline, depth: usize) -> Option<Vec<Inline>> {
    if !is_split(inline, depth) || inlines_deeper(std::slice::from_ref(inline), depth) {
        return None;
    }
    let mut parts = vec![inline.clone()];
    parts.walk_mut(&mut SplitEmphasis);
    Some(parts)
}

/// Splits each emphasis command at the notes that are not one paragraph, and
/// puts each note between two commands.
pub(crate) struct SplitEmphasis;

impl VisitorMut for SplitEmphasis {
    fn inlines(&mut self, inlines: &mut Vec<Inline>) {
        let holds_note = |inline: &Inline| {
            emphasized(inline).is_some_and(|children| children.iter().any(splits))
        };
        if !inlines.iter().any(holds_note) {
            return;
        }
        for inline in std::mem::take(inlines) {
            if !holds_note(&inline) {
                inlines.push(inline);
                continue;
            }
            let (command, children): (fn(Vec<Inline>) -> Inline, _) = match inline {
                Inline::Emph(children) => (Inline::Emph, children),
                Inline::Strong(children) => (Inline::Strong, children),
                Inline::Underline(children) => (Inline::Underline, children),
                Inline::Strikeout(children) => (Inline::Strikeout, children),
                other => {
                    inlines.push(other);
                    continue;
                }
            };
            let mut segment = Vec::new();
            for child in children {
                if splits(&child) {
                    inlines.push(command(std::mem::take(&mut segment)));
                    inlines.push(child);
                } else {
                    segment.push(child);
                }
            }
            inlines.push(command(segment));
        }
    }
}

impl LatexWriter<'_> {
    /// Renders a command of the `soul` package, which needs code and math in
    /// an `\mbox`.
    fn write_soul(&mut self, name: &str, inlines: &[Inline]) -> Result<()> {
        let was_in_soul = self.in_soul;
        self.in_soul = true;
        let result = self.write_command(name, inlines);
        self.in_soul = was_in_soul;
        result
    }

    /// Renders `\emph`, `\textbf`, `\ul` or `\st`. Out of Beamer, a note
    /// that is not one paragraph goes after the command, and the command
    /// starts again after the note, as in Pandoc.
    pub(super) fn write_emphasis(
        &mut self,
        name: &str,
        inline: &Inline,
        inlines: &[Inline],
    ) -> Result<()> {
        if self.beamer
            || inlines.iter().all(|child| {
                matches!(
                    child,
                    Inline::Str(_)
                        | Inline::Space
                        | Inline::SoftBreak
                        | Inline::LineBreak
                        | Inline::Code(..)
                        | Inline::Math(..)
                        | Inline::RawInline(..)
                )
            })
        {
            return self.write_emphasis_command(name, inlines);
        }
        if !self.unsplit.contains(&std::ptr::from_ref(inline))
            && let Some(parts) = split_emphasis(inline, self.max_depth)
        {
            return parts.iter().try_for_each(|part| self.write_inline(part));
        }
        let outer = std::mem::replace(&mut self.unsplit, inlines.as_ptr_range());
        let result = self.write_emphasis_command(name, inlines);
        self.unsplit = outer;
        result
    }

    fn write_emphasis_command(&mut self, name: &str, inlines: &[Inline]) -> Result<()> {
        if name == "ul" || name == "st" {
            self.write_soul(name, inlines)
        } else {
            self.write_command(name, inlines)
        }
    }
}
