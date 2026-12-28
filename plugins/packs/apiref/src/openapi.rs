use std::collections::{BTreeMap, BTreeSet};

use weavon_ast::Inline;
use weavon_plugin_kit::doc::{concat, push_words, words};
use weavon_plugin_kit::json::JsonValue;
use weavon_plugin_kit::work::{can_find_name, push};
use weavon_plugin_sdk::{Failure, Output};

use crate::page::{
    Cell, Page, anchor, cell, code, code_cell, extend_facts, flag_cell, push_fact, text_cell,
};
use crate::schema::{
    NameSet, Schemas, entries, entries_without_extensions, flag, items, push_values, shown, text,
};
use crate::{Rows, info};

const METHODS: [&str; 9] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace", "query",
];

const MAX_CALLBACK_DEPTH: usize = 3;

#[derive(Clone, Copy)]
struct Operation<'t> {
    method: &'t str,
    path: &'t str,
    /// The path item, which has the parameters of all its operations.
    item: JsonValue<'t>,
    value: JsonValue<'t>,
}

#[derive(Clone, Copy)]
struct Place {
    level: i64,
    callback_depth: usize,
}

pub(crate) fn is_supported(root: JsonValue<'_>) -> bool {
    root.lookup("openapi")
        .is_some_and(|version| shown(version).starts_with("3."))
}

pub(crate) fn write(root: JsonValue<'_>, output: &mut Output) -> Result<(), Failure> {
    let mut page = info::start(root, ("openapi", "OpenAPI"), output)?;
    let writer = Writer {
        root,
        schemas: Schemas::new(root),
    };
    if root.lookup("servers").is_some_and(|s| !s.is_empty()) {
        page.section(1, "Servers")?;
        write_servers(&mut page, root)?;
    }
    info::write_security_schemes(&mut page, &writer.schemas, root)?;
    writer.write_operations(&mut page)?;
    writer.write_webhooks(&mut page)?;
    writer.schemas.write_all(&mut page)?;
    page.finish()
}

fn write_servers(page: &mut Page<'_>, value: JsonValue<'_>) -> Result<(), Failure> {
    let mut rows = Rows::default();
    for server in items(value, "servers") {
        let mut facts = Vec::new();
        for (name, variable) in entries(server, "variables") {
            push_fact(&mut facts, "Variable", name);
            let default = variable.lookup("default").map(shown).unwrap_or_default();
            push_fact(&mut facts, "Default", &default);
            push_values(&mut facts, "One of", variable);
            extend_facts(&mut facts, words(text(variable, "description")));
        }
        let row = [
            code_cell(text(server, "url")),
            page.description(text(server, "description"), facts)?,
        ];
        push(&mut rows, row)?;
    }
    page.table(["URL", "Description"], rows)
}

fn operations<'t>(path: &'t str, item: JsonValue<'t>) -> impl Iterator<Item = Operation<'t>> {
    let standard = item
        .entries()
        .filter(|(method, _)| METHODS.contains(method));
    let additional = entries(item, "additionalOperations");
    standard
        .chain(additional)
        .map(move |(method, value)| Operation {
            method,
            path,
            item,
            value,
        })
}

fn media_language(media: &str) -> &'static str {
    if media.contains("json") {
        "json"
    } else if media.contains("xml") {
        "xml"
    } else {
        "text"
    }
}

fn write_example(
    page: &mut Page<'_>,
    owner: &str,
    media: &str,
    name: &str,
    value: JsonValue<'_>,
) -> Result<(), Failure> {
    let mut title = words("Example");
    if !name.is_empty() {
        title.extend([Inline::Space, code(name)]);
    }
    push_words(&mut title, " of the ");
    push_words(&mut title, owner);
    title.extend([Inline::Space, code(media)]);
    push_words(&mut title, ".");
    page.para(title)?;
    match value.is_string().then(|| value.as_str()).flatten() {
        Some(example) => page.code_block(media_language(media), example),
        None => page.code_block("json", &value.to_json(2)),
    }
}

struct Writer<'t> {
    root: JsonValue<'t>,
    schemas: Schemas<'t>,
}

