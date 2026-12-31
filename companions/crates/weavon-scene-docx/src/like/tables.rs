//! Finds the look of the tables and of the lists of a reference document.

use std::collections::BTreeMap;

use super::roles::{Roles, common, named_style};
use super::usage::{CellUse, ParagraphUse, TableUse, Usage};
use crate::model::{
    CellProps, ListDef, NumberFormat, ParaProps, PartLook, Role, RunProps, Style, StyleId,
    StyleKind, StyleSheet, TablePart, TableProps, TableStyle, majority,
};
use crate::units::ListLevel;

impl Roles<'_> {
    /// Finds the style of the tables and of their text. Returns the style of the
    /// text in a header row, when it is not that of the other rows.
    pub(super) fn find_tables(&mut self, tables: &[TableUse]) -> Option<StyleId> {
        let looks = tables
            .iter()
            .map(|table| ((&table.style, &table.props), rows(table)));
        let look = most_common(looks)?;
        let tables = tables
            .iter()
            .filter(|table| (&table.style, &table.props) == look);
        let tables: Vec<&TableUse> = tables.collect();
        let own = look.0.clone();
        let default = StyleKind::Table(Box::default());
        let base = own.or_else(|| {
            self.sheet
                .default_style(&default)
                .map(|style| style.id.clone())
        });

        let body = |parity: usize| {
            let rows = tables.iter().flat_map(move |table| {
                let rows = table.rows.iter().skip(1);
                rows.enumerate().filter(move |(at, _)| at % 2 == parity)
            });
            rows.flat_map(|(_, row)| row)
        };
        let first = || tables.iter().filter(|table| table.rows.len() > 1);
        let first = || first().filter_map(|table| table.rows.first()).flatten();
        let (head, odd, even) = (cells(first()), cells(body(0)), cells(body(1)));
        let text: Vec<&ParagraphUse> = body(0)
            .chain(body(1))
            .flat_map(|cell| &cell.paragraphs)
            .collect();
        self.fold(Role::TableText, &with_text(text));
        let heading: Vec<_> = with_text(first().flat_map(|cell| &cell.paragraphs).collect());

        let has_header = tables.iter().any(|table| table.has_header)
            || head != odd
            || common(Role::Caption, &heading).1.bold == Some(true);
        let is_plain = *look.1 == TableProps::default()
            && [&head, &odd, &even]
                .iter()
                .all(|cell| **cell == CellProps::default());
        let table = if is_plain {
            base
        } else {
            let mut style = named_style(&self.sheet, "Table");
            let mut parts = BTreeMap::new();
            let part = |cell: &CellProps| PartLook {
                cell: cell.clone(),
                ..PartLook::default()
            };
            if head != odd {
                parts.insert(TablePart::FirstRow, part(&head));
            }
            if even != odd && body(1).next().is_some() {
                parts.insert(TablePart::OddRows, part(&odd));
                parts.insert(TablePart::EvenRows, part(&even));
            }
            let is_banded = parts.contains_key(&TablePart::OddRows);
            style.kind = StyleKind::Table(Box::new(TableStyle {
                table: look.1.clone(),
                cell: if is_banded { CellProps::default() } else { odd },
                parts,
            }));
            style.based_on = base;
            let id = style.id.clone();
            self.sheet.styles.push(style);
            Some(id)
        };
        self.sheet.table = table;
        if has_header {
            self.table_heading(&heading)
        } else {
            None
        }
    }

    /// The style of the text in a header row. Its values are those that the table
    /// style and the style of the other cells do not give together.
    fn table_heading(&mut self, uses: &[&ParagraphUse]) -> Option<StyleId> {
        let first = uses.first()?;
        let (para, run) = common(Role::Caption, uses);
        let sheet = &self.sheet;
        let table = sheet.table.as_ref().and_then(|id| sheet.get(id));
        let look = |style: Option<&Style>| {
            let (mut para, mut run) = first_row(sheet, table);
            for style in style.map(|style| sheet.chain(style)).unwrap_or_default() {
                para.over(&style.para);
                run.over(&style.run);
            }
            (para, run)
        };
        let (mut own_para, mut own_run) = look(sheet.get(&first.style));
        own_para.over(&para);
        own_run.over(&run);
        let base = sheet.role(Role::TableText).or(sheet.role(Role::Body));
        let (base_para, base_run) = look(base);
        let para = own_para.difference(&base_para, &ParaProps::built_in());
        let run = own_run.difference(&base_run, &RunProps::built_in());
        if para.is_empty() && run.is_empty() {
            return None;
        }
        let mut style = named_style(sheet, TABLE_HEADING);
        style.based_on = base.map(|style| style.id.clone());
        style.para = para;
        style.run = run;
        let id = style.id.clone();
        self.sheet.styles.push(style);
        Some(id)
    }

    /// The lists with the most items: one with bullets and one with numbers.
    pub(super) fn find_lists(&self, usage: &Usage) -> [Option<ListDef>; 2] {
        let cells = usage.tables.iter().flat_map(|table| &table.rows).flatten();
        let paragraphs = cells
            .flat_map(|cell| &cell.paragraphs)
            .chain(&usage.paragraphs);
        let headings: Vec<&StyleId> = self
            .sheet
            .roles
            .iter()
            .filter(|(role, _)| matches!(role, Role::Heading(_)))
            .map(|(_, style)| style)
            .collect();
        let mut items: BTreeMap<(u32, ListLevel), Vec<&ParagraphUse>> = BTreeMap::new();
        for paragraph in paragraphs.filter(|paragraph| !headings.contains(&&paragraph.style)) {
            let style = || match self.sheet.get(&paragraph.style)?.kind {
                StyleKind::Paragraph { list } => list,
                _ => None,
            };
            if let Some(item) = paragraph.list.or_else(style)
                && let Some(def) = self.lists.def(item.list)
            {
                items.entry((def, item.level)).or_default().push(paragraph);
            }
        }
        [true, false].map(|bullets| {
            let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
            for ((def, level), uses) in &items {
                let level = usize::from(level.get());
                let format = self
                    .lists
                    .defs
                    .get(*def as usize)?
                    .levels
                    .get(level)?
                    .format;
                if (format == NumberFormat::Bullet) == bullets {
                    *counts.entry(*def).or_default() += uses.len();
                }
            }
            let (def, _) = counts.into_iter().max_by_key(|(_, count)| *count)?;
            let mut list = self.lists.defs.get(def as usize)?.clone();
            for (at, level) in ListLevel::all().zip(&mut list.levels) {
                // Items that a person moved with the ruler have their own indent.
                let uses = items.get(&(def, at)).map_or(&[][..], Vec::as_slice);
                let votes: Vec<_> = uses
                    .iter()
                    .map(|paragraph| (paragraph.props.clone(), paragraph.weight.max(1)))
                    .collect();
                let common = ParaProps::majority(&votes);
                level.para.over(&ParaProps {
                    indent_start: common.indent_start,
                    indent_end: common.indent_end,
                    indent_first: common.indent_first,
                    ..ParaProps::default()
                });
            }
            Some(list)
        })
    }
}

