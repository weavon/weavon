use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use weavon_ast::{Inline, Meta};
use weavon_plugin_kit::doc::{push_words, words};
use weavon_plugin_sdk::{Failure, Output};

use crate::lexer::{Cursor, Kind, Quoted, Syntax, Tokens, closing_quote};
use crate::page::{Cell, Page, anchor, cell, code, code_cell, extend_facts, join, link, push_fact};

const SYNTAX: Syntax = Syntax {
    line_comments: &["#"],
    block_comments: false,
    is_word: |byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+' | b'.'),
    quoted,
};

const BLOCK_QUOTE: &str = "\"\"\"";

fn quoted(text: &str, _follows_word: bool) -> Result<Option<Quoted>, Failure> {
    if !text.starts_with('"') {
        return Ok(None);
    }
    if text.starts_with(BLOCK_QUOTE) {
        let mut end = 3;
        loop {
            let rest = text.get(end..).unwrap_or_default();
            end += rest.find(BLOCK_QUOTE).ok_or(Failure::Malformed)?;
            if !text.get(..end).unwrap_or_default().ends_with('\\') {
                break;
            }
            end += 3;
        }
        return Ok(Some(Quoted {
            kind: Kind::QuotedText,
            start: 3,
            end,
            len: end + 3,
        }));
    }
    let end = closing_quote(text, 1, b'"', true, false)?;
    Ok(Some(Quoted {
        kind: Kind::QuotedText,
        start: 1,
        end,
        len: end + 1,
    }))
}

struct TypeRef<'t> {
    lists: usize,
    name: &'t str,
    marks: String,
}

struct Field<'t> {
    name: &'t str,
    description: Cow<'t, str>,
    arguments: Vec<Field<'t>>,
    kind: Option<TypeRef<'t>>,
    facts: Vec<Inline>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeKind {
    Object,
    Interface,
    Union,
    Enum,
    Input,
    Scalar,
}

impl TypeKind {
    const ALL: [(TypeKind, &str, &str); 6] = [
        (TypeKind::Object, "type", "Objects"),
        (TypeKind::Interface, "interface", "Interfaces"),
        (TypeKind::Union, "union", "Unions"),
        (TypeKind::Enum, "enum", "Enums"),
        (TypeKind::Input, "input", "Input objects"),
        (TypeKind::Scalar, "scalar", "Scalars"),
    ];

    fn of_keyword(keyword: &str) -> Option<TypeKind> {
        let found = Self::ALL.iter().find(|(_, known, _)| *known == keyword);
        found.map(|(kind, ..)| *kind)
    }
}

struct Type<'t> {
    kind: TypeKind,
    name: &'t str,
    description: Cow<'t, str>,
    facts: Vec<Inline>,
    interfaces: Vec<&'t str>,
    members: Vec<&'t str>,
    fields: Vec<Field<'t>>,
}

struct Directive<'t> {
    name: &'t str,
    description: Cow<'t, str>,
    arguments: Vec<Field<'t>>,
    locations: String,
}

const ROOTS: [(&str, &str, &str); 3] = [
    ("query", "Query", "Queries"),
    ("mutation", "Mutation", "Mutations"),
    ("subscription", "Subscription", "Subscriptions"),
];

#[derive(Default)]
struct Schema<'t> {
    description: Cow<'t, str>,
    roots: BTreeMap<&'t str, &'t str>,
    types: Vec<Type<'t>>,
    index: BTreeMap<&'t str, usize>,
    directives: Vec<Directive<'t>>,
}

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let tokens = Tokens::read(text, &SYNTAX)?;
    let mut parser = Parser {
        cursor: Cursor::new(&tokens),
    };
    let schema = parser.document()?;
    let mut page = Page::start(output, &Meta::default())?;
    schema.write(&mut page)?;
    page.finish()
}

struct Parser<'s, 't> {
    cursor: Cursor<'s, 't>,
}

/// Removes the common indentation and the blank first and last lines of a
/// block string, by the rule of the GraphQL specification.
fn block_text(raw: &str) -> Cow<'_, str> {
    let raw = if raw.contains("\\\"\"\"") {
        Cow::Owned(raw.replace("\\\"\"\"", BLOCK_QUOTE))
    } else {
        Cow::Borrowed(raw)
    };
    if !raw.contains('\n') {
        return match raw {
            Cow::Borrowed(raw) => Cow::Borrowed(raw.trim()),
            Cow::Owned(raw) => Cow::Owned(raw.trim().to_owned()),
        };
    }
    let blanks = [' ', '\t'];
    let indent = |line: &str| line.len() - line.trim_start_matches(blanks).len();
    let filled = raw.lines().skip(1).filter(|line| !line.trim().is_empty());
    let common = filled.map(indent).min().unwrap_or(0);
    let lines = raw.lines().enumerate().map(|(index, line)| {
        if line.trim().is_empty() {
            ""
        } else if index == 0 {
            line
        } else {
            line.get(common..).unwrap_or_default()
        }
    });
    let text = lines.collect::<Vec<_>>().join("\n");
    Cow::Owned(text.trim_end().trim_start_matches('\n').to_owned())
}

