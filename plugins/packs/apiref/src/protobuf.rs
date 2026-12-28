use std::collections::BTreeMap;

use weavon_ast::Inline;
use weavon_plugin_kit::doc::{concat, copy, push_words, words};
use weavon_plugin_kit::work::{Kept, can_find_name, can_hold, push, push_text};
use weavon_plugin_sdk::{Failure, Output, fueled};

use crate::Rows;
use crate::lexer::{Cursor, Kind, Quoted, Syntax, Tokens, closing_quote, join_comments};
use crate::page::{
    Page, anchor, cell, code, code_cell, extend_facts, link, meta, push_fact, text_cell,
};
use crate::schema::NameSet;

const MAX_MESSAGE_DEPTH: usize = 32;

const SYNTAX: Syntax = Syntax {
    line_comments: &["//"],
    block_comments: true,
    is_word: |byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'+'),
    quoted,
};

const HTTP_METHODS: [&str; 5] = ["get", "put", "post", "delete", "patch"];

fn quoted(text: &str, _follows_word: bool) -> Result<Option<Quoted>, Failure> {
    let Some(quote @ (b'"' | b'\'')) = text.bytes().next() else {
        return Ok(None);
    };
    let end = closing_quote(text, 1, quote, true, false)?;
    Ok(Some(Quoted {
        kind: Kind::QuotedText,
        start: 1,
        end,
        len: end + 1,
    }))
}

type Facts = Kept<Vec<Inline>>;

#[derive(Default)]
struct Field {
    name: String,
    number: String,
    key: Option<String>,
    kind: String,
    label: String,
    description: String,
    facts: Facts,
}

struct Definition {
    name: String,
    group: Group,
    description: String,
    facts: Facts,
    fields: Kept<Vec<Field>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Group {
    Message,
    Enum,
    Extension,
}

struct Method {
    name: String,
    request: (bool, String),
    response: (bool, String),
    description: String,
    facts: Facts,
}

struct Service {
    name: String,
    description: String,
    facts: Facts,
    methods: Kept<Vec<Method>>,
}

#[derive(Default)]
struct File {
    syntax: String,
    package: String,
    description: String,
    imports: Kept<Vec<String>>,
    services: Kept<Vec<Service>>,
    definitions: Kept<Vec<Definition>>,
}

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let tokens = Tokens::read(text, &SYNTAX)?;
    let file = Parser {
        cursor: Cursor::new(&tokens),
        file: File::default(),
    }
    .file()?;
    let mut page = Page::start(output, meta(&[("title", &file.package)]))?;
    file.write(&mut page)?;
    page.finish()
}

struct Parser<'s, 't> {
    cursor: Cursor<'s, 't>,
    file: File,
}

fn joined(scope: &str, name: &str) -> String {
    if scope.is_empty() {
        copy(name)
    } else {
        concat(&[scope, ".", name])
    }
}

impl Parser<'_, '_> {
    fn text(&mut self) -> Result<String, Failure> {
        let mut text = String::new();
        while let Some(token) = self
            .cursor
            .peek()
            .filter(|token| token.kind == Kind::QuotedText)
        {
            push_text(&mut text, token.text)?;
            self.cursor.at += 1;
        }
        Ok(text)
    }

    fn statement(&mut self) -> Result<String, Failure> {
        let start = self.cursor.at;
        self.cursor.skip_until(|token| token.is_mark(b';'))?;
        let text = self.cursor.text_from(start);
        self.cursor.expect_mark(b';')?;
        Ok(text)
    }

