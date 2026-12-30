//! The Word paragraphs with no text that the reader leaves out of the tree.

use super::*;

/// The walk over the items of the scene in the order of the tree.
#[derive(Default)]
pub(super) struct StoryWalk {
    /// The item of each story after the last item of the block before.
    next: Vec<(StoryId, usize)>,
    pub(super) section: Option<SectionId>,
}

impl StoryWalk {
    /// The empty lines and the page break before a block that has the items
    /// from `first` to `last` of `story`.
    pub(super) fn gap(
        &mut self,
        scene: &SceneDoc,
        (story, first, last): (StoryId, usize, usize),
    ) -> (Vec<BlankLine>, bool) {
        let pos = match self.next.binary_search_by_key(&story, |&(id, _)| id) {
            Ok(pos) => pos,
            Err(pos) => {
                self.next.insert(pos, (story, 0));
                pos
            }
        };
        let next = &mut self.next[pos].1;
        let items = scene.story(story).items();
        let gap = items.get(*next..first).unwrap_or_default();
        *next = (last + 1).max(*next);
        let (mut lead, mut page) = (Vec::new(), false);
        for item in gap {
            let Content::Para { para } = item else {
                continue;
            };
            if let Some(at) = scene.para_section(*para)
                && self.enter(scene, at)
            {
                (lead, page) = (Vec::new(), true);
            }
            match blank(scene, *para) {
                Some(Blank::Line(format)) if format.boxed() => {
                    lead.push(BlankLine::Boxed(format));
                }
                Some(Blank::Line(format)) => match lead.last_mut() {
                    Some(BlankLine::Space(space)) => *space += format.full_height(),
                    _ => lead.push(BlankLine::Space(format.full_height())),
                },
                Some(Blank::PageBreak) => (lead, page) = (Vec::new(), true),
                None => {}
            }
        }
        (lead, page)
    }

    /// Moves the walk into the section `at`. Returns true when `at` is a
    /// new section that starts on a new page. One page has one size, so a
    /// section with another page size also starts on a new page.
    pub(super) fn enter(&mut self, scene: &SceneDoc, at: SectionId) -> bool {
        let Some(before) = self.section.replace(at).filter(|before| *before != at) else {
            return false;
        };
        let size = |id| word_section(scene, id).map(|section| section.page.size());
        word_section(scene, at).is_some_and(|s| s.start != SectionStart::Continuous)
            || size(before) != size(at)
    }

    #[cfg(test)]
    pub(super) fn next_stories(&self) -> &[(StoryId, usize)] {
        &self.next
    }
}

/// Empty lines before a block.
#[derive(Debug)]
pub(crate) enum BlankLine {
    /// The height of lines with no border and no fill, in points.
    Space(f64),
    Boxed(Box<BlockFormat>),
}

impl BlankLine {
    pub(crate) fn height(&self) -> f64 {
        match self {
            Self::Space(height) => *height,
            Self::Boxed(format) => format.full_height(),
        }
    }
}

/// What a paragraph with no text shows in Word.
pub(super) enum Blank {
    Line(Box<BlockFormat>),
    PageBreak,
}

pub(super) fn blank(scene: &SceneDoc, id: ParaId) -> Option<Blank> {
    let para = scene.para(id);
    let mut page = false;
    for run in &para.runs {
        match &run.kind {
            RunKind::Text { text } if !text.trim().is_empty() => return None,
            RunKind::NoteRef { .. } | RunKind::Math { .. } => return None,
            RunKind::Break {
                kind: BreakKind::Page,
            } => page = true,
            _ => {}
        }
    }
    if page {
        return Some(Blank::PageBreak);
    }
    if scene.run_format(para.mark).hidden {
        return None;
    }
    Some(Blank::Line(Box::new(placed_format(scene, id).0)))
}

/// Tells whether the page shows what follows the body paragraph `id` on the
/// same page. The empty paragraphs before a page break or at the end of the
/// document are not on a page.
pub(super) fn goes_on(scene: &SceneDoc, id: ParaId) -> bool {
    let place = scene.para_place(id);
    let items = scene.story(place.story).items();
    let after = items.get(place.index as usize + 1..).unwrap_or_default();
    for item in after {
        let Content::Para { para } = item else {
            return true;
        };
        if scene.para_section(*para) != scene.para_section(id) {
            return false;
        }
        match blank(scene, *para) {
            Some(Blank::Line(_)) => {}
            Some(Blank::PageBreak) => return false,
            None => return true,
        }
    }
    false
}
