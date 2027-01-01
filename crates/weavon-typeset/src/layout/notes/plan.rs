use super::*;

/// The space between the label column and the note text.
pub(super) const GUTTER: f64 = 22.0;

/// The tolerance of a fit, in points.
const EPS: f64 = 0.01;

/// The fixed heights of the note area.
#[derive(Clone, Copy, Debug)]
pub(super) struct Metrics {
    /// The font size of the note text.
    pub(super) size: f64,
    pub(super) lh: f64,
    /// The height above the first note of a page, with the rule.
    pub(super) separator: f64,
    /// The space between two notes.
    pub(super) gap: f64,
}

/// What a note draws in one unit.
pub(super) enum UnitKind<'d> {
    /// A line that holds only the label.
    Label,
    /// One line of the paragraph with the given number in the note.
    Line { line: Line, para: usize, above: f64 },
    /// A block that the ordinary block layout draws whole.
    Block(&'d Block),
}

/// The smallest part of a note that a page break cannot split.
pub(super) struct Unit<'d> {
    /// The space above the unit inside the note.
    pub(super) gap: f64,
    pub(super) height: f64,
    pub(super) kind: UnitKind<'d>,
}

/// The measured units of one note at one text width.
pub(super) struct NotePlan<'d> {
    pub(super) units: Vec<Unit<'d>>,
    /// The gap and height of each unit.
    pub(super) heights: Vec<f64>,
    /// The width of the note text.
    pub(super) width: f64,
    /// The label is on its own line above the text.
    pub(super) stacked: bool,
    /// The notes that this note calls.
    pub(super) nested: Range<usize>,
    /// The `/P` element of each paragraph, made when its first line draws.
    pub(super) paras: Vec<Option<usize>>,
}

/// The space for new notes under one body unit.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    /// The free height on this page.
    pub(super) here: f64,
    /// The free height on an empty page.
    pub(super) fresh: f64,
    /// The page has no note yet, so the notes need the separator.
    pub(super) first: bool,
    /// No move can give more space, so the notes must start here.
    pub(super) last_chance: bool,
}

/// The decision for the notes of one body unit.
#[derive(Debug, PartialEq)]
pub(super) enum Admission {
    /// Reserve `height` and keep the first `taken[i]` units of note `i` on
    /// this page. The other units continue on the next pages.
    Fit { taken: Vec<usize>, height: f64 },
    /// Move the body unit to the next column or page.
    Advance,
}

fn lead(index: usize, first: bool, m: Metrics) -> f64 {
    if index == 0 && first {
        m.separator
    } else {
        m.gap
    }
}

fn need<'a>(notes: impl Iterator<Item = &'a [f64]>, first: bool, m: Metrics) -> f64 {
    notes
        .enumerate()
        .map(|(index, units)| lead(index, first, m) + units.iter().sum::<f64>())
        .sum()
}

/// Decides how the notes of one body unit share the page with it. Each
/// note has at least one unit.
///
/// Whole notes stay with their calls when they fit. A note that fits whole
/// on an empty page moves with its call rather than split. Otherwise each
/// note keeps at least its first unit here and the rest continue. At the
/// last chance the notes that do not start here continue on the next pages.
pub(super) fn propose(notes: &[&[f64]], m: Metrics, room: Room) -> Admission {
    let full = need(notes.iter().copied(), room.first, m);
    if full <= room.here + EPS {
        let taken = notes.iter().map(|units| units.len()).collect();
        return Admission::Fit {
            taken,
            height: full,
        };
    }
    if !room.last_chance && need(notes.iter().copied(), true, m) <= room.fresh + EPS {
        return Admission::Advance;
    }
    let starts = need(
        notes.iter().map(|units| units.get(..1).unwrap_or(&[])),
        room.first,
        m,
    );
    if starts <= room.here + EPS {
        let mut taken = vec![1; notes.len()];
        let mut height = starts;
        'notes: for (count, units) in taken.iter_mut().zip(notes) {
            for &unit in units.get(1..).unwrap_or(&[]) {
                if height + unit > room.here + EPS {
                    break 'notes;
                }
                height += unit;
                *count += 1;
            }
        }
        return Admission::Fit { taken, height };
    }
    if !room.last_chance {
        return Admission::Advance;
    }
    let mut taken = vec![0; notes.len()];
    let mut height = 0.0;
    for (index, (count, units)) in taken.iter_mut().zip(notes).enumerate() {
        let start = lead(index, room.first, m) + units.first().copied().unwrap_or(0.0);
        if height + start > room.here + EPS {
            break;
        }
        height += start;
        *count = 1;
    }
    Admission::Fit { taken, height }
}

/// Takes the units of continuing notes, in order, while they fit in
/// `room`. Returns the count of units for each note that starts here and
/// the height they need.
pub(super) fn fill(pending: &[&[f64]], first: bool, room: f64, m: Metrics) -> (Vec<usize>, f64) {
    let mut taken = Vec::new();
    let mut height = 0.0;
    for (index, units) in pending.iter().enumerate() {
        let mut used = lead(index, first, m);
        let mut count = 0;
        for &unit in *units {
            if height + used + unit > room + EPS {
                break;
            }
            used += unit;
            count += 1;
        }
        if count == 0 {
            break;
        }
        height += used;
        taken.push(count);
        if count < units.len() {
            break;
        }
    }
    (taken, height)
}