    fn file(mut self) -> Result<File, Failure> {
        while self.cursor.peek().is_some() {
            if self.cursor.eat_mark(b';') {
                continue;
            }
            let comment = self.cursor.leading_comment();
            match self.cursor.word()? {
                "syntax" | "edition" => {
                    self.cursor.expect_mark(b'=')?;
                    self.file.syntax = self.text()?;
                    self.file.description = comment;
                    self.cursor.expect_mark(b';')?;
                }
                "package" => {
                    self.file.package = copy(self.cursor.word()?);
                    if !comment.is_empty() {
                        self.file.description = comment;
                    }
                    self.cursor.expect_mark(b';')?;
                }
                "import" => {
                    if !self.cursor.eat_word("public") && !self.cursor.eat_word("weak") {
                        self.cursor.eat_word("option");
                    }
                    let import = self.text()?;
                    push(&mut self.file.imports, import)?;
                    self.cursor.expect_mark(b';')?;
                }
                "option" => {
                    self.statement()?;
                }
                "message" => self.message("", comment, 0)?,
                "enum" => self.enumeration("", comment)?,
                "extend" => self.extension("", 0)?,
                "service" => self.service(comment)?,
                "local" | "export" => {}
                _ => return Err(Failure::Malformed),
            }
        }
        Ok(self.file)
    }

    fn message(&mut self, scope: &str, description: String, depth: usize) -> Result<(), Failure> {
        let name = joined(scope, self.cursor.word()?);
        self.body(name, Group::Message, description, depth)
    }

    fn extension(&mut self, scope: &str, depth: usize) -> Result<(), Failure> {
        let description = self.cursor.leading_comment();
        let extended = copy(self.cursor.word()?);
        let mut facts = Vec::new();
        if !scope.is_empty() {
            push_fact(&mut facts, "In the scope of", scope);
        }
        self.body(extended, Group::Extension, description, depth)?;
        if let Some(last) = self.file.definitions.last_mut() {
            extend_facts(&mut last.facts, facts);
        }
        Ok(())
    }

    fn body(
        &mut self,
        name: String,
        group: Group,
        description: String,
        depth: usize,
    ) -> Result<(), Failure> {
        if depth == MAX_MESSAGE_DEPTH {
            return Err(Failure::Limit);
        }
        self.cursor.expect_mark(b'{')?;
        let place = self.file.definitions.len();
        let definition = Definition {
            name: copy(&name),
            group,
            description,
            facts: Facts::default(),
            fields: Kept::default(),
        };
        push(&mut self.file.definitions, definition)?;
        let mut fields = Kept::<Vec<_>>::default();
        let mut facts = Facts::default();
        let mut oneof: Option<&str> = None;
        loop {
            if self.cursor.eat_mark(b';') {
                continue;
            }
            if self.cursor.eat_mark(b'}') {
                if oneof.take().is_some() {
                    continue;
                }
                break;
            }
            let comment = self.cursor.leading_comment();
            let start = self.cursor.at;
            let word = self.cursor.word()?;
            let second = self.cursor.peek_at(1);
            let has_body = second.is_some_and(|token| token.is_mark(b'{'));
            match word {
                "message" if has_body => self.message(&name, comment, depth + 1)?,
                "enum" if has_body => self.enumeration(&name, comment)?,
                "extend" if has_body => self.extension(&name, depth + 1)?,
                "oneof" if has_body && oneof.is_none() => {
                    oneof = Some(self.cursor.word()?);
                    self.cursor.expect_mark(b'{')?;
                }
                "local" | "export" => {}
                "option" => {
                    if self.statement()? == "deprecated = true" {
                        push_fact(&mut facts, "Deprecated", "");
                    }
                }
                "reserved" | "extensions" => {
                    let label = if word == "reserved" {
                        "Reserved"
                    } else {
                        "Extensions"
                    };
                    let ranges = self.statement()?;
                    push_fact(&mut facts, label, &ranges);
                }
                _ => {
                    self.cursor.at = start;
                    let mut field = self.field(&name, comment, depth)?;
                    if let Some(oneof) = oneof {
                        field.label = concat(&["oneof ", oneof]);
                    }
                    push(&mut fields, field)?;
                }
            }
        }
        if let Some(definition) = self.file.definitions.get_mut(place) {
            definition.fields = fields;
            definition.facts = facts;
        }
        Ok(())
    }

