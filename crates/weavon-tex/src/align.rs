//! `\halign` and `\valign`, as the TeXbook describes them in chapter 22.

use crate::budget::MeteredVec;
use crate::engine::{Cmd, Engine, Frame, NO_CELL, PREAMBLE, Run, Scanning};
use crate::error::Problem;
use crate::list::{GroupData, GroupKind, Mode, NO_DEPTH};
use crate::node::{BoxKind, BoxNode, GlueSet, Node, Nodes, RUNNING, Rule, Unset};
use crate::pack::{BoxSpec, Totals};
use crate::primitives::{Command, DimenParam, GlueParam, IntParam, Primitive, ToksParam};
use crate::scaled::{Glue, Order, Scaled};
use crate::ship::rounded;
use crate::store::Value;
use crate::token::{Cat, Name, Token, TokenList};

/// The width of an entry that covers more than one column.
#[derive(Debug, Clone, Copy)]
struct Span {
    /// The number of columns after the first one.
    more: usize,
    width: Scaled,
}

#[derive(Debug)]
struct Column {
    before: TokenList,
    after: TokenList,
    /// `None` for a column with no entry of its own.
    width: Option<Scaled>,
    spans: MeteredVec<Span>,
}

impl Column {
    fn widen(&mut self, more: usize, width: Scaled) -> Result<(), crate::Halt> {
        if more == 0 {
            self.width = Some(self.width.map_or(width, |old| old.max(width)));
            return Ok(());
        }
        let known = self.spans.iter().position(|span| span.more == more);
        match known {
            Some(index) => {
                let span = &mut self.spans[index];
                span.width = span.width.max(width);
                Ok(())
            }
            None => self.spans.push(Span { more, width }),
        }
    }
}

/// The command that ended an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellEnd {
    Tab,
    Span,
    Row,
}

/// An alignment that is not complete.
#[derive(Debug)]
pub(crate) struct Alignment {
    horizontal: bool,
    columns: MeteredVec<Column>,
    /// The `\tabskip` glue before each column and after the last one.
    skips: MeteredVec<Glue>,
    /// The next column that the preamble repeats.
    repeat: Option<usize>,
    column: usize,
    /// The first column of the current entry.
    span_start: usize,
    omits: bool,
    end: CellEnd,
    /// The inserts and marks of the current row.
    moved: Nodes,
    outer_state: i32,
    /// The input line of the command.
    line: u32,
}

fn cell_end(cmd: Cmd) -> Option<CellEnd> {
    Some(match cmd {
        Cmd::Char(_, Cat::AlignmentTab) => CellEnd::Tab,
        Cmd::Primitive(Primitive::Command(Command::Span)) => CellEnd::Span,
        Cmd::Primitive(Primitive::Command(Command::Cr | Command::CrCr)) => CellEnd::Row,
        _ => return None,
    })
}

