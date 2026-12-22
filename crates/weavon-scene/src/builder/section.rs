//! The sections of a scene.

use super::*;

impl SceneBuilder {
    /// Ends a section. It covers the body items since the end of the section
    /// before.
    pub fn end_section(&mut self, section: Section) -> Result<SectionId, SceneError> {
        self.charge(size_of::<Section>() + size_of::<Range<u32>>())?;
        let id = SectionId {
            tag: self.tag(),
            ix: self.doc.sections.len() as u32,
        };
        let end = self.doc.stories.at(0).items.len() as u32;
        self.doc.section_ranges.push(self.section_start..end);
        self.doc.sections.push(section);
        self.section_start = end;
        Ok(id)
    }

    pub(super) fn place_sections(&mut self) {
        let mut body_section = Vec::with_capacity(self.doc.stories.at(0).items.len());
        for (s, range) in self.doc.section_ranges.iter().enumerate() {
            for _ in range.clone() {
                body_section.push(SectionId {
                    tag: self.doc.tag,
                    ix: s as u32,
                });
            }
        }
        let limit = self.doc.stories.len() + 1;
        for p in 0..self.doc.paras.len() {
            let place = self.doc.para_places.copy_at(p);
            let (mut story, mut index) = (place.story, place.index);
            let mut section = None;
            for _ in 0..limit {
                match self.doc.stories.at(story.index()).kind {
                    StoryKind::Body => {
                        section = body_section.get(index as usize).copied();
                        break;
                    }
                    StoryKind::Cell { table, .. } => {
                        (story, index) = self.doc.table_places.copy_at(table.index());
                    }
                    StoryKind::TextBox { drawing } => {
                        let Some(anchor) = self.doc.drawing_anchor.copy_at(drawing.index()) else {
                            break;
                        };
                        let up = self.doc.para_places.copy_at(anchor.index());
                        (story, index) = (up.story, up.index);
                    }
                    _ => break,
                }
            }
            self.doc.para_places[p].section = section;
        }
    }
}
