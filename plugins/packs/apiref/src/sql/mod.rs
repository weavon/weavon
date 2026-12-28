mod parse;

use std::collections::BTreeMap;

use weavon_ast::Inline;
use weavon_plugin_kit::doc::{copy, push_words, words};
use weavon_plugin_kit::text::is_same_name;
use weavon_plugin_kit::work::{Kept, can_hold, push};
use weavon_plugin_sdk::{Failure, Output, fueled, proceed};

use crate::Rows;
use crate::page::{
    Cell, Page, anchor, cell, code, code_cell, extend, extend_facts, flag_cell, join, link,
    push_fact, text_cell,
};

type List<T> = Kept<Vec<T>>;

#[derive(Default)]
struct Reference {
    table: String,
    columns: List<String>,
    actions: List<String>,
}

#[derive(Default)]
struct Column {
    name: String,
    kind: String,
    is_required: bool,
    is_primary: bool,
    is_unique: bool,
    default: String,
    reference: Option<Reference>,
    facts: List<(&'static str, String)>,
    description: String,
}

#[derive(Default)]
struct Constraint {
    name: String,
    kind: &'static str,
    columns: List<String>,
    reference: Option<Reference>,
    details: String,
}

#[derive(Default)]
struct Index {
    name: String,
    is_unique: bool,
    columns: List<String>,
    details: String,
    description: String,
}

#[derive(Default)]
struct Table {
    name: String,
    description: String,
    columns: List<Column>,
    constraints: List<Constraint>,
    indexes: List<Index>,
    definition: String,
}

struct View {
    name: String,
    description: String,
    columns: List<String>,
    query: String,
    indexes: List<Index>,
}

enum TypeBody {
    Enum(List<String>),
    Fields(List<Column>),
    Other(String),
}

struct Type {
    name: String,
    description: String,
    body: TypeBody,
}

/// The key of `name` in [`Names`]. The caller makes it and compares it with other names.
fn lower_case(name: &str) -> String {
    const UNITS_PER_BYTE: u64 = 400;
    /// A letter can become a longer one, and a text doubles its memory when it is full.
    const MEMORY_PER_BYTE: usize = 3;
    let len = name.len();
    if proceed(len as u64 * UNITS_PER_BYTE) && can_hold(len * MEMORY_PER_BYTE) {
        name.to_lowercase()
    } else {
        String::new()
    }
}

#[derive(Default)]
struct Names(Kept<BTreeMap<String, usize>>);

impl Names {
    fn insert(&mut self, name: &str, at: usize) {
        let name = lower_case(name);
        if let Some((_, last)) = name.rsplit_once('.') {
            self.0.entry(copy(last)).or_insert(at);
        }
        self.0.insert(name, at);
    }

    fn find(&self, name: &str) -> Option<usize> {
        let name = lower_case(name);
        let last = || name.rsplit_once('.').and_then(|(_, last)| self.0.get(last));
        self.0.get(&name).or_else(last).copied()
    }
}

#[derive(Default)]
struct Script {
    tables: List<Table>,
    table_names: Names,
    views: List<View>,
    types: List<Type>,
    other_indexes: List<(String, Index)>,
}

impl Script {
    fn add_table(&mut self, table: Table) -> Result<(), Failure> {
        self.table_names.insert(&table.name, self.tables.len());
        push(&mut self.tables, table)
    }

    fn find_table(&self, name: &str) -> Option<usize> {
        self.table_names.find(name)
    }

    fn find_view(&mut self, name: &str) -> Option<&mut View> {
        fueled(self.views.iter_mut()).find(|view| is_same_name(&view.name, name))
    }

    fn add_index(&mut self, owner: String, index: Index) -> Result<(), Failure> {
        let table = self.find_table(&owner);
        if let Some(table) = table.and_then(|at| self.tables.get_mut(at)) {
            push(&mut table.indexes, index)
        } else if let Some(view) = self.find_view(&owner) {
            push(&mut view.indexes, index)
        } else {
            push(&mut self.other_indexes, (owner, index))
        }
    }

    fn describe(&mut self, object: &str, name: &str, text: String) {
        match object {
            "TABLE" => {
                let table = self.find_table(name);
                if let Some(table) = table.and_then(|at| self.tables.get_mut(at)) {
                    table.description = text;
                }
            }
            "COLUMN" => {
                let Some((owner, column)) = name.rsplit_once('.') else {
                    return;
                };
                let table = self.find_table(owner);
                let Some(table) = table.and_then(|at| self.tables.get_mut(at)) else {
                    return;
                };
                let mut columns = fueled(table.columns.iter_mut());
                if let Some(column) = columns.find(|known| is_same_name(&known.name, column)) {
                    column.description = text;
                }
            }
            "VIEW" => {
                if let Some(view) = self.find_view(name) {
                    view.description = text;
                }
            }
            _ => {
                let mut types = fueled(self.types.iter_mut());
                if let Some(known) = types.find(|known| is_same_name(&known.name, name)) {
                    known.description = text;
                }
            }
        }
    }
}

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let script = Kept::new(parse::script(text)?);
    let mut page = Page::start(output, Kept::default())?;
    script.write(&mut page)?;
    page.finish()
}

