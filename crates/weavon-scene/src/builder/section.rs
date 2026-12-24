//! The sections of a scene, and what slides and sheets refer to.

use super::*;
use crate::ids::{SheetStyleId, SlideLayoutId, SlideMasterId, ThemeId};
use crate::page::HeaderSet;
use crate::shape::Fill;
use crate::sheet::{CellText, SheetSection, SheetStyle};
use crate::slide::{Background, SlideBase, SlideLayout, SlideMaster, SlideSection, Theme};

fn background_bytes(background: &Background) -> usize {
    match background {
        Background::Fill { fill } => fill.heap_bytes(),
        _ => 0,
    }
}

enum BoxAnchor {
    Para(ParaId),
    Section(SectionId),
    None,
}

impl SceneBuilder {
    /// Adds a theme.
    pub fn theme(&mut self, theme: Theme) -> Result<ThemeId, SceneError> {
        self.check_font_set(&theme.major)?;
        self.check_font_set(&theme.minor)?;
        self.charge(size_of::<Theme>() + theme.name.len())?;
        let id = ThemeId {
            tag: self.tag(),
            ix: self.doc.themes.len() as u32,
        };
        self.doc.themes.push(theme);
        Ok(id)
    }

    /// Adds a slide master.
    pub fn slide_master(&mut self, master: SlideMaster) -> Result<SlideMasterId, SceneError> {
        if let Some(theme) = master.theme {
            self.check(theme.tag, theme.ix, self.doc.themes.len())?;
        }
        self.check_shapes(&master.shapes)?;
        self.charge(
            size_of::<SlideMaster>()
                + master.name.len()
                + size_of_val(master.shapes.as_slice())
                + background_bytes(&master.background),
        )?;
        self.list_shapes(&master.shapes, None);
        let id = SlideMasterId {
            tag: self.tag(),
            ix: self.doc.slide_masters.len() as u32,
        };
        self.doc.slide_masters.push(master);
        Ok(id)
    }

    /// Adds a slide layout.
    pub fn slide_layout(&mut self, layout: SlideLayout) -> Result<SlideLayoutId, SceneError> {
        self.check_master(layout.master)?;
        self.check_shapes(&layout.shapes)?;
        self.charge(
            size_of::<SlideLayout>()
                + layout.name.len()
                + size_of_val(layout.shapes.as_slice())
                + background_bytes(&layout.background),
        )?;
        self.list_shapes(&layout.shapes, None);
        let id = SlideLayoutId {
            tag: self.tag(),
            ix: self.doc.slide_layouts.len() as u32,
        };
        self.doc.slide_layouts.push(layout);
        Ok(id)
    }

    /// Adds a story for the speaker notes of a slide.
    pub fn slide_notes(&mut self) -> Result<StoryId, SceneError> {
        self.new_story(StoryKind::SlideNotes)
    }

    /// Adds a cell style of a workbook.
    pub fn sheet_style(&mut self, style: SheetStyle) -> Result<SheetStyleId, SceneError> {
        self.check_run_format(style.font)?;
        self.charge(
            size_of::<SheetStyle>()
                + style.fill.as_ref().map_or(0, Fill::heap_bytes)
                + style.number_format.as_ref().map_or(0, |code| code.len()),
        )?;
        let id = SheetStyleId {
            tag: self.tag(),
            ix: self.doc.sheet_styles.len() as u32,
        };
        self.doc.sheet_styles.push(style);
        Ok(id)
    }

    fn check_master(&self, id: SlideMasterId) -> Result<(), SceneError> {
        self.check(id.tag, id.ix, self.doc.slide_masters.len())
    }

    fn check_sheet_style(&self, id: Option<SheetStyleId>) -> Result<(), SceneError> {
        match id {
            Some(id) => self.check(id.tag, id.ix, self.doc.sheet_styles.len()),
            None => Ok(()),
        }
    }

    fn check_headers(&self, headers: &HeaderSet, kind: StoryKind) -> Result<(), SceneError> {
        for story in [headers.default, headers.first, headers.even]
            .into_iter()
            .flatten()
        {
            self.check_story_kind(story, kind)?;
        }
        Ok(())
    }

    fn check_story_kind(&self, story: StoryId, kind: StoryKind) -> Result<(), SceneError> {
        self.check_story(story)?;
        if self.doc.stories.at(story.index()).kind != kind {
            return Err(SceneError::StoryKind { story });
        }
        Ok(())
    }

    fn check_shapes(&mut self, shapes: &[DrawingId]) -> Result<(), SceneError> {
        let mut fits = 0;
        let mut result = Ok(());
        for &drawing in shapes {
            result = self.check_shape(drawing);
            if result.is_err() {
                break;
            }
            *self.listed.at_mut(drawing.index()) = true;
            fits += 1;
        }
        for drawing in shapes.at(..fits) {
            *self.listed.at_mut(drawing.index()) = false;
        }
        result
    }

    fn check_shape(&self, drawing: DrawingId) -> Result<(), SceneError> {
        self.check_drawing(drawing)?;
        let ix = drawing.index();
        let floats = matches!(
            self.doc.drawings.at(ix).placement,
            DrawingPlacement::Floating { .. }
        );
        let fits = floats
            && self.doc.drawing_owner.copy_at(ix) == self.doc.body
            && self.doc.drawing_anchor.at(ix).is_none()
            && !self.listed.copy_at(ix);
        if !fits {
            return Err(SceneError::ShapeList { drawing });
        }
        Ok(())
    }