impl<'d> Layout<'d, '_> {
    pub(super) fn note_metrics(&self) -> Metrics {
        let size = self.s.font_size * 0.85;
        Metrics {
            size,
            lh: size * self.s.line_height,
            separator: size,
            gap: size * 0.3,
        }
    }

    /// Measures a note once at the text width of the current page. Building
    /// the pieces registers the links, formulas and notes of the note.
    pub(super) fn plan_note(&mut self, id: usize) -> Result<()> {
        if self.foot.plans.get(id).is_some_and(Option::is_some) {
            return Ok(());
        }
        let Some(&blocks) = self.notes.get(id) else {
            return Ok(());
        };
        let geom = self.page_geom(self.page);
        let full = (geom.width - geom.left - geom.right).max(1.0);
        let stacked = full - GUTTER < MIN_LIST_BODY_WIDTH;
        let width = if stacked { full } else { full - GUTTER };
        let first_nested = self.notes.len();
        let scope = self.enter_note();
        let units = self.note_units(blocks, width, stacked);
        self.leave_note(scope);
        let units = units?;
        let paras = units
            .iter()
            .filter_map(|unit| match unit.kind {
                UnitKind::Line { para, .. } => Some(para + 1),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let plan = NotePlan {
            heights: units.iter().map(|unit| unit.gap + unit.height).collect(),
            units,
            width,
            stacked,
            nested: first_nested..self.notes.len(),
            paras: vec![None; paras],
        };
        if self.foot.plans.len() <= id {
            self.foot.plans.resize_with(id + 1, || None);
        }
        if let Some(slot) = self.foot.plans.get_mut(id) {
            *slot = Some(plan);
        }
        Ok(())
    }

    fn note_units(
        &mut self,
        blocks: &'d [Block],
        width: f64,
        stacked: bool,
    ) -> Result<Vec<Unit<'d>>> {
        let m = self.note_metrics();
        let label = || Unit {
            gap: 0.0,
            height: m.lh,
            kind: UnitKind::Label,
        };
        let mut units = Vec::new();
        if stacked {
            units.push(label());
        }
        let mut gap = 0.0;
        let mut para = 0;
        for block in blocks {
            self.ctx.check_deadline()?;
            if self.is_hidden_block(block) {
                continue;
            }
            match block {
                Block::Para(inlines) | Block::Plain(inlines) => {
                    let style = self.style(m.size);
                    let mut pieces = Vec::new();
                    self.inline_pieces(inlines, &style, 1, &mut pieces, false)?;
                    let dir = paragraph_base_direction(&pieces, self.s.dir);
                    let lines =
                        self.wrap_table_cell(&pieces, width, m.size, self.s.text_align, dir)?;
                    let mut line_gap = gap;
                    for (idx, line) in lines.iter().enumerate() {
                        let (above, below) =
                            Line::vertical_extra_at(&lines, idx, false, m.size, m.lh, &self.ts);
                        let (above, below) = (above.max(0.0), below.max(0.0));
                        units.push(Unit {
                            gap: line_gap,
                            height: m.lh + above + below,
                            kind: UnitKind::Line {
                                line: line.clone(),
                                para,
                                above,
                            },
                        });
                        line_gap = 0.0;
                    }
                    para += 1;
                }
                other => {
                    let height = self.measure_block_height(other, width, 1)?;
                    units.push(Unit {
                        gap,
                        height,
                        kind: UnitKind::Block(other),
                    });
                }
            }
            gap = m.size * 0.3;
        }
        if units.is_empty() {
            units.push(label());
        }
        Ok(units)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Metrics = Metrics {
        size: 10.0,
        lh: 12.0,
        separator: 10.0,
        gap: 3.0,
    };

    fn room(here: f64, first: bool, last_chance: bool) -> Room {
        Room {
            here,
            fresh: 600.0,
            first,
            last_chance,
        }
    }

    #[test]
    fn a_note_that_fits_stays_whole_with_the_separator() {
        let note = [12.0, 12.0];
        let got = propose(&[&note], M, room(34.0, true, false));
        assert_eq!(
            got,
            Admission::Fit {
                taken: vec![2],
                height: 34.0
            }
        );
        let second = propose(&[&note], M, room(27.0, false, false));
        assert_eq!(
            second,
            Admission::Fit {
                taken: vec![2],
                height: 27.0
            }
        );
    }

    #[test]
    fn a_short_note_moves_with_its_call_and_a_long_note_splits() {
        let short = [12.0, 12.0];
        assert_eq!(
            propose(&[&short], M, room(25.0, true, false)),
            Admission::Advance
        );
        let long = vec![12.0; 80];
        assert_eq!(
            propose(&[&long], M, room(46.0, true, false)),
            Admission::Fit {
                taken: vec![3],
                height: 46.0
            }
        );
    }

    #[test]
    fn every_call_on_a_line_keeps_its_first_unit() {
        let one = vec![12.0; 40];
        let two = vec![12.0; 40];
        let got = propose(&[&one, &two], M, room(70.0, true, false));
        assert_eq!(
            got,
            Admission::Fit {
                taken: vec![3, 1],
                height: 61.0
            }
        );
    }

    #[test]
    fn the_last_chance_starts_the_notes_that_fit_and_carries_the_rest() {
        let note = vec![12.0; 50];
        assert_eq!(
            propose(&[&note, &note], M, room(5.0, true, false)),
            Admission::Advance
        );
        assert_eq!(
            propose(&[&note, &note], M, room(24.0, true, true)),
            Admission::Fit {
                taken: vec![1, 0],
                height: 22.0
            }
        );
        assert_eq!(
            propose(&[&note], M, room(5.0, true, true)),
            Admission::Fit {
                taken: vec![0],
                height: 0.0
            }
        );
    }

    #[test]
    fn continuations_fill_in_order_and_stop_at_the_first_split() {
        let one = [12.0, 12.0];
        let two = [12.0, 12.0, 12.0];
        let three = [12.0];
        assert_eq!(
            fill(&[&one, &two, &three], true, 60.0, M),
            (vec![2, 1], 49.0)
        );
        assert_eq!(fill(&[&one], false, 5.0, M), (vec![], 0.0));
    }
}