/// The name of the style for the text in a header row.
pub(super) const TABLE_HEADING: &str = "Table Heading";

/// The format that a table gives the text in its header row.
fn first_row(sheet: &StyleSheet, table: Option<&Style>) -> (ParaProps, RunProps) {
    let mut para = sheet.defaults.para.clone();
    let mut run = sheet.defaults.run.clone();
    let chain = table.map(|table| sheet.chain(table)).unwrap_or_default();
    for style in &chain {
        para.over(&style.para);
        run.over(&style.run);
    }
    for style in &chain {
        if let StyleKind::Table(table) = &style.kind
            && let Some(part) = table.parts.get(&TablePart::FirstRow)
        {
            para.over(&part.para);
            run.over(&part.run);
        }
    }
    (para, run)
}

fn rows(table: &TableUse) -> u64 {
    u64::try_from(table.rows.len()).unwrap_or(u64::MAX)
}

fn with_text(uses: Vec<&ParagraphUse>) -> Vec<&ParagraphUse> {
    uses.into_iter()
        .filter(|paragraph| paragraph.weight > 0)
        .collect()
}

/// The value with the most weight.
fn most_common<T: PartialEq + Copy>(values: impl Iterator<Item = (T, u64)>) -> Option<T> {
    let mut sums: Vec<(T, u64)> = Vec::new();
    for (value, weight) in values {
        match sums.iter_mut().find(|(other, _)| *other == value) {
            Some((_, sum)) => *sum += weight,
            None => sums.push((value, weight)),
        }
    }
    let most = sums.into_iter().rev().max_by_key(|(_, sum)| *sum);
    most.map(|(value, _)| value)
}

/// The values that more than half of some cells have.
fn cells<'a>(cells: impl Iterator<Item = &'a CellUse> + Clone) -> CellProps {
    CellProps {
        borders: majority(cells.clone().map(|cell| (Some(&cell.props.borders), 1)))
            .unwrap_or_default(),
        shading: majority(cells.clone().map(|cell| (cell.props.shading.as_ref(), 1))),
        margins: majority(cells.clone().map(|cell| (cell.props.margins.as_ref(), 1))),
        vertical_align: majority(cells.map(|cell| (cell.props.vertical_align.as_ref(), 1))),
    }
}
