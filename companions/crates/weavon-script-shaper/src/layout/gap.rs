use super::*;

/// Substitutions edit the glyphs of a run around a gap. The gap stays at the
/// last edit, so the glyphs after it do not move each time.
impl Run<'_, '_> {
    pub(super) fn len(&self) -> usize {
        self.glyphs.len() - self.gap.len()
    }
    fn place(&self, i: usize) -> usize {
        if i < self.gap.start {
            i
        } else {
            i + self.gap.len()
        }
    }
    pub(super) fn glyph(&self, i: usize) -> &Glyph {
        &self.glyphs[self.place(i)]
    }
    pub(super) fn glyph_mut(&mut self, i: usize) -> &mut Glyph {
        let i = self.place(i);
        &mut self.glyphs[i]
    }
    fn split(&mut self, at: usize, f: &mut Fuel) -> Result<()> {
        let Range { start, end } = self.gap;
        let size = end - start;
        if size > 0 {
            f.step(at.abs_diff(start))?;
            if at < start {
                self.glyphs.copy_within(at..start, at + size)
            } else {
                self.glyphs.copy_within(end..at + size, start)
            }
        }
        self.gap = at..at + size;
        Ok(())
    }
    /// Put `count` copies of a glyph before position `at`.
    pub(super) fn insert(&mut self, at: usize, g: Glyph, count: usize, f: &mut Fuel) -> Result<()> {
        self.split(at, f)?;
        let missing = count.saturating_sub(self.gap.len());
        if missing > 0 {
            grow(&mut self.glyphs, missing, f)?;
            let spare = self.glyphs.capacity() - self.glyphs.len();
            let more = missing.max(spare.min(self.len()));
            let end = self.gap.end;
            f.step(more + self.glyphs.len() - end)?;
            let room = core::iter::repeat_n(g, more);
            self.glyphs.splice(end..end, room);
            self.gap.end += more
        }
        let start = self.gap.start;
        self.gap.start += count;
        self.glyphs[start..self.gap.start].fill(g);
        Ok(())
    }
    /// Remove the glyphs in `from..to`.
    pub(super) fn remove(&mut self, from: usize, to: usize, f: &mut Fuel) -> Result<()> {
        self.split(to, f)?;
        self.gap.start = from;
        Ok(())
    }
    pub(super) fn close(&mut self, f: &mut Fuel) -> Result<()> {
        if !self.gap.is_empty() {
            f.step(self.glyphs.len() - self.gap.end)?;
            self.glyphs.drain(self.gap.clone());
        }
        self.gap = 0..0;
        Ok(())
    }
}