    fn field(&mut self, scope: &str, comment: String, depth: usize) -> Result<Field, Failure> {
        let mut field = Field::default();
        let is_next_word = |cursor: &Cursor<'_, '_>| {
            cursor
                .peek_at(1)
                .is_some_and(|token| token.kind == Kind::Word)
        };
        for label in ["optional", "required", "repeated"] {
            if is_next_word(&self.cursor) && self.cursor.eat_word(label) {
                field.label = copy(label);
                break;
            }
        }
        let kind = self.cursor.word()?;
        if kind == "map" && self.cursor.eat_mark(b'<') {
            field.key = Some(copy(self.cursor.word()?));
            self.cursor.expect_mark(b',')?;
            field.kind = copy(self.cursor.word()?);
            self.cursor.expect_mark(b'>')?;
        } else {
            field.kind = copy(kind);
        }
        field.name = copy(self.cursor.word()?);
        self.cursor.expect_mark(b'=')?;
        field.number = copy(self.cursor.word()?);
        field.facts = self.options()?;
        if kind == "group" && self.cursor.is_at_mark(b'{') {
            field.kind = joined(scope, &field.name);
            field.description = copy(&comment);
            self.body(copy(&field.kind), Group::Message, comment, depth + 1)?;
            return Ok(field);
        }
        self.cursor.expect_mark(b';')?;
        field.description = join_comments(comment, self.cursor.trailing_comment());
        Ok(field)
    }

    fn options(&mut self) -> Result<Facts, Failure> {
        let mut facts = Facts::default();
        if !self.cursor.eat_mark(b'[') {
            return Ok(facts);
        }
        loop {
            let start = self.cursor.at;
            self.cursor
                .skip_until(|token| token.is_mark(b',') || token.is_mark(b']'))?;
            match self.cursor.text_from(start).as_str() {
                "deprecated = true" | "deprecated=true" => push_fact(&mut facts, "Deprecated", ""),
                "" => {}
                option => push_fact(&mut facts, "Option", option),
            }
            if !self.cursor.eat_mark(b',') {
                self.cursor.expect_mark(b']')?;
                return Ok(facts);
            }
        }
    }

    fn enumeration(&mut self, scope: &str, description: String) -> Result<(), Failure> {
        let name = joined(scope, self.cursor.word()?);
        self.cursor.expect_mark(b'{')?;
        let mut facts = Facts::default();
        let mut fields = Kept::<Vec<_>>::default();
        while !self.cursor.eat_mark(b'}') {
            if self.cursor.eat_mark(b';') {
                continue;
            }
            let comment = self.cursor.leading_comment();
            let is_value = self
                .cursor
                .peek_at(1)
                .is_some_and(|token| token.is_mark(b'='));
            let word = self.cursor.word()?;
            match word {
                "option" if !is_value => {
                    self.statement()?;
                }
                "reserved" if !is_value => {
                    let ranges = self.statement()?;
                    push_fact(&mut facts, "Reserved", &ranges);
                }
                _ => {
                    self.cursor.expect_mark(b'=')?;
                    let number = copy(self.cursor.word()?);
                    let facts = self.options()?;
                    self.cursor.expect_mark(b';')?;
                    let field = Field {
                        name: copy(word),
                        number,
                        description: join_comments(comment, self.cursor.trailing_comment()),
                        facts,
                        ..Field::default()
                    };
                    push(&mut fields, field)?;
                }
            }
        }
        let definition = Definition {
            name,
            group: Group::Enum,
            description,
            facts,
            fields,
        };
        push(&mut self.file.definitions, definition)
    }

