use crate::CrateResult as Result;
use weavon_ast::source::{NodeKind, SourceSpan, SpanRecorder};
use weavon_ast::{Block, Cell, ColSpec, ListAttributes, Row, Table, TableBody};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListItem {
    pub(crate) id: i64,
    pub(crate) level: usize,
    pub(crate) ordered: Option<ListAttributes>,
    pub(crate) marker: bool,
    /// Pandoc starts a separate list after a return from a deeper level, and
    /// the last paragraph sets the numbering of the list.
    pub(crate) separate: bool,
}

struct List {
    key: ListItem,
    items: Vec<Vec<Block>>,
    span: SourceSpan,
    item: SourceSpan,
}

#[derive(Default)]
struct Blocks {
    blocks: Vec<Block>,
    lists: Vec<List>,
}

#[derive(Default)]
pub(crate) struct Traced {
    pub(crate) span: SourceSpan,
    pub(crate) inlines: Vec<(NodeKind, SourceSpan)>,
    pub(crate) item: SourceSpan,
}

#[derive(Default)]
pub(crate) struct Trace {
    pub(crate) recorder: Option<SpanRecorder>,
    pub(crate) tokens: Vec<SourceSpan>,
    pub(crate) at: SourceSpan,
}

impl Trace {
    fn record(&mut self, kind: NodeKind, span: SourceSpan) {
        if let Some(recorder) = &mut self.recorder {
            recorder.record(kind, span);
        }
    }

    fn paragraph(&mut self, block: &Block, traced: &Traced) {
        if let Some(recorder) = &mut self.recorder {
            recorder.record_block(block, traced.span);
            for &(kind, span) in &traced.inlines {
                recorder.record_nested(kind, span);
            }
        }
    }
}

impl Blocks {
    fn close_list(&mut self, trace: &mut Trace) {
        if let Some(list) = self.lists.pop() {
            let block = match list.key.ordered {
                Some(attrs) => Block::ordered_list(attrs, list.items),
                None => Block::BulletList(list.items),
            };
            trace.record(NodeKind::Item, list.item);
            trace.record(NodeKind::of_block(&block), list.span);
            self.push(block, list.span);
        }
    }

    fn push(&mut self, block: Block, span: SourceSpan) {
        if let Some(list) = self.lists.last_mut()
            && let Some(item) = list.items.last_mut()
        {
            list.item = list.item.cover(span);
            list.span = list.span.cover(span);
            item.push(block);
        } else {
            self.blocks.push(block);
        }
    }

    fn list_paragraph(
        &mut self,
        block: Block,
        key: ListItem,
        child_depth: usize,
        traced: &Traced,
        budget: &mut Budget,
    ) -> Result<usize> {
        let mut returned = false;
        while self.lists.last().is_some_and(|list| {
            list.key.level > key.level
                || (list.key.level == key.level && (returned || list.key.id != key.id))
        }) {
            returned = key.separate;
            self.close_list(&mut budget.trace);
        }
        let new_list = self
            .lists
            .last()
            .is_none_or(|list| list.key.level < key.level);
        let depth = budget.check_depth(self.lists.len() + usize::from(new_list), child_depth)?;
        if new_list {
            self.lists.push(List {
                key,
                items: Vec::new(),
                span: traced.item,
                item: traced.item,
            });
        }
        if let Some(list) = self.lists.last_mut()
            && key.separate
        {
            list.key.ordered = key.ordered;
        }
        if let Some(list) = self.lists.last_mut()
            && (key.marker || list.items.is_empty())
        {
            if !list.items.is_empty() {
                budget.trace.record(NodeKind::Item, list.item);
            }
            list.item = traced.item;
            list.items.push(Vec::new());
        }
        budget.trace.paragraph(&block, traced);
        self.push(block, traced.item);
        Ok(depth)
    }

    fn close_lists(&mut self, trace: &mut Trace) {
        while !self.lists.is_empty() {
            self.close_list(trace);
        }
    }

    fn take(&mut self, trace: &mut Trace) -> Vec<Block> {
        self.close_lists(trace);
        std::mem::take(&mut self.blocks)
    }
}

struct OpenTable {
    level: usize,
    rows: Vec<Row>,
    cells: Vec<Cell>,
    content: Vec<Block>,
    columns: usize,
    counted_cells: usize,
    span: SourceSpan,
}

#[derive(Default)]
pub(crate) struct Flow {
    pub(crate) native_note: bool,
    root: Blocks,
    tables: Vec<OpenTable>,
    max_depth: usize,
}

pub(crate) struct Budget {
    pub(crate) depth: usize,
    pub(crate) cells_left: usize,
    pub(crate) trace: Trace,
}

impl Budget {
    fn check_depth(&self, parents: usize, child: usize) -> Result<usize> {
        parents
            .checked_add(child)
            .filter(|&depth| depth <= self.depth)
            .ok_or_else(|| crate::app_err("The RTF nesting limit was exceeded.").into())
    }

    fn cells(&mut self, count: usize) -> Result<()> {
        self.cells_left = self
            .cells_left
            .checked_sub(count)
            .ok_or_else(|| crate::app_err("The RTF table cell limit was exceeded."))?;
        Ok(())
    }
}

