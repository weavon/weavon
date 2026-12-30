use std::rc::Rc;

use crate::address::{Area, CellPos, MAX_COLS, MAX_ROWS};
use crate::grid::Grid;
use crate::lexer::Corner;
use crate::refusal::CalcRefusal;
use crate::value::ExcelError;

pub(crate) type NodeId = u32;

/// One corner of a reference. A relative part holds the distance from the cell
/// of the formula, so all cells of a shared formula use the same tree.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coord {
    row: i64,
    col: i64,
    row_absolute: bool,
    col_absolute: bool,
}

impl Coord {
    pub(crate) fn new(corner: Corner, base: CellPos) -> Self {
        let offset = |value: u32, absolute: bool, base: u32| {
            i64::from(value) - if absolute { 0 } else { i64::from(base) }
        };
        Self {
            row: offset(corner.pos.row, corner.row_absolute, base.row),
            col: offset(corner.pos.col, corner.col_absolute, base.col),
            row_absolute: corner.row_absolute,
            col_absolute: corner.col_absolute,
        }
    }

    /// Returns the position for a formula in `at`. A reference that leaves the
    /// sheet continues at the opposite edge, as in Excel.
    pub(crate) fn resolve(self, at: CellPos) -> CellPos {
        let place = |value: i64, absolute: bool, at: u32, size: u32| {
            let sum = value + if absolute { 0 } else { i64::from(at) };
            sum.rem_euclid(i64::from(size)) as u32
        };
        CellPos::new(
            place(self.row, self.row_absolute, at.row, MAX_ROWS),
            place(self.col, self.col_absolute, at.col, MAX_COLS),
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum SheetSel {
    /// The sheet of the formula.
    Own,
    Span(u32, u32),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Reference {
    pub(crate) sheet: SheetSel,
    pub(crate) first: Coord,
    pub(crate) last: Coord,
}

impl Reference {
    pub(crate) fn resolve(&self, sheet: u32, at: CellPos) -> Area {
        let (first_sheet, last_sheet) = match self.sheet {
            SheetSel::Own => (sheet, sheet),
            SheetSel::Span(first, last) => (first, last),
        };
        Area {
            last_sheet,
            ..Area::span(first_sheet, self.first.resolve(at), self.last.resolve(at))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unary {
    Plus,
    Minus,
    Percent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binary {
    Range,
    Intersect,
    Union,
    Power,
    Multiply,
    Divide,
    Add,
    Subtract,
    Concat,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

#[derive(Clone, Debug)]
pub(crate) enum Node {
    Number(f64),
    Text(Rc<str>),
    Bool(bool),
    Error(ExcelError),
    /// An argument with no text, as in `IF(A1,,2)`.
    Missing,
    Array(Rc<Grid>),
    Reference(Reference),
    Name(Option<u32>),
    Unary(Unary, NodeId),
    Binary(Binary, NodeId, NodeId),
    /// A function of the registry, and its arguments in [`Ast::arguments`].
    Call {
        function: u16,
        first: u32,
        count: u16,
    },
    /// A part that is valid Excel and that the engine does not evaluate.
    Refused(Rc<CalcRefusal>),
}

impl Node {
    pub(crate) fn is_additive(&self) -> bool {
        matches!(self, Self::Binary(Binary::Add | Binary::Subtract, ..))
    }
}

/// A parsed formula. Children come before their parents in `nodes`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ast {
    pub(crate) nodes: Vec<Node>,
    pub(crate) arguments: Vec<NodeId>,
    pub(crate) root: NodeId,
    /// The formula calls `SUBTOTAL` or `AGGREGATE`, so another one skips its cell.
    pub(crate) subtotal: bool,
    /// The last operation is a sum or a difference outside parentheses. Excel
    /// then rounds a negligible result to 0.
    pub(crate) snaps: bool,
}

impl Ast {
    pub(crate) fn node(&self, id: NodeId) -> &Node {
        self.nodes.get(id as usize).unwrap_or(&Node::Missing)
    }

    pub(crate) fn call_arguments(&self, first: u32, count: u16) -> &[NodeId] {
        let first = first as usize;
        self.arguments
            .get(first..first + usize::from(count))
            .unwrap_or(&[])
    }
}