impl<'t> Writer<'t> {
    fn write_operations(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        let mut by_tag: BTreeMap<Option<&str>, Vec<Operation<'t>>> = BTreeMap::new();
        let mut names = Vec::new();
        for (path, item) in entries_without_extensions(self.root, "paths") {
            let item = self.schemas.resolve(item);
            for operation in operations(path, item) {
                page.take_item()?;
                let tag = items(operation.value, "tags").find_map(|tag| tag.as_str());
                if !can_find_name(tag.map_or(0, str::len)) {
                    return Err(Failure::Limit);
                }
                let group = by_tag.entry(tag).or_default();
                if group.is_empty() {
                    names.extend(tag);
                }
                push(group, operation)?;
            }
        }
        if by_tag.is_empty() {
            return Ok(());
        }
        page.section(1, "Operations")?;
        let tags = items(self.root, "tags").map(|tag| (text(tag, "name"), Some(tag)));
        let mut tags: Vec<_> = tags
            .filter(|(name, _)| can_find_name(name.len()) && by_tag.contains_key(&Some(*name)))
            .collect();
        let known = NameSet::new(tags.iter().map(|(name, _)| *name));
        names.retain(|name| !known.contains(name));
        tags.extend(names.into_iter().map(|name| (name, None)));
        let place = |level| Place {
            level,
            callback_depth: 0,
        };
        for &(name, tag) in &tags {
            page.heading(2, &anchor("tag", name), words(name))?;
            if let Some(tag) = tag {
                page.describe(text(tag, "description"), 2)?;
                page.para(info::external_docs(tag))?;
            }
            let operations = can_find_name(name.len()).then(|| by_tag.get(&Some(name)));
            for operation in operations.into_iter().flatten().flatten() {
                self.write_operation(page, operation, place(3))?;
            }
        }
        let is_grouped = !tags.is_empty();
        let untagged = by_tag.get(&None);
        if is_grouped && untagged.is_some() {
            page.section(2, "Other operations")?;
        }
        for operation in untagged.into_iter().flatten() {
            self.write_operation(page, operation, place(if is_grouped { 3 } else { 2 }))?;
        }
        Ok(())
    }

    fn write_webhooks(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        for (index, (name, item)) in entries(self.root, "webhooks").enumerate() {
            if index == 0 {
                page.section(1, "Webhooks")?;
            }
            for operation in operations(name, self.schemas.resolve(item)) {
                let place = Place {
                    level: 2,
                    callback_depth: 0,
                };
                self.write_operation(page, &operation, place)?;
            }
        }
        Ok(())
    }

    fn write_operation(
        &self,
        page: &mut Page<'_>,
        operation: &Operation<'t>,
        place: Place,
    ) -> Result<(), Failure> {
        let Operation { item, value, .. } = *operation;
        let level = place.level;
        let request = concat(&[&operation.method.to_uppercase(), " ", operation.path]);
        let name = text(value, "operationId");
        let id = anchor("operation", if name.is_empty() { &request } else { name });
        let summary = [text(value, "summary"), text(item, "summary")]
            .into_iter()
            .find(|summary| !summary.is_empty());
        if let Some(summary) = summary {
            page.heading(level, &id, words(summary))?;
            page.para(vec![code(&request)])?;
        } else {
            page.heading(level, &id, vec![code(&request)])?;
        }
        if flag(value, "deprecated") {
            page.para(vec![Inline::Strong(words("Deprecated."))])?;
        }
        page.describe(text(item, "description"), level)?;
        page.describe(text(value, "description"), level)?;
        page.para(info::external_docs(value))?;
        page.para(self.authorization(value))?;
        for owner in [item, value] {
            write_servers(page, owner)?;
        }
        self.write_parameters(page, operation, level + 1)?;
        if let Some(body) = value.lookup("requestBody") {
            let body = self.schemas.resolve(body);
            page.section(level + 1, "Request body")?;
            let is_required = flag(body, "required");
            page.describe(text(body, "description"), level + 1)?;
            page.para(words(if is_required { "Required." } else { "" }))?;
            let mut rows = Rows::default();
            for (media, content) in entries(body, "content") {
                push(&mut rows, [code_cell(media), self.schema_cell(content)])?;
            }
            page.table(["Content type", "Schema"], rows)?;
            self.write_content(page, "request", body)?;
        }
        self.write_responses(page, value, level + 1)?;
        self.write_callbacks(page, value, place)
    }

    fn schema_cell(&self, content: JsonValue<'t>) -> Cell {
        let schema = content
            .lookup("schema")
            .or_else(|| content.lookup("itemSchema"));
        cell(
            schema
                .map(|schema| self.schemas.type_of(schema))
                .unwrap_or_default(),
        )
    }

    fn write_content(
        &self,
        page: &mut Page<'_>,
        owner: &str,
        value: JsonValue<'t>,
    ) -> Result<(), Failure> {
        for (media, content) in entries(value, "content") {
            let schema = content.lookup("schema");
            let rows = match schema {
                Some(schema) => self.schemas.field_rows(page, schema)?,
                None => Rows::default(),
            };
            if !rows.is_empty() {
                let mut title = words("Fields of the");
                push_words(&mut title, " ");
                push_words(&mut title, owner);
                title.extend([Inline::Space, code(media)]);
                push_words(&mut title, ".");
                page.para(title)?;
                page.table(crate::schema::FIELD_HEAD, rows)?;
            }
            if let Some(example) = content.lookup("example") {
                write_example(page, owner, media, "", example)?;
            }
            for (name, example) in entries(content, "examples") {
                if let Some(example) = self.schemas.resolve(example).lookup("value") {
                    write_example(page, owner, media, name, example)?;
                }
            }
        }
        Ok(())
    }