fn codes(names: &[String]) -> Vec<Inline> {
    join(names.iter().map(|name| vec![code(name)]), ", ")
}

const INDEX_HEAD: [&str; 5] = ["Index", "Columns", "Unique", "Details", "Description"];

fn index_row(page: &mut Page<'_>, index: &Index) -> Result<[Cell; 5], Failure> {
    let description = page.description(&index.description, Vec::new())?;
    Ok([
        code_cell(&index.name),
        cell(codes(&index.columns)),
        flag_cell(index.is_unique),
        code_cell(&index.details),
        description,
    ])
}

fn write_indexes(page: &mut Page<'_>, indexes: &[Index]) -> Result<(), Failure> {
    let mut rows = Rows::default();
    for index in indexes {
        push(&mut rows, index_row(page, index)?)?;
    }
    page.table(INDEX_HEAD, rows)
}

impl Script {
    fn write(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        for (at, table) in self.tables.iter().enumerate() {
            if at == 0 {
                page.section(1, "Tables")?;
            }
            page.heading(2, &anchor("table", &table.name), words(&table.name))?;
            page.describe(&table.description, 2)?;
            self.write_columns(page, "Column", &table.columns)?;
            self.write_constraints(page, &table.constraints)?;
            write_indexes(page, &table.indexes)?;
            if !table.definition.is_empty() {
                page.code_block("sql", &table.definition)?;
            }
        }
        for (at, view) in self.views.iter().enumerate() {
            if at == 0 {
                page.section(1, "Views")?;
            }
            page.heading(2, &anchor("view", &view.name), words(&view.name))?;
            page.describe(&view.description, 2)?;
            if !view.columns.is_empty() {
                page.facts(vec![("Columns", codes(&view.columns))])?;
            }
            page.code_block("sql", &view.query)?;
            write_indexes(page, &view.indexes)?;
        }
        self.write_types(page)?;
        for (at, (owner, index)) in self.other_indexes.iter().enumerate() {
            if at == 0 {
                page.section(1, "Indexes")?;
            }
            let row = index_row(page, index)?;
            page.heading(2, "", words(owner))?;
            page.table(INDEX_HEAD, Rows::new(vec![row]))?;
        }
        Ok(())
    }

    fn write_types(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        for (at, known) in self.types.iter().enumerate() {
            if at == 0 {
                page.section(1, "Types")?;
            }
            page.heading(2, &anchor("type", &known.name), words(&known.name))?;
            page.describe(&known.description, 2)?;
            match &known.body {
                TypeBody::Enum(values) => page.facts(vec![("Values", codes(values))])?,
                TypeBody::Fields(fields) => self.write_columns(page, "Field", fields)?,
                TypeBody::Other(definition) => page.code_block("sql", definition)?,
            }
        }
        Ok(())
    }

    fn reference(&self, reference: &Reference) -> Vec<Inline> {
        let table = self
            .find_table(&reference.table)
            .and_then(|at| self.tables.get(at));
        let mut fact = words("References");
        fact.push(Inline::Space);
        fact.push(match table {
            Some(table) => link(&reference.table, &anchor("table", &table.name)),
            None => code(&reference.table),
        });
        if !reference.columns.is_empty() {
            push_words(&mut fact, " (");
            extend(&mut fact, codes(&reference.columns));
            push_words(&mut fact, ")");
        }
        for action in fueled(reference.actions.iter()) {
            push_words(&mut fact, ", ");
            push_words(&mut fact, action);
        }
        push_words(&mut fact, ".");
        fact
    }

    fn write_columns(
        &self,
        page: &mut Page<'_>,
        first: &str,
        columns: &[Column],
    ) -> Result<(), Failure> {
        let mut rows = Rows::default();
        for column in columns {
            let mut facts = Vec::new();
            if let Some(reference) = &column.reference {
                extend_facts(&mut facts, self.reference(reference));
            }
            for (name, value) in fueled(column.facts.iter()) {
                push_fact(&mut facts, name, value);
            }
            let key = match (column.is_primary, column.is_unique) {
                (true, _) => "primary",
                (false, true) => "unique",
                (false, false) => "",
            };
            let row = [
                code_cell(&column.name),
                code_cell(&column.kind),
                flag_cell(column.is_required || column.is_primary),
                text_cell(key),
                code_cell(&column.default),
                page.description(&column.description, facts)?,
            ];
            push(&mut rows, row)?;
        }
        let head = [first, "Type", "Required", "Key", "Default", "Description"];
        page.table(head, rows)
    }

    fn write_constraints(
        &self,
        page: &mut Page<'_>,
        constraints: &[Constraint],
    ) -> Result<(), Failure> {
        let mut rows = Rows::default();
        for constraint in fueled(constraints) {
            let details = match &constraint.reference {
                Some(reference) => self.reference(reference),
                None if constraint.details.is_empty() => Vec::new(),
                None => vec![code(&constraint.details)],
            };
            let row = [
                text_cell(constraint.kind),
                code_cell(&constraint.name),
                cell(codes(&constraint.columns)),
                cell(details),
            ];
            push(&mut rows, row)?;
        }
        page.table(["Constraint", "Name", "Columns", "Details"], rows)
    }
}
