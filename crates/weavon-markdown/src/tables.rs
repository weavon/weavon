//! Cold table parsers (simple, multiline, grid) + re-exports from
//! `weavon-markdown-core`.

mod closers;
mod dashed;
mod grid;
mod pipes_slow;
#[cfg(test)]
mod tests;

use dashed::{char_width, multiline_table, simple_table};
use grid::grid_table;

pub(crate) use pipes_slow::{join_pipe_pi, split_pipes_slow};
pub(crate) use weavon_markdown_core::tables::*;

#[cfg(test)]
pub(crate) fn split_pipes<P: CellParser>(
    line: &str,
    extensions: weavon_core::Extensions,
    parser: &mut P,
    out: &mut SmallBuf<(usize, usize)>,
) -> bool {
    pipes_slow::split_pipes_slow(line, extensions, parser, out)
}

use crate::block::{Ln, Parser, SPACE};
use std::collections::BTreeSet;
use weavon_ast::{Alignment, Attr, Block, Cell, ColSpec, ColWidth, Inline, Row};
#[cfg(test)]
use weavon_core::{Extension, Extensions};

/// Cold hook dispatched from `weavon_markdown_core::tables::parse_table_with`.
pub(crate) fn try_cold_table(
    form: ColdTableForm,
    body: &[Ln],
    options: &TableOptions,
    parser: &mut Parser,
) -> Option<(Parts, usize)> {
    dispatch_cold_table(form, body, options, parser)
}

fn dispatch_cold_table<L: AsRef<str>, P: CellParser>(
    form: ColdTableForm,
    body: &[L],
    options: &TableOptions,
    parser: &mut P,
) -> Option<(Parts, usize)> {
    match form {
        ColdTableForm::Grid => grid_table(body, options, parser),
        ColdTableForm::MultilineHeader => multiline_table(body, options, parser, false),
        ColdTableForm::Simple => simple_table(body, parser),
        ColdTableForm::MultilineHeadless => multiline_table(body, options, parser, true),
    }
}

/// Convenience wrapper for tests that call `parse_table` directly.
#[cfg(test)]
pub(crate) fn parse_table<L: AsRef<str>, P: CellParser>(
    lines: &[L],
    options: &TableOptions,
    parser: &mut P,
) -> Option<(Block, usize)> {
    parse_table_with(lines, options, parser, dispatch_cold_table)
}