/// The escapes of a GraphQL string are the escapes of a JSON string, and
/// `\u{...}`.
fn json_string(raw: &str) -> Result<String, Failure> {
    let mut json = String::from("\"");
    let mut rest = raw;
    while let Some(at) = rest.find('\\') {
        let (plain, escape) = rest.split_at(at);
        json.push_str(plain);
        if let Some(number) = escape.strip_prefix("\\u{") {
            let (number, after) = number.split_once('}').ok_or(Failure::Malformed)?;
            let number = u32::from_str_radix(number, 16).map_err(|_| Failure::Malformed)?;
            let character = char::from_u32(number).ok_or(Failure::Malformed)?;
            for unit in character.encode_utf16(&mut [0; 2]) {
                json.push_str(&format!("\\u{unit:04x}"));
            }
            rest = after;
        } else {
            let escaped = escape.chars().nth(1).ok_or(Failure::Malformed)?;
            let (escape, after) = escape.split_at(1 + escaped.len_utf8());
            json.push_str(escape);
            rest = after;
        }
    }
    json.push_str(rest);
    json.push('"');
    Ok(json)
}

fn line_text(raw: &str) -> Result<Cow<'_, str>, Failure> {
    if !raw.contains('\\') {
        return Ok(Cow::Borrowed(raw));
    }
    let json = json_string(raw)?;
    let tape = weavon_ast::json::JsonTape::parse_with_max_values(json.as_bytes(), 1)
        .map_err(|_| Failure::Malformed)?;
    Ok(Cow::Owned(
        tape.root().as_str().unwrap_or_default().to_owned(),
    ))
}

