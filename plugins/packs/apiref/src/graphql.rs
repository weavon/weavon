use std::borrow::Cow;
use std::collections::BTreeMap;

use weavon_ast::Inline;
use weavon_plugin_kit::doc::{concat, copy, push_words, words};
use weavon_plugin_kit::text::{find, lines, split};
use weavon_plugin_kit::work::{Kept, append, can_hold, check_fuel, push, push_text};
use weavon_plugin_sdk::{Failure, Output, fueled, has_room, proceed};

use crate::Rows;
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
            end += find(rest, BLOCK_QUOTE).ok_or(Failure::Malformed)?;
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
    arguments: Kept<Vec<Field<'t>>>,
    kind: Option<TypeRef<'t>>,
    facts: Kept<Vec<Inline>>,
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
    facts: Kept<Vec<Inline>>,
    interfaces: Vec<&'t str>,
    members: Vec<&'t str>,
    fields: Kept<Vec<Field<'t>>>,
    is_written: bool,
}

struct Directive<'t> {
    name: &'t str,
    description: Cow<'t, str>,
    arguments: Kept<Vec<Field<'t>>>,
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
    types: Kept<Vec<Type<'t>>>,
    index: Index<'t>,
    directives: Kept<Vec<Directive<'t>>>,
}

/// The place of each type in the list of the types.
#[derive(Default)]
struct Index<'t>(Kept<BTreeMap<&'t str, usize>>);

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let tokens = Tokens::read(text, &SYNTAX)?;
    let mut parser = Parser {
        cursor: Cursor::new(&tokens),
    };
    let mut schema = Kept::new(parser.document()?);
    let mut page = Page::start(output, Kept::default())?;
    schema.write(&mut page)?;
    page.finish()
}

struct Parser<'s, 't> {
    cursor: Cursor<'s, 't>,
}

/// Removes the common indentation and the blank first and last lines of a
/// block string, by the rule of the GraphQL specification.
fn block_text(raw: &str) -> Result<Cow<'_, str>, Failure> {
    const UNITS_PER_BYTE: u64 = 40;
    const ESCAPED_QUOTE: &str = "\\\"\"\"";
    check_fuel(raw.len() as u64 * UNITS_PER_BYTE)?;
    let text = if raw.contains('\n') {
        Cow::Owned(dedented(raw)?)
    } else {
        Cow::Borrowed(raw.trim())
    };
    if find(&text, ESCAPED_QUOTE).is_none() {
        return Ok(text);
    }
    let mut unescaped = String::new();
    for (index, part) in split(&text, ESCAPED_QUOTE).enumerate() {
        if index > 0 {
            push_text(&mut unescaped, BLOCK_QUOTE)?;
        }
        push_text(&mut unescaped, part)?;
    }
    Ok(Cow::Owned(unescaped))
}

fn dedented(raw: &str) -> Result<String, Failure> {
    /// The measured fuel to find the spaces at the ends of a text, and to count them.
    const UNITS_PER_BYTE: u64 = 75;
    let is_blank =
        |line: &str| !proceed(line.len() as u64 * UNITS_PER_BYTE) || line.trim().is_empty();
    let mut text = String::new();
    if !has_room(text.try_reserve_exact(raw.len())) {
        return Err(Failure::Limit);
    }
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let filled = lines(raw).skip(1).filter(|line| !is_blank(line));
    let common = filled.map(indent).min().unwrap_or(0);
    for (index, line) in lines(raw).enumerate() {
        if index > 0 {
            text.push('\n');
        }
        if !is_blank(line) {
            let start = if index == 0 { 0 } else { common };
            text.push_str(line.get(start..).unwrap_or_default());
        }
    }
    check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
    text.truncate(text.trim_end().len());
    let blank = text.len() - text.trim_start_matches('\n').len();
    text.drain(..blank);
    Ok(text)
}