impl Engine<'_> {
    /// Ends the text of an entry when `token` is a tab or the end of a row.
    /// The template after the entry then comes next.
    pub(crate) fn ends_cell(&mut self, token: Token) -> Run<bool> {
        let Some(end) = cell_end(self.cmd(token)) else {
            return Ok(false);
        };
        let Some(alignment) = self.alignments.last_mut() else {
            return Ok(false);
        };
        alignment.end = end;
        let after = alignment.columns.get(alignment.column);
        let after = after.filter(|_| !alignment.omits);
        let after = after.map(|column| column.after.clone());
        self.align_state = NO_CELL;
        match after {
            Some(after) => self.push_list(after)?,
            None => self.push_pending(Token::name(Name::END_TEMPLATE))?,
        }
        Ok(true)
    }

    pub(crate) fn begin_alignment(&mut self, token: Token, command: Command) -> Run<()> {
        let in_display = self.list.mode.is_math();
        if in_display {
            if self.innermost() != Some(GroupKind::MathShift) {
                return self.close_other_group(token);
            }
            if !self.list.nodes.is_empty() || self.list.fraction.is_some() {
                self.report(Problem::ImproperAlignment, "")?;
                self.clear_formula();
            }
        }
        let horizontal = command == Command::HAlign;
        let outer_state = std::mem::replace(&mut self.align_state, PREAMBLE);
        let prev_depth = match self.nest.last() {
            Some(around) if in_display => around.prev_depth,
            _ => self.list.prev_depth,
        };
        let space_factor = self.list.space_factor;
        self.push_level(match horizontal {
            true => Mode::InternalVertical,
            false => Mode::RestrictedHorizontal,
        })?;
        self.list.prev_depth = prev_depth;
        self.list.space_factor = space_factor;
        let line = self.list.line;
        let spec = self.scan_box_spec()?;
        self.enter_group(GroupKind::Align, GroupData::Spec(spec))?;
        self.scan_left_brace()?;
        let mut alignment = Alignment {
            horizontal,
            columns: MeteredVec::new(&self.meter),
            skips: MeteredVec::new(&self.meter),
            repeat: None,
            column: 0,
            span_start: 0,
            omits: false,
            end: CellEnd::Row,
            moved: self.nodes(),
            outer_state,
            line,
        };
        let outer = std::mem::replace(&mut self.scanning, Scanning::Aligning(token));
        self.align_state = PREAMBLE;
        while !self.scan_column(&mut alignment)? {}
        self.scanning = outer;
        let last = self.vars.glue(GlueParam::TabSkip);
        alignment.skips.push(last)?;
        self.enter_group(GroupKind::Align, GroupData::None)?;
        self.alignments.push(alignment);
        self.push_list(self.vars.toks(ToksParam::EveryCr))?;
        self.start_row_or_end()
    }

    /// Reads the templates of one column. Returns `true` after the last
    /// column.
    fn scan_column(&mut self, alignment: &mut Alignment) -> Run<bool> {
        let skip = self.vars.glue(GlueParam::TabSkip);
        alignment.skips.push(skip)?;
        let base = self.scratch.len();
        while let Some(token) = self.next_preamble_token()? {
            let cmd = self.cmd(token);
            let is_start = self.scratch.len() == base;
            match cell_end(cmd) {
                Some(end) if self.align_state == PREAMBLE => {
                    if is_start && alignment.repeat.is_none() && end == CellEnd::Tab {
                        alignment.repeat = Some(alignment.columns.len());
                        continue;
                    }
                    self.report(Problem::MissingParameter, "")?;
                    self.back(token)?;
                    break;
                }
                _ => {}
            }
            match cmd {
                Cmd::Char(_, Cat::Parameter) => break,
                Cmd::Char(_, Cat::Space) if is_start => {}
                _ => self.push_scratch(token.plain())?,
            }
        }
        let before = self.take_scratch(base)?;
        let end = loop {
            let Some(token) = self.next_preamble_token()? else {
                break CellEnd::Row;
            };
            let cmd = self.cmd(token);
            match cell_end(cmd) {
                Some(end) if self.align_state == PREAMBLE => break end,
                _ if matches!(cmd, Cmd::Char(_, Cat::Parameter)) => {
                    self.report(Problem::TwoParameters, "")?;
                }
                _ => self.push_scratch(token.plain())?,
            }
        };
        self.push_scratch(Token::name(Name::END_TEMPLATE))?;
        let after = self.take_scratch(base)?;
        alignment.columns.push(Column {
            before,
            after,
            width: None,
            spans: MeteredVec::new(&self.meter),
        })?;
        Ok(end == CellEnd::Row)
    }

    /// Reads a token of the preamble. The engine expands the token after
    /// `\span` and runs an assignment to `\tabskip`.
    fn next_preamble_token(&mut self) -> Run<Option<Token>> {
        loop {
            let mut next = self.fetch()?;
            while let Some(token) = next
                && self.cmd(token) == Cmd::Primitive(Primitive::Command(Command::Span))
            {
                next = self.fetch()?;
                if let Some(token) = next
                    && self.is_expandable(token)
                {
                    self.expand(token)?;
                    next = self.fetch()?;
                }
            }
            match next.map(|token| self.cmd(token)) {
                Some(Cmd::EndCell) => self.report(Problem::InterwovenAlignment, "")?,
                Some(Cmd::Primitive(Primitive::GlueParam(GlueParam::TabSkip))) => {
                    self.skip_equals()?;
                    let glue = Value::Glue(self.scan_glue(false)?);
                    let global = self.vars.int(IntParam::GlobalDefs) > 0;
                    self.vars.set(GlueParam::TabSkip.into(), glue, global)?;
                }
                _ => return Ok(next),
            }
        }
    }

    /// Reads the next token that is not a space. A macro with `\protected`
    /// does not expand.
    fn next_in_row(&mut self) -> Run<Option<Token>> {
        loop {
            let Some(token) = self.fetch()? else {
                return Ok(None);
            };
            let is_protected =
                matches!(self.macro_of(token), Some(code) if code.prefixes.protected);
            if self.is_expandable(token) && !is_protected {
                self.expand(token)?;
            } else if !self.is_space(token) {
                return Ok(Some(token));
            }
        }
    }

    /// Starts a new row, a `\noalign` group or the end of the alignment.
    pub(crate) fn start_row_or_end(&mut self) -> Run<()> {
        loop {
            self.align_state = NO_CELL;
            let next = self.next_in_row()?;
            let is_vertical = self.list.mode.is_vertical();
            match next.map(|next| self.cmd(next)) {
                Some(Cmd::Primitive(Primitive::Command(Command::NoAlign))) => {
                    self.scan_left_brace()?;
                    self.enter_group(GroupKind::NoAlign, GroupData::None)?;
                    if is_vertical {
                        self.reset_paragraph()?;
                    }
                    return Ok(());
                }
                Some(Cmd::Char(_, Cat::EndGroup)) => return self.finish_alignment(),
                Some(Cmd::Primitive(Primitive::Command(Command::CrCr))) => {}
                _ => {
                    self.start_row()?;
                    return self.start_cell(next);
                }
            }
        }
    }

    fn start_row(&mut self) -> Run<()> {
        let empty = self.nodes();
        let Some(alignment) = self.alignments.last_mut() else {
            return Ok(());
        };
        alignment.column = 0;
        alignment.moved = empty;
        let first = alignment.skips.first().copied().unwrap_or_default();
        let mode = match alignment.horizontal {
            true => Mode::RestrictedHorizontal,
            false => Mode::InternalVertical,
        };
        self.push_level(mode)?;
        self.list.space_factor = 0;
        self.list.prev_depth = Scaled::ZERO;
        self.list
            .nodes
            .push(Node::param(first, GlueParam::TabSkip))?;
        self.start_entry(0)
    }

    /// Starts the list of an entry whose first column is `column`.
    fn start_entry(&mut self, column: usize) -> Run<()> {
        let mode = self.list.mode;
        self.push_level(mode)?;
        if mode.is_vertical() {
            self.list.prev_depth = NO_DEPTH;
            self.reset_paragraph()?;
        }
        if let Some(alignment) = self.alignments.last_mut() {
            alignment.span_start = column;
        }
        Ok(())
    }

    /// Starts the text of a column. `next` is the first token of the text.
    fn start_cell(&mut self, next: Option<Token>) -> Run<()> {
        let omits = next.map(|next| self.cmd(next))
            == Some(Cmd::Primitive(Primitive::Command(Command::Omit)));
        let Some(alignment) = self.alignments.last_mut() else {
            return Ok(());
        };
        alignment.omits = omits;
        if omits {
            self.align_state = 0;
            return Ok(());
        }
        let column = alignment.columns.get(alignment.column);
        let before = column.map(|column| column.before.clone());
        self.back_some(next)?;
        self.push_frame(Frame::Template {
            list: before.unwrap_or_default(),
            at: 0,
        })
    }

    /// Runs the end of the template of an entry.
    pub(crate) fn end_cell(&mut self, token: Token) -> Run<()> {
        if self.innermost() != Some(GroupKind::Align) {
            return self.close_other_group(token);
        }
        if !self.ends_last_paragraph(GroupKind::Align, token)? {
            return Ok(());
        }
        if self.align_state < NO_CELL / 2 {
            self.report(Problem::InterwovenAlignment, "")?;
        }
        let Some(mut alignment) = self.alignments.pop() else {
            return Ok(());
        };
        let next = alignment.column + 1;
        if next >= alignment.columns.len() && alignment.end != CellEnd::Row {
            match alignment.repeat {
                Some(source) => {
                    let column = &alignment.columns[source];
                    let column = Column {
                        before: column.before.clone(),
                        after: column.after.clone(),
                        width: None,
                        spans: MeteredVec::new(&self.meter),
                    };
                    let skip = alignment.skips[source + 1];
                    alignment.columns.push(column)?;
                    alignment.skips.push(skip)?;
                    alignment.repeat = Some(source + 1);
                }
                None => {
                    self.report(Problem::ExtraTab, "")?;
                    alignment.end = CellEnd::Row;
                }
            }
        }
        let end = alignment.end;
        if end != CellEnd::Span {
            self.leave_group()?;
            self.enter_group(GroupKind::Align, GroupData::None)?;
            self.finish_entry(&mut alignment)?;
        }
        alignment.column = next;
        self.alignments.push(alignment);
        match end {
            CellEnd::Row => return self.finish_row(),
            CellEnd::Tab => self.start_entry(next)?,
            CellEnd::Span => {}
        }
        self.align_state = NO_CELL;
        let token = self.next_in_row()?;
        self.start_cell(token)
    }

    /// Adds an entry to its row.
    fn finish_entry(&mut self, alignment: &mut Alignment) -> Run<()> {
        let nodes = self.pop_level();
        self.charge(nodes.len())?;
        let totals = Totals::of(&nodes);
        let (boxed, size) = if alignment.horizontal {
            let boxed = self.hpack_line(nodes, BoxSpec::Natural, &mut alignment.moved)?;
            let size = boxed.width;
            (boxed, size)
        } else {
            let boxed = self.vpack(nodes, BoxSpec::Natural, Scaled::ZERO)?;
            let size = boxed.height;
            (boxed, size)
        };
        let more = alignment.column - alignment.span_start;
        if let Some(column) = alignment.columns.get_mut(alignment.span_start) {
            let spans = column.spans.len();
            column.widen(more, size)?;
            self.charge(1 + spans)?;
        }
        let unset = self.hold(Unset {
            width: boxed.width,
            height: boxed.height,
            depth: boxed.depth,
            spans: more,
            stretch: Totals::strongest(totals.stretch),
            shrink: Totals::strongest(totals.shrink),
            list: boxed.list,
        })?;
        self.list.nodes.push(Node::Unset(unset))?;
        let skip = alignment.skips.get(alignment.column + 1).copied();
        let skip = Node::param(skip.unwrap_or_default(), GlueParam::TabSkip);
        self.list.nodes.push(skip)
    }

    fn finish_row(&mut self) -> Run<()> {
        let nodes = self.pop_level();
        let horizontal = self.list.mode.is_vertical();
        let boxed = match horizontal {
            true => self.hpack(nodes, BoxSpec::Natural)?,
            false => self.vpack(nodes, BoxSpec::Natural, Scaled::MAX)?,
        };
        let (height, depth) = (boxed.height, boxed.depth);
        let row = Node::Unset(self.hold(Unset {
            width: boxed.width,
            height,
            depth,
            spans: 0,
            stretch: Default::default(),
            shrink: Default::default(),
            list: boxed.list,
        })?);
        if horizontal {
            self.append_line_node(row, height, depth)?;
            let empty = self.nodes();
            if let Some(alignment) = self.alignments.last_mut() {
                let mut moved = std::mem::replace(&mut alignment.moved, empty);
                self.list.nodes.extend(moved.drain(..))?;
            }
        } else {
            self.list.nodes.push(row)?;
            self.list.space_factor = 1000;
        }
        self.push_list(self.vars.toks(ToksParam::EveryCr))?;
        self.start_row_or_end()
    }

    /// Finds the final widths of the columns. An entry over more than one
    /// column gives its last column the width that the other columns do not
    /// have.
    fn column_widths(&mut self, alignment: &mut Alignment) -> Run<Vec<Scaled>> {
        let mut widths = Vec::with_capacity(alignment.columns.len());
        for index in 0..alignment.columns.len() {
            let column = &mut alignment.columns[index];
            if column.width.is_none() {
                alignment.skips[index + 1] = Glue::default();
            }
            let width = column.width.unwrap_or_default();
            widths.push(width);
            let used = width + alignment.skips[index + 1].width;
            let spans: Vec<Span> = column.spans.drain(..).collect();
            self.charge(1 + spans.len())?;
            if let Some(next) = alignment.columns.get_mut(index + 1) {
                for span in spans {
                    let known = next.spans.len();
                    next.widen(span.more - 1, span.width - used)?;
                    self.charge(1 + known)?;
                }
            }
        }
        Ok(widths)
    }

    fn finish_alignment(&mut self) -> Run<()> {
        self.leave_group()?;
        let spec = match self.leave_group()?.map(|group| group.data) {
            Some(GroupData::Spec(spec)) => spec,
            _ => BoxSpec::Natural,
        };
        let Some(mut alignment) = self.alignments.pop() else {
            return Ok(());
        };
        self.align_state = alignment.outer_state;
        let around = self.nest.last().map(|level| level.mode);
        let in_display = around == Some(Mode::DisplayMath);
        let shift = match in_display {
            true => self.vars.size(DimenParam::DisplayIndent),
            false => Scaled::ZERO,
        };
        let widths = self.column_widths(&mut alignment)?;
        let mut preamble = self.nodes();
        for (index, skip) in alignment.skips.iter().enumerate() {
            if let Some(width) = index.checked_sub(1).and_then(|index| widths.get(index)) {
                preamble.push(Node::Rule(match alignment.horizontal {
                    true => Rule {
                        width: *width,
                        height: Scaled::ZERO,
                        depth: Scaled::ZERO,
                    },
                    false => Rule {
                        width: Scaled::ZERO,
                        height: *width,
                        depth: Scaled::ZERO,
                    },
                }))?;
            }
            preamble.push(Node::param(*skip, GlueParam::TabSkip))?;
        }
        self.pack_line = Some(alignment.line);
        let model = match alignment.horizontal {
            true => self.hpack_with_rule(preamble, spec, Scaled::ZERO)?,
            false => self.vpack(preamble, spec, Scaled::MAX)?,
        };
        self.pack_line = None;
        let prev_depth = self.list.prev_depth;
        let space_factor = self.list.space_factor;
        let mut rows = self.pop_level();
        let mut nodes = self.nodes();
        for row in rows.drain(..) {
            self.charge(1)?;
            nodes.push(match row {
                Node::Unset(row) => {
                    let row = row.take();
                    let mut boxed = self.set_row(row, &alignment, &widths, &model)?;
                    boxed.shift = shift;
                    boxed.is_display = in_display && alignment.horizontal;
                    Node::Box(self.boxed(boxed)?)
                }
                Node::Rule(rule) => {
                    let or_model = |size, model| if size == RUNNING { model } else { size };
                    let rule = Node::Rule(Rule {
                        width: or_model(rule.width, model.width),
                        height: or_model(rule.height, model.height),
                        depth: or_model(rule.depth, model.depth),
                    });
                    if shift == Scaled::ZERO {
                        rule
                    } else {
                        let mut list = self.nodes();
                        list.push(rule)?;
                        let mut boxed = self.hpack(list, BoxSpec::Natural)?;
                        boxed.shift = shift;
                        Node::Box(self.boxed(boxed)?)
                    }
                }
                node => node,
            })?;
        }
        if in_display {
            return self.finish_display_alignment(nodes, prev_depth);
        }
        self.charge(nodes.len())?;
        self.list.nodes.extend(nodes.drain(..))?;
        if alignment.horizontal {
            self.list.prev_depth = prev_depth;
        } else {
            self.list.space_factor = space_factor;
        }
        self.build_page_after_list()
    }

    /// Gives a row and its entries their final sizes.
    fn set_row(
        &mut self,
        row: Unset,
        alignment: &Alignment,
        widths: &[Scaled],
        model: &BoxNode,
    ) -> Run<BoxNode> {
        let horizontal = alignment.horizontal;
        let kind = match horizontal {
            true => BoxKind::Horizontal,
            false => BoxKind::Vertical,
        };
        let sized = |size: Scaled| {
            let mut boxed = BoxNode::empty(kind);
            match horizontal {
                true => boxed.width = size,
                false => boxed.height = size,
            }
            boxed
        };
        let width_of = |column: usize| widths.get(column).copied().unwrap_or_default();
        let count = row.list.nodes().len();
        self.charge(count)?;
        let mut cells = row.list.thaw(&self.meter)?;
        let mut nodes = self.nodes();
        let mut column = 0;
        for cell in cells.drain(..) {
            let Node::Unset(cell) = cell else {
                nodes.push(cell)?;
                continue;
            };
            let cell = cell.take();
            let own = width_of(column);
            let mut full = own;
            let mut blanks = self.nodes();
            for _ in 0..cell.spans {
                self.charge(1)?;
                column += 1;
                let skip = alignment.skips.get(column).copied().unwrap_or_default();
                full += skip.width;
                match model.glue {
                    GlueSet::Stretch(order, ratio) if order == skip.stretch_order => {
                        full += rounded(ratio * f64::from(skip.stretch.0));
                    }
                    GlueSet::Shrink(order, ratio) if order == skip.shrink_order => {
                        full -= rounded(ratio * f64::from(skip.shrink.0));
                    }
                    _ => {}
                }
                full += width_of(column);
                blanks.push(Node::param(skip, GlueParam::TabSkip))?;
                blanks.push(Node::Box(self.boxed(sized(width_of(column)))?))?;
            }
            let mut boxed = sized(own);
            let natural = match horizontal {
                true => cell.width,
                false => cell.height,
            };
            if horizontal {
                (boxed.height, boxed.depth) = (row.height, row.depth);
            } else {
                (boxed.width, boxed.depth) = (row.width, cell.depth);
            }
            boxed.glue = cell_glue(&cell, natural, full);
            boxed.list = cell.list;
            nodes.push(Node::Box(self.boxed(boxed)?))?;
            nodes.extend(blanks.drain(..))?;
            column += 1;
        }
        Ok(BoxNode {
            kind,
            width: if horizontal { model.width } else { row.width },
            height: if horizontal { row.height } else { model.height },
            depth: row.depth,
            shift: Scaled::ZERO,
            glue: model.glue,
            is_display: false,
            list: self.freeze(nodes)?,
        })
    }

    /// Reports a tab or the end of a row outside an entry.
    pub(crate) fn report_misplaced_tab(&mut self, token: Token) -> Run<()> {
        if self.align_state.unsigned_abs() > 2 {
            return self.report_token(Problem::MisplacedTab, Some(token));
        }
        self.back(token)?;
        if self.align_state < 0 {
            self.report(Problem::MissingLeftBrace, "")?;
            self.align_state += 1;
            self.back(Token::char('{', Cat::BeginGroup))
        } else {
            self.report(Problem::ExtraGroupEnd, "")?;
            self.align_state -= 1;
            self.back(Token::RIGHT_BRACE)
        }
    }
}

/// The glue of an entry whose natural size is `natural`, in the space `size`.
fn cell_glue(cell: &Unset, natural: Scaled, size: Scaled) -> GlueSet {
    let excess = size - natural;
    let ratio = |total: Scaled| match total {
        Scaled::ZERO => 0.0,
        total => f64::from(excess.0.wrapping_abs()) / f64::from(total.0),
    };
    let (stretch, stretch_order) = cell.stretch;
    let (shrink, shrink_order) = cell.shrink;
    match excess.cmp(&Scaled::ZERO) {
        std::cmp::Ordering::Equal => GlueSet::Natural,
        std::cmp::Ordering::Greater => GlueSet::Stretch(stretch_order, ratio(stretch)),
        std::cmp::Ordering::Less
            if shrink_order == Order::Normal && shrink != Scaled::ZERO && -excess > shrink =>
        {
            GlueSet::Shrink(shrink_order, 1.0)
        }
        std::cmp::Ordering::Less => GlueSet::Shrink(shrink_order, ratio(shrink)),
    }
}