impl<'t> Parser<'_, 't> {
    fn string(&mut self) -> Result<Option<Cow<'t, str>>, Failure> {
        let Some(token) = self
            .cursor
            .peek()
            .filter(|token| token.kind == Kind::QuotedText)
        else {
            return Ok(None);
        };
        self.cursor.at += 1;
        let is_block = token.end - token.at == token.text.len() + 6;
        if is_block {
            Ok(Some(block_text(token.text)))
        } else {
            line_text(token.text).map(Some)
        }
    }

    fn description(&mut self) -> Result<Cow<'t, str>, Failure> {
        Ok(self.string()?.unwrap_or_default())
    }

    fn document(&mut self) -> Result<Schema<'t>, Failure> {
        let mut schema = Schema::default();
        while self.cursor.peek().is_some() {
            let description = self.description()?;
            let is_extension = self.cursor.eat_word("extend");
            match self.cursor.word()? {
                "schema" => {
                    if !description.is_empty() {
                        schema.description = description;
                    }
                    self.directives()?;
                    if self.cursor.eat_mark(b'{') {
                        while !self.cursor.eat_mark(b'}') {
                            let operation = self.cursor.word()?;
                            self.cursor.expect_mark(b':')?;
                            schema.roots.insert(operation, self.cursor.word()?);
                        }
                    }
                }
                "directive" => {
                    let directive = self.directive_definition(description)?;
                    schema.directives.push(directive);
                }
                keyword => {
                    let kind = TypeKind::of_keyword(keyword).ok_or(Failure::Malformed)?;
                    let new = self.type_definition(kind, description)?;
                    schema.add(new, is_extension);
                }
            }
        }
        Ok(schema)
    }

    fn type_definition(
        &mut self,
        kind: TypeKind,
        description: Cow<'t, str>,
    ) -> Result<Type<'t>, Failure> {
        let name = self.cursor.word()?;
        let mut interfaces = Vec::new();
        if self.cursor.eat_word("implements") {
            self.cursor.eat_mark(b'&');
            interfaces.push(self.cursor.word()?);
            // An old form of the language separates the names with commas.
            while self.cursor.eat_mark(b'&')
                || self.cursor.eat_mark(b',')
                || self
                    .cursor
                    .peek()
                    .is_some_and(|token| token.kind == Kind::Word && !is_definition(token.text))
            {
                interfaces.push(self.cursor.word()?);
            }
        }
        let facts = self.directives()?;
        let mut members = Vec::new();
        if kind == TypeKind::Union && self.cursor.eat_mark(b'=') {
            self.cursor.eat_mark(b'|');
            members.push(self.cursor.word()?);
            while self.cursor.eat_mark(b'|') {
                members.push(self.cursor.word()?);
            }
        }
        let mut fields = Vec::new();
        if self.cursor.eat_mark(b'{') {
            fields = self.fields(b'}', kind == TypeKind::Enum)?;
        }
        Ok(Type {
            kind,
            name,
            description,
            facts,
            interfaces,
            members,
            fields,
        })
    }

    fn fields(&mut self, close: u8, is_enum: bool) -> Result<Vec<Field<'t>>, Failure> {
        let mut fields = Vec::new();
        loop {
            while self.cursor.eat_mark(b',') {}
            if self.cursor.eat_mark(close) {
                return Ok(fields);
            }
            let description = self.description()?;
            let name = self.cursor.word()?;
            let mut arguments = Vec::new();
            // An argument has no arguments, so this call does not nest more.
            if close == b'}' && self.cursor.eat_mark(b'(') {
                arguments = self.fields(b')', false)?;
            }
            let mut kind = None;
            let mut facts = Vec::new();
            if !is_enum {
                self.cursor.expect_mark(b':')?;
                kind = Some(self.type_ref()?);
                if self.cursor.eat_mark(b'=') {
                    let start = self.cursor.at;
                    self.cursor.skip_group()?;
                    push_fact(&mut facts, "Default", &self.cursor.text_from(start));
                }
            }
            extend_facts(&mut facts, self.directives()?);
            fields.push(Field {
                name,
                description,
                arguments,
                kind,
                facts,
            });
        }
    }

    fn type_ref(&mut self) -> Result<TypeRef<'t>, Failure> {
        let mut lists = 0;
        while self.cursor.eat_mark(b'[') {
            lists += 1;
        }
        let name = self.cursor.word()?;
        let mut marks = String::new();
        let mut open = lists;
        loop {
            if self.cursor.eat_mark(b'!') {
                marks.push('!');
            }
            if open == 0 {
                return Ok(TypeRef { lists, name, marks });
            }
            self.cursor.expect_mark(b']')?;
            marks.push(']');
            open -= 1;
        }
    }

    fn directives(&mut self) -> Result<Vec<Inline>, Failure> {
        let mut facts = Vec::new();
        while self.cursor.is_at_mark(b'@') {
            let start = self.cursor.at;
            self.cursor.at += 1;
            let name = self.cursor.word()?;
            let mut argument = None;
            if self.cursor.is_at_mark(b'(') {
                let mut inner = self.cursor;
                self.cursor.skip_group()?;
                inner.at += 1;
                let is_single = inner.peek_at(1).is_some_and(|token| token.is_mark(b':'));
                if is_single
                    && inner
                        .peek_at(2)
                        .is_some_and(|token| token.kind == Kind::QuotedText)
                {
                    inner.at += 2;
                    argument = Parser { cursor: inner }.string()?;
                }
            }
            match (name, argument) {
                ("deprecated", None) => push_fact(&mut facts, "Deprecated", ""),
                ("deprecated", Some(reason)) => {
                    push_fact(&mut facts, "Deprecated", "");
                    facts.push(Inline::Space);
                    push_words(&mut facts, &reason);
                }
                _ => push_fact(&mut facts, "Directive", &self.cursor.text_from(start)),
            }
        }
        Ok(facts)
    }

    fn directive_definition(
        &mut self,
        description: Cow<'t, str>,
    ) -> Result<Directive<'t>, Failure> {
        self.cursor.expect_mark(b'@')?;
        let name = self.cursor.word()?;
        let mut arguments = Vec::new();
        if self.cursor.eat_mark(b'(') {
            arguments = self.fields(b')', false)?;
        }
        let is_repeatable = self.cursor.eat_word("repeatable");
        if !self.cursor.eat_word("on") {
            return Err(Failure::Malformed);
        }
        self.cursor.eat_mark(b'|');
        let mut locations = self.cursor.word()?.to_owned();
        while self.cursor.eat_mark(b'|') {
            locations.push_str(", ");
            locations.push_str(self.cursor.word()?);
        }
        if is_repeatable {
            locations.push_str(", repeatable");
        }
        Ok(Directive {
            name,
            description,
            arguments,
            locations,
        })
    }
}

fn is_definition(word: &str) -> bool {
    matches!(word, "extend" | "schema" | "directive") || TypeKind::of_keyword(word).is_some()
}