impl Flow {
    fn open(&mut self, level: usize, span: SourceSpan) {
        self.tables.push(OpenTable {
            level,
            rows: Vec::new(),
            cells: Vec::new(),
            content: Vec::new(),
            columns: 0,
            counted_cells: 0,
            span,
        });
    }

    fn enter(&mut self, level: usize, budget: &mut Budget) -> Result<()> {
        if level > budget.depth {
            return Err(crate::app_err("RTF tables are nested too deeply.").into());
        }
        while self.tables.last().is_some_and(|table| table.level > level) {
            self.close_table(budget)?;
        }
        if level > 0 && self.tables.is_empty() {
            self.open(1, budget.trace.at);
        }
        if self.tables.last().is_some_and(|table| table.level < level) {
            self.open(level, budget.trace.at);
        }
        if let Some(table) = self.tables.last_mut() {
            table.span = table.span.cover(budget.trace.at);
        }
        self.max_depth = self.max_depth.max(self.tables.len());
        Ok(())
    }

    pub(crate) fn leave_completed(&mut self, level: usize, budget: &mut Budget) -> Result<()> {
        while self.tables.last().is_some_and(|table| {
            table.level > level
                && !table.rows.is_empty()
                && table.cells.is_empty()
                && table.content.is_empty()
        }) {
            self.close_table(budget)?;
        }
        Ok(())
    }

    pub(crate) fn paragraph(
        &mut self,
        block: Block,
        level: usize,
        item: Option<ListItem>,
        child_depth: usize,
        traced: &Traced,
        budget: &mut Budget,
    ) -> Result<()> {
        self.enter(level, budget)?;
        if let Some(table) = self.tables.last_mut() {
            table.span = table.span.cover(traced.span);
        }
        let depth = if let Some(item) = item {
            self.root
                .list_paragraph(block, item, child_depth, traced, budget)?
        } else {
            let depth = budget.check_depth(self.tables.len(), child_depth)?;
            self.root.close_lists(&mut budget.trace);
            budget.trace.paragraph(&block, traced);
            if let Some(table) = self.tables.last_mut() {
                table.content.push(block);
            } else {
                self.root.blocks.push(block);
            }
            depth
        };
        self.max_depth = self.max_depth.max(depth);
        Ok(())
    }

    pub(crate) fn cell(&mut self, level: usize, budget: &mut Budget) -> Result<()> {
        self.enter(level, budget)?;
        if let Some(table) = self.tables.last_mut() {
            budget.cells(1)?;
            let content = std::mem::take(&mut table.content);
            table.cells.push(Cell {
                content,
                ..Cell::default()
            });
            table.counted_cells += 1;
        }
        Ok(())
    }

    pub(crate) fn start_row(&mut self, budget: &mut Budget) -> Result<()> {
        if self
            .tables
            .last()
            .is_some_and(|table| table.cells.is_empty() && !table.content.is_empty())
        {
            self.enter(0, budget)?;
        }
        Ok(())
    }

    pub(crate) fn row(&mut self, level: usize, budget: &mut Budget) -> Result<()> {
        self.enter(level, budget)?;
        if let Some(table) = self.tables.last_mut() {
            table.content.clear();
            table.finish_row();
        }
        Ok(())
    }

    fn close_table(&mut self, budget: &mut Budget) -> Result<()> {
        let Some(mut table) = self.tables.pop() else {
            return Ok(());
        };
        let trailing = (self.native_note && table.cells.is_empty())
            .then(|| std::mem::take(&mut table.content));
        table.finish_row();
        if table.rows.is_empty() && trailing.is_none() {
            return Ok(());
        }
        let blocks = if let Some(parent) = self.tables.last_mut() {
            parent.span = parent.span.cover(table.span);
            &mut parent.content
        } else {
            &mut self.root.blocks
        };
        if !table.rows.is_empty() {
            blocks.push(table.into_block(budget)?);
        }
        if let Some(content) = trailing {
            blocks.extend(content);
        }
        Ok(())
    }

    pub(crate) fn finish(mut self, budget: &mut Budget) -> Result<(Vec<Block>, usize)> {
        self.enter(0, budget)?;
        Ok((self.root.take(&mut budget.trace), self.max_depth))
    }
}

impl OpenTable {
    fn into_block(mut self, budget: &mut Budget) -> Result<Block> {
        let padding = self
            .columns
            .checked_mul(self.rows.len())
            .and_then(|total| total.checked_sub(self.counted_cells))
            .ok_or_else(|| crate::app_err("The RTF table cell limit was exceeded."))?;
        budget.cells(padding.saturating_add(self.columns))?;
        for row in &mut self.rows {
            row.cells.resize_with(self.columns, Cell::default);
        }
        let block = Block::Table(Box::new(Table {
            col_specs: vec![ColSpec::default(); self.columns].into(),
            bodies: vec![TableBody {
                body: self.rows,
                ..TableBody::default()
            }],
            ..Table::default()
        }));
        budget.trace.record(NodeKind::Table, self.span);
        Ok(block)
    }

    fn finish_row(&mut self) {
        if !self.cells.is_empty() {
            self.columns = self.columns.max(self.cells.len());
            self.rows.push(Row {
                cells: std::mem::take(&mut self.cells),
                ..Row::default()
            });
        }
    }
}