    fn list_shapes(&mut self, shapes: &[DrawingId], section: Option<SectionId>) {
        for (z, &drawing) in shapes.iter().enumerate() {
            *self.listed.at_mut(drawing.index()) = true;
            let shape = self.doc.drawings.at_mut(drawing.index());
            if let DrawingPlacement::Floating { floating } = &mut shape.placement {
                floating.z.relative_height = z as u32;
                if let Some(section) = section {
                    floating.anchor = FloatAnchor::Section { section };
                }
            }
        }
    }

    fn check_slide(&mut self, slide: &SlideSection) -> Result<(), SceneError> {
        match slide.base {
            SlideBase::None => {}
            SlideBase::Master { master } => self.check_master(master)?,
            SlideBase::Layout { layout } => {
                self.check(layout.tag, layout.ix, self.doc.slide_layouts.len())?
            }
        }
        if let Some(notes) = slide.notes {
            self.check_story_kind(notes, StoryKind::SlideNotes)?;
        }
        self.check_shapes(&slide.shapes)
    }

    fn check_sheet(&mut self, sheet: &SheetSection) -> Result<(), SceneError> {
        for (part, kind) in [
            (&sheet.page.headers, StoryKind::Header),
            (&sheet.page.footers, StoryKind::Footer),
        ] {
            for headers in [&part.left, &part.center, &part.right] {
                self.check_headers(headers, kind)?;
            }
        }
        for band in sheet.columns.get() {
            self.check_sheet_style(band.style)?;
        }
        for band in sheet.rows.get() {
            self.check_sheet_style(band.style)?;
        }
        for cell in sheet.grid.cells() {
            self.check_sheet_style(cell.style)?;
            if let Some(format) = &cell.conditional {
                self.check_sheet_style(format.style)?;
            }
            if let CellText::Rich { runs } = &cell.text {
                for run in runs.get() {
                    self.check_run_format(run.format)?;
                }
            }
        }
        self.check_shapes(&sheet.drawings)
    }

    /// Ends a section. It covers the body items since the end of the section
    /// before.
    ///
    /// Each shape of a slide and each drawing of a sheet gets the section as
    /// its [`FloatAnchor`] and its place in the list as its paint order. The
    /// warnings `scene-sheet-cell` and `scene-sheet-merge` count the cells and
    /// the merged ranges that [`SheetGrid`](crate::SheetGrid) dropped.
    pub fn end_section(&mut self, section: Section) -> Result<SectionId, SceneError> {
        let id = SectionId {
            tag: self.tag(),
            ix: self.doc.sections.len() as u32,
        };
        let mut dropped = (0, 0);
        let (bytes, shapes) = match &section.kind {
            SectionKind::Word { section } => {
                self.check_headers(&section.headers, StoryKind::Header)?;
                self.check_headers(&section.footers, StoryKind::Footer)?;
                (0, &[][..])
            }
            SectionKind::Slide { slide } => {
                self.check_slide(slide)?;
                let shapes = slide.shapes.as_slice();
                (
                    size_of_val(shapes) + background_bytes(&slide.background),
                    shapes,
                )
            }
            SectionKind::Sheet { sheet } => {
                self.check_sheet(sheet)?;
                dropped = sheet.grid.dropped();
                (sheet.heap_bytes(), sheet.drawings.as_slice())
            }
        };
        self.charge(size_of::<Section>() + size_of::<Range<u32>>() + bytes)?;
        self.list_shapes(shapes, Some(id));
        for (name, what, count) in [
            (
                "scene-sheet-cell",
                "cells at the place of a cell",
                dropped.0,
            ),
            (
                "scene-sheet-merge",
                "merged ranges over a merged range",
                dropped.1,
            ),
        ] {
            if count > 0 {
                self.warn(name, format!("section {}, {count} {what}", id.ix));
            }
        }
        let end = self.doc.stories.at(0).items.len() as u32;
        self.doc.section_ranges.push(self.section_start..end);
        self.doc.sections.push(section);
        self.section_start = end;
        Ok(id)
    }

    fn anchor_of(&self, mut drawing: DrawingId) -> BoxAnchor {
        loop {
            if let Some(para) = self.doc.drawing_anchor.copy_at(drawing.index()) {
                return BoxAnchor::Para(para);
            }
            match &self.doc.drawings.at(drawing.index()).placement {
                DrawingPlacement::InGroup { group, .. } => drawing = *group,
                DrawingPlacement::Floating { floating } => {
                    return match floating.anchor {
                        FloatAnchor::Section { section } => BoxAnchor::Section(section),
                        FloatAnchor::Run => BoxAnchor::None,
                    };
                }
                DrawingPlacement::Inline => return BoxAnchor::None,
            }
        }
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
                    StoryKind::TextBox { drawing } => match self.anchor_of(drawing) {
                        BoxAnchor::Para(anchor) => {
                            let up = self.doc.para_places.copy_at(anchor.index());
                            (story, index) = (up.story, up.index);
                        }
                        BoxAnchor::Section(listed) => {
                            section = Some(listed);
                            break;
                        }
                        BoxAnchor::None => break,
                    },
                    _ => break,
                }
            }
            self.doc.para_places[p].section = section;
        }
    }
}
