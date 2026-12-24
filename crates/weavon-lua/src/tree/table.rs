//! Shared captions, cells, rows and table sections of the document tree.

use super::*;

/// Shared caption.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SCaptionData {
    pub(crate) short: Option<Vec<SInline>>,
    pub(crate) long: Vec<SBlock>,
}

/// Reference-counted copy-on-write caption.
pub(crate) type SCaption = Shared<SCaptionData>;

impl Measure for SCaptionData {
    fn measure(&self) -> (Stats, usize) {
        let short = self.short.as_deref().map(inlines_stats).unwrap_or_default();
        let long = blocks_stats(&self.long);
        let stats = Stats {
            child_height: short.list_height.max(long.list_height),
            expanded_nodes: short.expanded_nodes.saturating_add(long.expanded_nodes),
            expanded_bytes: short.expanded_bytes.saturating_add(long.expanded_bytes),
        };
        let short_cap = self
            .short
            .as_ref()
            .map_or(0, |v| v.capacity().saturating_mul(size_of::<SInline>()));
        let heap = size_of::<SharedInner<Self>>()
            .saturating_add(short_cap)
            .saturating_add(self.long.capacity().saturating_mul(size_of::<SBlock>()));
        (stats, heap)
    }
}

impl SCaption {
    pub(crate) fn from_ast(lua: &Lua, cap: &Caption) -> Peek<Self> {
        let short = match &cap.short {
            Some(s) => Some(inlines_from_ast(lua, s)?),
            None => None,
        };
        Self::new_lua(
            lua,
            SCaptionData {
                short,
                long: blocks_from_ast(lua, &cap.long)?,
            },
        )
    }

    pub(crate) fn to_ast(&self) -> Caption {
        Caption {
            short: self.data().short.as_deref().map(inlines_to_ast),
            long: blocks_to_ast(&self.data().long),
        }
    }
}

/// Shared table cell.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SCellData {
    pub(crate) attr: Attr,
    pub(crate) align: Alignment,
    pub(crate) row_span: i64,
    pub(crate) col_span: i64,
    pub(crate) content: Vec<SBlock>,
}

/// Reference-counted copy-on-write table cell.
pub(crate) type SCell = Shared<SCellData>;

impl Measure for SCellData {
    fn measure(&self) -> (Stats, usize) {
        let (an, ab) = attr_counts(&self.attr);
        let ls = blocks_stats(&self.content);
        let stats = Stats {
            child_height: ls.list_height,
            expanded_nodes: 1usize.saturating_add(an).saturating_add(ls.expanded_nodes),
            expanded_bytes: ab.saturating_add(ls.expanded_bytes),
        };
        let heap = size_of::<SharedInner<Self>>()
            .saturating_add(attr_heap_bytes(&self.attr))
            .saturating_add(self.content.capacity().saturating_mul(size_of::<SBlock>()));
        (stats, heap)
    }
}

impl SCell {
    pub(crate) fn from_ast(lua: &Lua, cell: &AstCell) -> Peek<Self> {
        Self::new_lua(
            lua,
            SCellData {
                attr: cell.attr.clone(),
                align: cell.align,
                row_span: cell.row_span,
                col_span: cell.col_span,
                content: blocks_from_ast(lua, &cell.content)?,
            },
        )
    }

    pub(crate) fn to_ast(&self) -> AstCell {
        AstCell {
            attr: self.data().attr.clone(),
            align: self.data().align,
            row_span: self.data().row_span,
            col_span: self.data().col_span,
            content: blocks_to_ast(&self.data().content),
        }
    }
}

/// Shared table row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SRowData {
    pub(crate) attr: Attr,
    pub(crate) cells: Vec<SCell>,
}

/// Reference-counted copy-on-write table row.
pub(crate) type SRow = Shared<SRowData>;

impl Measure for SRowData {
    fn measure(&self) -> (Stats, usize) {
        let (an, ab) = attr_counts(&self.attr);
        let mut height = 0u32;
        let mut nodes = 1usize.saturating_add(an);
        let mut bytes = ab;
        for cell in &self.cells {
            let s = cell.stats();
            height = height.max(s.child_height);
            nodes = nodes.saturating_add(s.expanded_nodes);
            bytes = bytes.saturating_add(s.expanded_bytes);
        }
        let stats = Stats {
            child_height: height,
            expanded_nodes: nodes,
            expanded_bytes: bytes,
        };
        let heap = size_of::<SharedInner<Self>>()
            .saturating_add(attr_heap_bytes(&self.attr))
            .saturating_add(self.cells.capacity().saturating_mul(size_of::<SCell>()));
        (stats, heap)
    }
}

