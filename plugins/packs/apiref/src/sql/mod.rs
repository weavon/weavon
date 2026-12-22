mod parse;

use std::collections::BTreeMap;

use weavon_ast::{Inline, Meta};
use weavon_plugin_kit::doc::{push_words, words};
use weavon_plugin_sdk::{Failure, Output};

use crate::page::{
    Cell, Page, anchor, cell, code, code_cell, extend_facts, flag_cell, join, link, push_fact,
    text_cell,
};

#[derive(Default)]
struct Reference {
    table: String,
    columns: Vec<String>,
    actions: Vec<String>,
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
    facts: Vec<(&'static str, String)>,
    description: String,
}

#[derive(Default)]
struct Constraint {
    name: String,
    kind: &'static str,
    columns: Vec<String>,
    reference: Option<Reference>,
    details: String,
}

#[derive(Default)]
struct Index {
    name: String,
    is_unique: bool,
    columns: Vec<String>,
    details: String,
    description: String,
}

#[derive(Default)]
struct Table {
    name: String,
    description: String,
    columns: Vec<Column>,
    constraints: Vec<Constraint>,
    indexes: Vec<Index>,
    definition: String,
}

struct View {
    name: String,
    description: String,
    columns: Vec<String>,
    query: String,
    indexes: Vec<Index>,
}

enum TypeBody {
    Enum(Vec<String>),
    Fields(Vec<Column>),
    Other(String),
}

struct Type {
    name: String,
    description: String,
    body: TypeBody,
}

#[derive(Default)]
struct Names(BTreeMap<String, usize>);

impl Names {
    fn insert(&mut self, name: &str, at: usize) {
        let name = name.to_lowercase();
        if let Some((_, last)) = name.rsplit_once('.') {
            self.0.entry(last.to_owned()).or_insert(at);
        }
        self.0.insert(name, at);
    }

    fn find(&self, name: &str) -> Option<usize> {
        let name = name.to_lowercase();
        let last = || name.rsplit_once('.').and_then(|(_, last)| self.0.get(last));
        self.0.get(&name).or_else(last).copied()
    }
}

#[derive(Default)]
struct Script {
    tables: Vec<Table>,
    table_names: Names,
    views: Vec<View>,
    types: Vec<Type>,
    other_indexes: Vec<(String, Index)>,
}

fn is_same_name(name: &str, other: &str) -> bool {
    name.eq_ignore_ascii_case(other)
}

impl Script {
    fn add_table(&mut self, table: Table) {
        self.table_names.insert(&table.name, self.tables.len());
        self.tables.push(table);
    }

    fn find_table(&self, name: &str) -> Option<usize> {
        self.table_names.find(name)
    }

    fn add_index(&mut self, owner: &str, index: Index) {
        let table = self.find_table(owner);
        if let Some(table) = table.and_then(|at| self.tables.get_mut(at)) {
            table.indexes.push(index);
        } else if let Some(view) = self.views.iter_mut().find(|v| is_same_name(&v.name, owner)) {
            view.indexes.push(index);
        } else {
            self.other_indexes.push((owner.to_owned(), index));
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
                let columns = table
                    .and_then(|at| self.tables.get_mut(at))
                    .map(|t| &mut t.columns);
                let mut columns = columns.into_iter().flatten();
                if let Some(column) = columns.find(|known| is_same_name(&known.name, column)) {
                    column.description = text;
                }
            }
            "VIEW" => {
                if let Some(view) = self.views.iter_mut().find(|v| is_same_name(&v.name, name)) {
                    view.description = text;
                }
            }
            _ => {
                if let Some(known) = self.types.iter_mut().find(|t| is_same_name(&t.name, name)) {
                    known.description = text;
                }
            }
        }
    }
}

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let script = parse::script(text)?;
    let mut page = Page::start(output, &Meta::default())?;
    script.write(&mut page)?;
    page.finish()
}

fn codes(names: &[String]) -> Vec<Inline> {
    join(names.iter().map(|name| vec![code(name)]), ", ")
}

const INDEX_HEAD: [&str; 5] = ["Index", "Columns", "Unique", "Details", "Description"];

fn index_row(page: &mut Page<'_>, index: &Index) -> Result<[Cell; 5], Failure> {
    Ok([
        code_cell(&index.name),
        cell(codes(&index.columns)),
        flag_cell(index.is_unique),
        code_cell(&index.details),
        page.description(&index.description, Vec::new())?,
    ])
}

fn write_indexes(page: &mut Page<'_>, indexes: &[Index]) -> Result<(), Failure> {
    let mut rows = Vec::new();
    for index in indexes {
        rows.push(index_row(page, index)?);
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
            page.table(INDEX_HEAD, vec![row])?;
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
            fact.append(&mut codes(&reference.columns));
            push_words(&mut fact, ")");
        }
        for action in &reference.actions {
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
        let mut rows = Vec::new();
        for column in columns {
            let mut facts = Vec::new();
            if let Some(reference) = &column.reference {
                extend_facts(&mut facts, self.reference(reference));
            }
            for (name, value) in &column.facts {
                push_fact(&mut facts, name, value);
            }
            let key = match (column.is_primary, column.is_unique) {
                (true, _) => "primary",
                (false, true) => "unique",
                (false, false) => "",
            };
            rows.push([
                code_cell(&column.name),
                code_cell(&column.kind),
                flag_cell(column.is_required || column.is_primary),
                text_cell(key),
                code_cell(&column.default),
                page.description(&column.description, facts)?,
            ]);
        }
        let head = [first, "Type", "Required", "Key", "Default", "Description"];
        page.table(head, rows)
    }

    fn write_constraints(
        &self,
        page: &mut Page<'_>,
        constraints: &[Constraint],
    ) -> Result<(), Failure> {
        let rows = constraints.iter().map(|constraint| {
            let details = match &constraint.reference {
                Some(reference) => self.reference(reference),
                None if constraint.details.is_empty() => Vec::new(),
                None => vec![code(&constraint.details)],
            };
            [
                text_cell(constraint.kind),
                code_cell(&constraint.name),
                cell(codes(&constraint.columns)),
                cell(details),
            ]
        });
        page.table(["Constraint", "Name", "Columns", "Details"], rows.collect())
    }
}