    fn service(&mut self, description: String) -> Result<(), Failure> {
        let name = copy(self.cursor.word()?);
        self.cursor.expect_mark(b'{')?;
        let mut service = Service {
            name,
            description,
            facts: Facts::default(),
            methods: Kept::default(),
        };
        while !self.cursor.eat_mark(b'}') {
            if self.cursor.eat_mark(b';') {
                continue;
            }
            let comment = self.cursor.leading_comment();
            match self.cursor.word()? {
                "option" => {
                    if self.statement()? == "deprecated = true" {
                        push_fact(&mut service.facts, "Deprecated", "");
                    }
                }
                "rpc" => {
                    let method = self.method(comment)?;
                    push(&mut service.methods, method)?;
                }
                _ => return Err(Failure::Malformed),
            }
        }
        push(&mut self.file.services, service)
    }

    fn method(&mut self, comment: String) -> Result<Method, Failure> {
        let name = copy(self.cursor.word()?);
        let request = self.method_type()?;
        if !self.cursor.eat_word("returns") {
            return Err(Failure::Malformed);
        }
        let response = self.method_type()?;
        let mut facts = Facts::default();
        let mut trailing = String::new();
        if self.cursor.eat_mark(b'{') {
            while !self.cursor.eat_mark(b'}') {
                if self.cursor.eat_mark(b';') {
                    continue;
                }
                if !self.cursor.eat_word("option") {
                    return Err(Failure::Malformed);
                }
                let option = self.cursor;
                if self.statement()? == "deprecated = true" {
                    push_fact(&mut facts, "Deprecated", "");
                } else if let Some(route) = http_route(option) {
                    push_fact(&mut facts, "HTTP", &route);
                }
            }
        } else {
            self.cursor.expect_mark(b';')?;
            trailing = self.cursor.trailing_comment();
        }
        Ok(Method {
            name,
            request,
            response,
            description: join_comments(comment, trailing),
            facts,
        })
    }

    fn method_type(&mut self) -> Result<(bool, String), Failure> {
        self.cursor.expect_mark(b'(')?;
        let is_named = self
            .cursor
            .peek_at(1)
            .is_some_and(|token| token.is_mark(b')'));
        let is_stream = !is_named && self.cursor.eat_word("stream");
        let name = copy(self.cursor.word()?);
        self.cursor.expect_mark(b')')?;
        Ok((is_stream, name))
    }
}

fn http_route(mut option: Cursor<'_, '_>) -> Option<String> {
    let is_http = option.eat_mark(b'(') && option.eat_word("google.api.http");
    if !(is_http && option.eat_mark(b')') && option.eat_mark(b'=') && option.eat_mark(b'{')) {
        return None;
    }
    loop {
        let method = option.word().ok()?;
        option.eat_mark(b':');
        let value = option.peek()?;
        if HTTP_METHODS.contains(&method) && value.kind == Kind::QuotedText {
            return Some(concat(&[&method.to_uppercase(), " ", value.text]));
        }
        option.skip_group().ok()?;
        while option.eat_mark(b',') || option.eat_mark(b';') {}
    }
}

struct Index<'f> {
    package: &'f str,
    names: Kept<BTreeMap<&'f str, String>>,
}

impl Index<'_> {
    /// The heading of the type `name` that a field in `scope` uses. The
    /// innermost scope comes first.
    fn find(&self, scope: &str, name: &str) -> Option<&str> {
        let is_full = name.starts_with('.');
        let name = name.strip_prefix('.').unwrap_or(name);
        let local = name
            .strip_prefix(self.package)
            .and_then(|rest| rest.strip_prefix('.'))
            .filter(|_| !self.package.is_empty());
        let mut scope = if is_full { "" } else { scope };
        while !scope.is_empty() && can_find_name(scope.len() + name.len()) {
            if let Some(id) = self.names.get(joined(scope, name).as_str()) {
                return Some(id);
            }
            scope = scope.rsplit_once('.').map_or("", |(outer, _)| outer);
        }
        if !can_find_name(name.len()) {
            return None;
        }
        let id = self.names.get(local.unwrap_or(name));
        id.or_else(|| self.names.get(name)).map(String::as_str)
    }

    fn type_inline(&self, scope: &str, name: &str) -> Inline {
        match self.find(scope, name) {
            Some(id) => link(name, id),
            None => code(name),
        }
    }
}