    fn write_parameters(
        &self,
        page: &mut Page<'_>,
        operation: &Operation<'t>,
        level: i64,
    ) -> Result<(), Failure> {
        let resolved = |value| items(value, "parameters").map(|p| self.schemas.resolve(p));
        let own = || resolved(operation.value);
        let key = |parameter| (text(parameter, "name"), text(parameter, "in"));
        let can_find = |(name, place): &(&str, &str)| can_find_name(name.len() + place.len());
        let mut own_keys = BTreeSet::new();
        own_keys.extend(own().map(key).take_while(can_find));
        let shared = resolved(operation.item).filter(|one| {
            let key = key(*one);
            can_find(&key) && !own_keys.contains(&key)
        });
        let mut rows = Rows::default();
        for parameter in shared.chain(own()) {
            let schema = parameter.lookup("schema").or_else(|| {
                let content = entries(parameter, "content").next();
                content.and_then(|(_, content)| content.lookup("schema"))
            });
            let mut facts = Vec::new();
            if flag(parameter, "deprecated") {
                push_fact(&mut facts, "Deprecated", "");
            }
            if let Some(schema) = schema {
                extend_facts(&mut facts, self.schemas.facts(schema));
            }
            if let Some(example) = parameter.lookup("example") {
                push_fact(&mut facts, "Example", &shown(example));
            }
            let (name, location) = key(parameter);
            let description = page.description(text(parameter, "description"), facts)?;
            let row = [
                code_cell(name),
                text_cell(location),
                cell(
                    schema
                        .map(|schema| self.schemas.type_of(schema))
                        .unwrap_or_default(),
                ),
                flag_cell(flag(parameter, "required")),
                description,
            ];
            push(&mut rows, row)?;
        }
        if rows.is_empty() {
            return Ok(());
        }
        page.section(level, "Parameters")?;
        page.table(["Name", "In", "Type", "Required", "Description"], rows)
    }

    fn write_responses(
        &self,
        page: &mut Page<'_>,
        value: JsonValue<'t>,
        level: i64,
    ) -> Result<(), Failure> {
        let mut rows = Rows::default();
        let mut headers = Rows::default();
        for (status, response) in entries_without_extensions(value, "responses") {
            let response = self.schemas.resolve(response);
            let description = page.description(text(response, "description"), Vec::new())?;
            let mut row = [code_cell(status), description, Vec::new(), Vec::new()];
            let mut has_content = false;
            for (media, content) in entries(response, "content") {
                if has_content {
                    push(&mut rows, std::mem::take(&mut row))?;
                }
                has_content = true;
                row[2] = code_cell(media);
                row[3] = self.schema_cell(content);
            }
            push(&mut rows, row)?;
            for (name, header) in entries(response, "headers") {
                let header = self.schemas.resolve(header);
                let schema = header.lookup("schema");
                let facts = schema.map(|s| self.schemas.facts(s)).unwrap_or_default();
                let description = page.description(text(header, "description"), facts)?;
                let row = [
                    code_cell(name),
                    code_cell(status),
                    cell(schema.map(|s| self.schemas.type_of(s)).unwrap_or_default()),
                    description,
                ];
                push(&mut headers, row)?;
            }
        }
        if rows.is_empty() {
            return Ok(());
        }
        page.section(level, "Responses")?;
        page.table(["Status", "Description", "Content type", "Schema"], rows)?;
        page.table(["Header", "Status", "Type", "Description"], headers)?;
        for (status, response) in entries_without_extensions(value, "responses") {
            let owner = concat(&[status, " response"]);
            self.write_content(page, &owner, self.schemas.resolve(response))?;
        }
        Ok(())
    }

    fn write_callbacks(
        &self,
        page: &mut Page<'_>,
        value: JsonValue<'t>,
        place: Place,
    ) -> Result<(), Failure> {
        if place.callback_depth == MAX_CALLBACK_DEPTH {
            return Ok(());
        }
        let place = Place {
            level: (place.level + 1).min(5),
            callback_depth: place.callback_depth + 1,
        };
        for (name, callback) in entries(value, "callbacks") {
            let mut title = words("Callback");
            title.extend([Inline::Space, code(name)]);
            page.para(title)?;
            for (path, item) in self.schemas.resolve(callback).entries() {
                for operation in operations(path, self.schemas.resolve(item)) {
                    self.write_operation(page, &operation, place)?;
                }
            }
        }
        Ok(())
    }

    fn authorization(&self, value: JsonValue<'t>) -> Vec<Inline> {
        let shared = || self.root.lookup("security").filter(|list| !list.is_empty());
        let security = value.lookup("security").or_else(shared);
        security.map_or_else(Vec::new, info::authorization)
    }
}