/// The escapes of a GraphQL string are the escapes of a JSON string, and
/// `\u{...}`.
fn json_string(raw: &str) -> Result<String, Failure> {
    let mut json = String::new();
    // An escape as `\u{1F600}` is one third longer in JSON.
    if !has_room(json.try_reserve_exact(raw.len() / 3 * 4 + 4)) {
        return Err(Failure::Limit);
    }
    json.push('"');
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
    /// The measured fuel to find the escapes, to copy the text, and to decode it.
    const UNITS_PER_BYTE: u64 = 60;
    const UNITS_PER_ESCAPE: u64 = 1_200;
    check_fuel(raw.len() as u64 * UNITS_PER_BYTE)?;
    let escapes = raw.bytes().filter(|&byte| byte == b'\\').count();
    if escapes == 0 {
        return Ok(Cow::Borrowed(raw));
    }
    check_fuel(raw.len() as u64 * UNITS_PER_BYTE + escapes as u64 * UNITS_PER_ESCAPE)?;
    let json = json_string(raw)?;
    if !can_hold(2 * json.len()) {
        return Err(Failure::Limit);
    }
    let tape = weavon_ast::json::JsonTape::parse_with_max_values(json.as_bytes(), 1)
        .map_err(|_| Failure::Malformed)?;
    Ok(Cow::Owned(copy(tape.root().as_str().unwrap_or_default())))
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
            block_text(token.text).map(Some)
        } else {
            line_text(token.text).map(Some)
        }
    }

    fn description(&mut self) -> Result<Cow<'t, str>, Failure> {
        Ok(self.string()?.unwrap_or_default())
    }

    fn document(&mut self) -> Result<Schema<'t>, Failure> {
        let mut schema = Kept::new(Schema::default());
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
                    push(&mut schema.directives, directive)?;
                }
                keyword => {
                    let kind = TypeKind::of_keyword(keyword).ok_or(Failure::Malformed)?;
                    let new = self.type_definition(kind, description)?;
                    schema.add(new, is_extension)?;
                }
            }
        }
        Ok(Kept::into_inner(schema))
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
            push(&mut interfaces, self.cursor.word()?)?;
            // An old form of the language separates the names with commas.
            while self.cursor.eat_mark(b'&')
                || self.cursor.eat_mark(b',')
                || self
                    .cursor
                    .peek()
                    .is_some_and(|token| token.kind == Kind::Word && !is_definition(token.text))
            {
                push(&mut interfaces, self.cursor.word()?)?;
            }
        }
        let facts = self.directives()?;
        let mut members = Vec::new();
        if kind == TypeKind::Union && self.cursor.eat_mark(b'=') {
            self.cursor.eat_mark(b'|');
            push(&mut members, self.cursor.word()?)?;
            while self.cursor.eat_mark(b'|') {
                push(&mut members, self.cursor.word()?)?;
            }
        }
        let mut fields = Kept::default();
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
            is_written: false,
        })
    }

    fn fields(&mut self, close: u8, is_enum: bool) -> Result<Kept<Vec<Field<'t>>>, Failure> {
        let mut fields = Kept::<Vec<_>>::default();
        loop {
            while self.cursor.eat_mark(b',') {}
            if self.cursor.eat_mark(close) {
                return Ok(fields);
            }
            let description = self.description()?;
            let name = self.cursor.word()?;
            let mut arguments = Kept::default();
            // An argument has no arguments, so this call does not nest more.
            if close == b'}' && self.cursor.eat_mark(b'(') {
                arguments = self.fields(b')', false)?;
            }
            let mut kind = None;
            let mut facts = Kept::<Vec<_>>::default();
            if !is_enum {
                self.cursor.expect_mark(b':')?;
                kind = Some(self.type_ref()?);
                if self.cursor.eat_mark(b'=') {
                    let start = self.cursor.at;
                    self.cursor.skip_group()?;
                    push_fact(&mut facts, "Default", &self.cursor.text_from(start));
                }
            }
            extend_facts(&mut facts, Kept::into_inner(self.directives()?));
            let field = Field {
                name,
                description,
                arguments,
                kind,
                facts,
            };
            push(&mut fields, field)?;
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

    fn directives(&mut self) -> Result<Kept<Vec<Inline>>, Failure> {
        let mut facts = Kept::<Vec<_>>::default();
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
        let mut arguments = Kept::default();
        if self.cursor.eat_mark(b'(') {
            arguments = self.fields(b')', false)?;
        }
        let is_repeatable = self.cursor.eat_word("repeatable");
        if !self.cursor.eat_word("on") {
            return Err(Failure::Malformed);
        }
        self.cursor.eat_mark(b'|');
        let mut locations = copy(self.cursor.word()?);
        while self.cursor.eat_mark(b'|') {
            push_text(&mut locations, ", ")?;
            push_text(&mut locations, self.cursor.word()?)?;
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
    fn add(&mut self, mut new: Type<'t>, is_extension: bool) -> Result<(), Failure> {
        let known = self.index.0.get(new.name).copied();
        if let Some(known) = known.and_then(|at| self.types.get_mut(at)) {
            append(&mut known.interfaces, new.interfaces)?;
            append(&mut known.members, new.members)?;
            append(&mut known.fields, Kept::into_inner(new.fields))?;
            if known.description.is_empty() {
                known.description = new.description;
            }
            return Ok(());
        }
        if is_extension && !ROOTS.iter().any(|(_, name, _)| *name == new.name) {
            push_fact(&mut new.facts, "Extension", "");
        }
        self.index.0.insert(new.name, self.types.len());
        push(&mut self.types, new)
    }

    fn write(&mut self, page: &mut Page<'_>) -> Result<(), Failure> {
        page.describe(&self.description, 0)?;
        for (operation, default, title) in ROOTS {
            let name = match self.roots.get(operation) {
                Some(name) => name,
                None if self.roots.is_empty() => default,
                None => continue,
            };
            let at = self.index.0.get(name).copied();
            let root = at.and_then(|at| self.types.get_mut(at));
            if let Some(root) = root.filter(|root| !root.is_written) {
                page.heading(1, &anchor("type", root.name), words(title))?;
                self.index.write_type(page, root, 1)?;
            }
        }
        for (kind, _, title) in TypeKind::ALL {
            let types = fueled(self.types.iter_mut());
            let types = types.filter(|known| known.kind == kind && !known.is_written);
            for (index, known) in types.enumerate() {
                if index == 0 {
                    page.section(1, title)?;
                }
                page.heading(2, &anchor("type", known.name), words(known.name))?;
                self.index.write_type(page, known, 2)?;
            }
        }
        for (index, directive) in self.directives.iter_mut().enumerate() {
            if index == 0 {
                page.section(1, "Directives")?;
            }
            self.index.write_directive(page, directive)?;
        }
        Ok(())
    }
}

impl<'t> Index<'t> {
    fn write_type(
        &self,
        page: &mut Page<'_>,
        known: &mut Type<'t>,
        level: i64,
    ) -> Result<(), Failure> {
        known.is_written = true;
        page.describe(&known.description, level)?;
        page.para(take(&mut known.facts))?;
        for (label, names) in [
            ("Implements", &known.interfaces),
            ("One of", &known.members),
        ] {
            if names.is_empty() {
                continue;
            }
            let mut line = words(label);
            let names = names.iter().map(|name| vec![self.type_name(name)]);
            extend_facts(&mut line, join(names, ", "));
            push_words(&mut line, ".");
            page.para(line)?;
        }
        let first = if known.kind == TypeKind::Enum {
            "Value"
        } else {
            "Field"
        };
        let mut rows = Rows::default();
        for field in known.fields.iter_mut() {
            let arguments = Kept::new(self.arguments_cell(page, &mut field.arguments)?);
            let description = page.description(&field.description, take(&mut field.facts))?;
            let row = [
                code_cell(field.name),
                Kept::into_inner(arguments),
                cell(self.type_inlines(field)),
                description,
            ];
            push(&mut rows, row)?;
        }
        page.table([first, "Arguments", "Type", "Description"], rows)
    }

    fn write_directive(
        &self,
        page: &mut Page<'_>,
        directive: &mut Directive<'t>,
    ) -> Result<(), Failure> {
        let name = concat(&["@", directive.name]);
        page.heading(2, &anchor("directive", directive.name), words(&name))?;
        page.describe(&directive.description, 2)?;
        let mut line = Vec::new();
        push_fact(&mut line, "Locations", &directive.locations);
        page.para(line)?;
        let mut rows = Rows::default();
        for argument in directive.arguments.iter_mut() {
            let facts = take(&mut argument.facts);
            let description = page.description(&argument.description, facts)?;
            let row = [
                code_cell(argument.name),
                cell(self.type_inlines(argument)),
                description,
            ];
            push(&mut rows, row)?;
        }
        page.table(["Argument", "Type", "Description"], rows)
    }

    fn is_known(&self, name: &str) -> bool {
        const UNITS_PER_BYTE: u64 = 150;
        proceed(name.len() as u64 * UNITS_PER_BYTE) && self.0.contains_key(name)
    }

    fn type_name(&self, name: &str) -> Inline {
        if self.is_known(name) {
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
        if !self.is_known(kind.name) {
            return vec![code(&concat(&[&open, kind.name, &kind.marks]))];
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
        arguments: &mut [Field<'t>],
    ) -> Result<Cell, Failure> {
        let mut inlines = Kept::<Vec<_>>::default();
        for argument in arguments {
            if !inlines.is_empty() {
                push(&mut inlines, Inline::LineBreak)?;
            }
            push(&mut inlines, code(argument.name))?;
            push(&mut inlines, Inline::Space)?;
            append(&mut inlines, self.type_inlines(argument))?;
            extend_facts(
                &mut inlines,
                page.inline_description(&argument.description)?,
            );
            extend_facts(&mut inlines, take(&mut argument.facts));
        }
        Ok(cell(Kept::into_inner(inlines)))
    }
}

fn take(facts: &mut Kept<Vec<Inline>>) -> Vec<Inline> {
    Kept::into_inner(std::mem::take(facts))
}