impl File {
    fn write(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        page.describe(&self.description, 0)?;
        let names = self.imports.iter().map(String::as_str);
        let imports = NameSet::new(names).0.into_iter();
        let imports = imports.map(|import| vec![code(import)]);
        page.facts(vec![
            ("Syntax", words(&self.syntax)),
            ("Imports", crate::page::join(imports, ", ")),
        ])?;
        let types = self
            .definitions
            .iter()
            .filter(|d| d.group != Group::Extension);
        let types = types.take_while(|d| can_find_name(d.name.len()));
        let mut names = Kept::<BTreeMap<_, _>>::default();
        names.extend(types.map(|d| (d.name.as_str(), anchor("type", &d.name))));
        let index = Index {
            package: &self.package,
            names,
        };
        for (at, service) in self.services.iter().enumerate() {
            if at == 0 {
                page.section(1, "Services")?;
            }
            service.write(page, &index)?;
        }
        for (group, title) in [
            (Group::Message, "Messages"),
            (Group::Enum, "Enums"),
            (Group::Extension, "Extensions"),
        ] {
            let definitions = fueled(self.definitions.iter()).filter(|d| d.group == group);
            for (at, definition) in definitions.enumerate() {
                if at == 0 {
                    page.section(1, title)?;
                }
                definition.write(page, &index)?;
            }
        }
        Ok(())
    }
}

/// A copy of the facts of one definition.
fn copied(facts: &Facts) -> Vec<Inline> {
    let can_copy = |fact: &&Inline| match fact {
        Inline::Code(code) => can_hold(code.1.len()),
        _ => true,
    };
    let facts = fueled(facts.iter()).take_while(can_copy);
    facts.cloned().collect()
}

impl Service {
    fn write(&self, page: &mut Page<'_>, index: &Index<'_>) -> Result<(), Failure> {
        page.heading(2, &anchor("service", &self.name), words(&self.name))?;
        page.describe(&self.description, 2)?;
        page.para(copied(&self.facts))?;
        let mut rows = Rows::default();
        for method in self.methods.iter() {
            let side = |(is_stream, name): &(bool, String)| {
                let mut side = words(if *is_stream { "stream of" } else { "" });
                extend_facts(&mut side, vec![index.type_inline("", name)]);
                cell(side)
            };
            let description = page.description(&method.description, copied(&method.facts))?;
            let row = [
                code_cell(&method.name),
                side(&method.request),
                side(&method.response),
                description,
            ];
            push(&mut rows, row)?;
        }
        page.table(["Method", "Request", "Response", "Description"], rows)
    }
}

impl Definition {
    fn write(&self, page: &mut Page<'_>, index: &Index<'_>) -> Result<(), Failure> {
        if self.group == Group::Extension {
            page.heading(2, "", vec![index.type_inline("", &self.name)])?;
        } else {
            page.heading(2, &anchor("type", &self.name), words(&self.name))?;
        }
        page.describe(&self.description, 2)?;
        page.para(copied(&self.facts))?;
        let mut rows = Rows::default();
        for field in self.fields.iter() {
            let description = page.description(&field.description, copied(&field.facts))?;
            let mut kind = Vec::new();
            if let Some(key) = &field.key {
                push_words(&mut kind, "map of ");
                kind.push(code(key));
                push_words(&mut kind, " to ");
            }
            if !field.kind.is_empty() {
                kind.push(index.type_inline(&self.name, &field.kind));
            }
            let row = [
                code_cell(&field.name),
                text_cell(&field.number),
                cell(kind),
                text_cell(&field.label),
                description,
            ];
            push(&mut rows, row)?;
        }
        let first = if self.group == Group::Enum {
            "Value"
        } else {
            "Field"
        };
        page.table([first, "Number", "Type", "Label", "Description"], rows)
    }
}