impl SRow {
    pub(crate) fn from_ast(lua: &Lua, row: &Row) -> Peek<Self> {
        let mut cells = Vec::with_capacity(row.cells.len());
        for cell in &row.cells {
            cells.push(SCell::from_ast(lua, cell)?);
        }
        Self::new_lua(
            lua,
            SRowData {
                attr: row.attr.clone(),
                cells,
            },
        )
    }

    pub(crate) fn to_ast(&self) -> Row {
        Row {
            attr: self.data().attr.clone(),
            cells: self.data().cells.iter().map(SCell::to_ast).collect(),
        }
    }
}

fn rows_from_ast(lua: &Lua, rows: &[Row]) -> Peek<Vec<SRow>> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(SRow::from_ast(lua, row)?);
    }
    Ok(out)
}

fn rows_to_ast(rows: &[SRow]) -> Vec<Row> {
    rows.iter().map(SRow::to_ast).collect()
}

fn rows_stats(rows: &[SRow]) -> Stats {
    let mut height = 0u32;
    let mut nodes = 0usize;
    let mut bytes = 0usize;
    for row in rows {
        let s = row.stats();
        height = height.max(s.child_height);
        nodes = nodes.saturating_add(s.expanded_nodes);
        bytes = bytes.saturating_add(s.expanded_bytes);
    }
    Stats {
        child_height: height,
        expanded_nodes: nodes,
        expanded_bytes: bytes,
    }
}

/// Shared `TableHead` / `TableFoot`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct STableSectionData {
    pub(crate) attr: Attr,
    pub(crate) rows: Vec<SRow>,
}

impl Measure for STableSectionData {
    fn measure(&self) -> (Stats, usize) {
        let (an, ab) = attr_counts(&self.attr);
        let rs = rows_stats(&self.rows);
        let stats = Stats {
            child_height: rs.child_height,
            expanded_nodes: an.saturating_add(rs.expanded_nodes),
            expanded_bytes: ab.saturating_add(rs.expanded_bytes),
        };
        let heap = size_of::<SharedInner<Self>>()
            .saturating_add(attr_heap_bytes(&self.attr))
            .saturating_add(self.rows.capacity().saturating_mul(size_of::<SRow>()));
        (stats, heap)
    }
}

/// Reference-counted copy-on-write table head or table foot.
pub(crate) type STableSection = Shared<STableSectionData>;

impl STableSection {
    pub(crate) fn from_ast(lua: &Lua, attr: &Attr, rows: &[Row]) -> Peek<Self> {
        Self::new_lua(
            lua,
            STableSectionData {
                attr: attr.clone(),
                rows: rows_from_ast(lua, rows)?,
            },
        )
    }

    pub(crate) fn to_head(&self) -> TableHead {
        TableHead {
            attr: self.data().attr.clone(),
            rows: rows_to_ast(&self.data().rows),
        }
    }

    pub(crate) fn to_foot(&self) -> TableFoot {
        TableFoot {
            attr: self.data().attr.clone(),
            rows: rows_to_ast(&self.data().rows),
        }
    }
}

/// Shared `TableBody`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct STableBodyData {
    pub(crate) attr: Attr,
    pub(crate) row_head_columns: i64,
    pub(crate) head: Vec<SRow>,
    pub(crate) body: Vec<SRow>,
}

/// Reference-counted copy-on-write table body.
pub(crate) type STableBody = Shared<STableBodyData>;

impl Measure for STableBodyData {
    fn measure(&self) -> (Stats, usize) {
        let (an, ab) = attr_counts(&self.attr);
        let hs = rows_stats(&self.head);
        let bs = rows_stats(&self.body);
        let stats = Stats {
            child_height: hs.child_height.max(bs.child_height),
            expanded_nodes: an
                .saturating_add(hs.expanded_nodes)
                .saturating_add(bs.expanded_nodes),
            expanded_bytes: ab
                .saturating_add(hs.expanded_bytes)
                .saturating_add(bs.expanded_bytes),
        };
        let heap = size_of::<SharedInner<Self>>()
            .saturating_add(attr_heap_bytes(&self.attr))
            .saturating_add(self.head.capacity().saturating_mul(size_of::<SRow>()))
            .saturating_add(self.body.capacity().saturating_mul(size_of::<SRow>()));
        (stats, heap)
    }
}

impl STableBody {
    pub(crate) fn from_ast(lua: &Lua, body: &TableBody) -> Peek<Self> {
        Self::new_lua(
            lua,
            STableBodyData {
                attr: body.attr.clone(),
                row_head_columns: body.row_head_columns,
                head: rows_from_ast(lua, &body.head)?,
                body: rows_from_ast(lua, &body.body)?,
            },
        )
    }

    pub(crate) fn to_ast(&self) -> TableBody {
        TableBody {
            attr: self.data().attr.clone(),
            row_head_columns: self.data().row_head_columns,
            head: rows_to_ast(&self.data().head),
            body: rows_to_ast(&self.data().body),
        }
    }
}
