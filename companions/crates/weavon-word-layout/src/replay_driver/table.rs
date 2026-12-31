//! Tables in the text and tables that text flows around.
use super::*;
use crate::{
    anchors::from_emu,
    story::Table,
    tables::{Fit, Place, SLACK, State, alignment},
    xml::El,
};
use weavon_office_layout_rules::{
    drawing_wrap::{
        Align, Anchor as Origin, Anchored, Distances, HorizontalBase, Position, Size, VerticalBase,
        wrap::Wrap,
    },
    table_layout::{FloatingPlace, TableAlignment},
    units::Emu,
};

impl<'a, 'b> Engine<'a, 'b, '_> {
    pub(super) fn table_grid(
        &mut self,
        at: usize,
        table: &'b Table<'a>,
        f: &mut Fuel,
    ) -> Result<Rc<Grid<'b, 'a>>> {
        let width = self.pen.area.width();
        if let Some((index, own, grid)) = &self.grid
            && (*index, *own) == (at, width)
        {
            return Ok(grid.clone());
        }
        let grid = Grid::new(self.rules, table, (0, width), Place::Column, f)?;
        let grid = Rc::new(grid);
        self.grid = Some((at, width, grid.clone()));
        Ok(grid)
    }

    pub(super) fn table(&mut self, at: usize, table: &'b Table<'a>, f: &mut Fuel) -> Result<()> {
        if let Some(float) = table.float() {
            return self.floating_table(table, float, f);
        }
        let grid = self.table_grid(at, table, f)?;
        self.grid = None;
        if grid.is_empty() {
            return Ok(());
        }
        let mut state = State::default();
        let mut first = true;
        loop {
            f.step(1)?;
            if first {
                let gap = self.pen.above.gap_to_table(self.rules.compat.pages);
                self.pen.cursor = self.pen.cursor.advanced(gap);
                self.pen.above = pg::Above::Table;
            }
            let costs = self.note_costs(&grid, f)?;
            let fit = Fit {
                room: sp(self.bottom()) - self.y(),
                page: sp(self.pen.area.bottom - self.pen.area.top),
                header: !first,
                forced: self.pen.fresh,
                notes: Some(&costs),
            };
            let piece = grid.place(&state, fit, f)?;
            if !piece.rows.is_empty() {
                let place = (self.pen.area.left, self.y());
                let over = piece.height > fit.room + ROUNDING + SLACK;
                self.out.overflow(u64::from(over && piece.clipped == 0));
                self.out.table(&grid, &piece, place, self.kind, f)?;
                self.pen.cursor = self.pen.cursor.advanced(pts(piece.height));
                self.pen.above = pg::Above::Table;
                self.pen.fresh = false;
                self.table_notes(f)?;
                first = false;
            }
            let Some(next) = piece.next else {
                return Ok(());
            };
            state = next;
            self.advance(false, f)?;
        }
    }

    /// Places a table that text flows around (`w:tblpPr`).
    fn floating_table(&mut self, table: &'b Table<'a>, float: El<'a>, f: &mut Fuel) -> Result<()> {
        let area = self.pen.area;
        let setup = self.section.setup;
        let body = setup.body(self.pen.number % 2 == 0, Twips(0), Twips(0));
        let (left, width) = match float.attr("horzAnchor") {
            Some("page") => (0, area.page_width),
            Some("margin") => (tw(body.left.0), tw(body.width().0)),
            _ => (area.left, area.width()),
        };
        let place = match float.attr("tblpXSpec") {
            Some("inside" | "outside") => {
                let outside = float.attr("tblpXSpec") == Some("outside");
                FloatingPlace::Align(if outside == (self.pen.number % 2 == 0) {
                    TableAlignment::Start
                } else {
                    TableAlignment::End
                })
            }
            Some(align) => FloatingPlace::Align(alignment(Some(align))),
            None => FloatingPlace::Offset(Twips(float.twips("tblpX").unwrap_or(0))),
        };
        let place = Place::Floating(place);
        let grid = Grid::new(self.rules, table, (left, width.max(1)), place, f)?;
        if grid.is_empty() {
            return Ok(());
        }
        let anchored = Anchored {
            size: Size {
                width: emu(grid.width),
                height: emu(grid.whole.height),
            },
            horizontal: (HorizontalBase::Page, Position::Offset(emu(grid.x))),
            vertical: (
                match float.attr("vertAnchor") {
                    Some("page") => VerticalBase::Page,
                    Some("text") => VerticalBase::Paragraph,
                    _ => VerticalBase::Margin,
                },
                match float.attr("tblpYSpec") {
                    Some("top") => Position::Align(Align::Start),
                    Some("center") => Position::Align(Align::Center),
                    Some("bottom") => Position::Align(Align::End),
                    Some("inside") => Position::Align(Align::Inside),
                    Some("outside") => Position::Align(Align::Outside),
                    _ => {
                        let y = float.twips("tblpY").unwrap_or(0);
                        Position::Offset(emu(tw(y)))
                    }
                },
            ),
            wrap: Wrap::None { behind: false },
            distances: Distances::default(),
        };
        let gap = self.pen.above.gap_to_table(self.rules.compat.pages);
        let y = exact(self.pen.cursor.advanced(gap));
        let origin = Origin {
            paragraph_top: emu(y),
            line_top: emu(y),
            ..Origin::default()
        };
        let page = anchors::page(area, self.pen.number);
        let rect = anchored.place(self.rules.compat.mode, &page, &origin);
        let overlap = table.prop("tblOverlap").val() != Some("never");
        let rect = self.obstacles.resolve(rect, overlap, f)?;
        let mut y = from_emu(rect.top);
        let distance = |key| Emu(float.twips(key).unwrap_or(0)).scale(635, 1);
        let distances = Distances {
            left: distance("leftFromText"),
            right: distance("rightFromText"),
            top: distance("topFromText"),
            bottom: distance("bottomFromText"),
        };
        let whole = self.rules.compat.keep_float;
        if whole {
            y = y.min(sp(area.bottom) - grid.whole.height).max(0);
        }
        let mut state = State::default();
        let mut first = true;
        loop {
            f.step(1)?;
            let costs = self.note_costs(&grid, f)?;
            let room = sp(self.floor()) - y;
            let fit = Fit {
                room: if whole { MAX_LENGTH } else { room },
                page: sp(area.bottom - area.top),
                header: !first,
                forced: self.pen.fresh || whole,
                notes: Some(&costs),
            };
            let piece = grid.place(&state, fit, f)?;
            if !piece.rows.is_empty() {
                first = false;
                let end = y + piece.height;
                let over = end > area.page_height && piece.clipped == 0;
                self.out.overflow(u64::from(over));
                self.out.table(&grid, &piece, (0, y), self.kind, f)?;
                let rect = Rect {
                    left: emu(grid.x),
                    right: emu(grid.x + grid.width),
                    top: emu(y),
                    bottom: emu(end),
                };
                self.obstacles.table(rect, distances, f)?;
                self.table_notes(f)?;
            }
            let Some(next) = piece.next else {
                return Ok(());
            };
            state = next;
            self.advance(false, f)?;
            y = self.y();
        }
    }
}