impl<'t> Schema<'t> {
    fn add(&mut self, mut new: Type<'t>, is_extension: bool) {
        match self
            .index
            .get(new.name)
            .and_then(|&at| self.types.get_mut(at))
        {
            Some(known) => {
                known.interfaces.append(&mut new.interfaces);
                known.members.append(&mut new.members);
                known.fields.append(&mut new.fields);
                if known.description.is_empty() {
                    known.description = new.description;
                }
            }
            None => {
                if is_extension && !ROOTS.iter().any(|(_, name, _)| *name == new.name) {
                    push_fact(&mut new.facts, "Extension", "");
                }
                self.index.insert(new.name, self.types.len());
                self.types.push(new);
            }
        }
    }

    fn write(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        page.describe(&self.description, 0)?;
        let mut written = BTreeSet::new();
        for (operation, default, title) in ROOTS {
            let name = match self.roots.get(operation) {
                Some(name) => name,
                None if self.roots.is_empty() => default,
                None => continue,
            };
            let Some(root) = self.index.get(name).and_then(|&at| self.types.get(at)) else {
                continue;
            };
            if written.insert(root.name) {
                page.heading(1, &anchor("type", root.name), words(title))?;
                self.write_type(page, root, 1)?;
            }
        }
        for (kind, _, title) in TypeKind::ALL {
            let types = self.types.iter().filter(|known| known.kind == kind);
            for (index, known) in types.filter(|t| !written.contains(t.name)).enumerate() {
                if index == 0 {
                    page.section(1, title)?;
                }
                page.heading(2, &anchor("type", known.name), words(known.name))?;
                self.write_type(page, known, 2)?;
            }
        }
        self.write_directives(page)
    }

    fn write_type(&self, page: &mut Page<'_>, known: &Type<'t>, level: i64) -> Result<(), Failure> {
        page.describe(&known.description, level)?;
        page.para(known.facts.clone())?;
        for (label, names) in [
            ("Implements", &known.interfaces),
            ("One of", &known.members),
        ] {
            if names.is_empty() {
                continue;
            }
            let mut line = words(label);
            line.push(Inline::Space);
            let names = names.iter().map(|name| vec![self.type_name(name)]);
            line.append(&mut join(names, ", "));
            push_words(&mut line, ".");
            page.para(line)?;
        }
        let first = if known.kind == TypeKind::Enum {
            "Value"
        } else {
            "Field"
        };
        let mut rows = Vec::new();
        for field in &known.fields {
            rows.push([
                code_cell(field.name),
                self.arguments_cell(page, &field.arguments)?,
                cell(self.type_inlines(field)),
                page.description(&field.description, field.facts.clone())?,
            ]);
        }
        page.table([first, "Arguments", "Type", "Description"], rows)
    }

    fn write_directives(&self, page: &mut Page<'_>) -> Result<(), Failure> {
        for (index, directive) in self.directives.iter().enumerate() {
            if index == 0 {
                page.section(1, "Directives")?;
            }
            let name = format!("@{}", directive.name);
            page.heading(2, &anchor("directive", directive.name), words(&name))?;
            page.describe(&directive.description, 2)?;
            let mut line = Vec::new();
            push_fact(&mut line, "Locations", &directive.locations);
            page.para(line)?;
            let mut rows = Vec::new();
            for argument in &directive.arguments {
                rows.push([
                    code_cell(argument.name),
                    cell(self.type_inlines(argument)),
                    page.description(&argument.description, argument.facts.clone())?,
                ]);
            }
            page.table(["Argument", "Type", "Description"], rows)?;
        }
        Ok(())
    }

    fn type_name(&self, name: &str) -> Inline {
        if self.index.contains_key(name) {
            link(name, &anchor("type", name))
        } else {
            code(name)
        }
    }

    fn type_inlines(&self, field: &Field<'t>) -> Vec<Inline> {
        let Some(kind) = &field.kind else {
            return Vec::new();
        };
        let open = "[".repeat(kind.lists);
        if !self.index.contains_key(kind.name) {
            return vec![code(&format!("{open}{}{}", kind.name, kind.marks))];
        }
        let mut inlines = Vec::new();
        push_words(&mut inlines, &open);
        inlines.push(self.type_name(kind.name));
        push_words(&mut inlines, &kind.marks);
        inlines
    }

    fn arguments_cell(
        &self,
        page: &mut Page<'_>,
        arguments: &[Field<'t>],
    ) -> Result<Cell, Failure> {
        let mut inlines = Vec::new();
        for argument in arguments {
            if !inlines.is_empty() {
                inlines.push(Inline::LineBreak);
            }
            inlines.extend([code(argument.name), Inline::Space]);
            inlines.append(&mut self.type_inlines(argument));
            extend_facts(
                &mut inlines,
                page.inline_description(&argument.description)?,
            );
            extend_facts(&mut inlines, argument.facts.clone());
        }
        Ok(cell(inlines))
    }
}
