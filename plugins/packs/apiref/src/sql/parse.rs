use weavon_plugin_kit::doc::{concat, copy};
use weavon_plugin_kit::text::{
    find, lines, lower_case, replace, skip_chars, split_once, upper_case,
};
use weavon_plugin_kit::work::{Kept, push, push_text};
use weavon_plugin_sdk::{Failure, fueled, has_room, proceed};

use super::{Column, Constraint, Index, List, Reference, Script, Table, Type, TypeBody, View};
use crate::lexer::{Cursor, Kind, Quoted, Syntax, Token, Tokens, closing_quote, join_comments};
use crate::schema::NameSet;

type Result<T> = std::result::Result<T, Failure>;

const fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'@')
}

const LINE_COMMENTS: &[&str] = &["--", "# "];

const STANDARD: Syntax = Syntax {
    line_comments: LINE_COMMENTS,
    block_comments: true,
    is_word: is_word_byte,
    quoted: |text, follows_word| quoted(text, follows_word, false),
};

/// In MySQL, a backslash is an escape in a string.
const MYSQL: Syntax = Syntax {
    line_comments: LINE_COMMENTS,
    block_comments: true,
    is_word: is_word_byte,
    quoted: |text, follows_word| quoted(text, follows_word, true),
};

fn quoted(text: &str, follows_word: bool, backslash: bool) -> Result<Option<Quoted>> {
    let quote = text.bytes().next().unwrap_or_default();
    let kind = match quote {
        b'\'' => Kind::QuotedText,
        b'"' | b'`' => Kind::QuotedName,
        b'[' if !follows_word => return Ok(bracket_name(text)),
        b'$' if !backslash => return dollar_text(text),
        _ => return Ok(None),
    };
    let end = closing_quote(text, 1, quote, backslash, true)?;
    Ok(Some(Quoted {
        kind,
        start: 1,
        end,
        len: end + 1,
    }))
}

const MAX_NAME_BYTES: usize = 512;

/// A name of SQL Server, for example `[Order Details]`.
fn bracket_name(text: &str) -> Option<Quoted> {
    let is_end = |byte| matches!(byte, b']' | b'\'' | b',' | b'\n' | b'[');
    let mut name = text.bytes().take(MAX_NAME_BYTES).skip(1);
    let end = 1 + name.position(is_end)?;
    let is_name = end > 1 && text.as_bytes().get(end) == Some(&b']');
    is_name.then_some(Quoted {
        kind: Kind::QuotedName,
        start: 1,
        end,
        len: end + 1,
    })
}

/// A string of PostgreSQL, for example `$body$ text $body$`.
fn dollar_text(text: &str) -> Result<Option<Quoted>> {
    let Some(tag) = text.get(1..).and_then(|rest| find(rest, "$")) else {
        return Ok(None);
    };
    let tag = text.get(..tag + 2).unwrap_or_default();
    let name = tag.trim_matches('$');
    if name.len() > MAX_NAME_BYTES {
        return Ok(None);
    }
    if !name.bytes().all(is_word_byte) || name.starts_with(|c: char| c.is_ascii_digit()) {
        return Ok(None);
    }
    let body = text.get(tag.len()..).unwrap_or_default();
    let end = tag.len() + find(body, tag).ok_or(Failure::Malformed)?;
    Ok(Some(Quoted {
        kind: Kind::QuotedText,
        start: tag.len(),
        end,
        len: end + tag.len(),
    }))
}

/// The text after the first word of a line that sets the end mark of statements in a script
/// for the MySQL client.
fn after_delimiter(line: &str) -> Option<&str> {
    const WORD: &str = "DELIMITER";
    let line = skip_chars(line, char::is_whitespace);
    let (word, rest) = line.split_at_checked(WORD.len())?;
    let is_end = rest.is_empty() || rest.starts_with(char::is_whitespace);
    (is_end && word.eq_ignore_ascii_case(WORD)).then_some(rest)
}

#[derive(PartialEq)]
enum Skipped {
    Nothing,
    /// The rows after a `COPY` statement of PostgreSQL.
    Rows,
    /// The routines between two `DELIMITER` lines of MySQL.
    Routines,
}

/// Removes the parts that [`Skipped`] names and the commands of `psql`, and
/// opens the comments `/*! */` that hold statements of a MySQL dump.
fn prepare(text: &str) -> Result<String> {
    let mut skipped = Skipped::Nothing;
    let mut kept = with_room(text.len() + 1)?;
    for line in lines(text) {
        if skipped == Skipped::Rows {
            if line == "\\." {
                skipped = Skipped::Nothing;
            }
        } else if let Some(rest) = after_delimiter(line) {
            let mark = skip_chars(rest, char::is_whitespace);
            let after_mark = mark.strip_prefix(';').map(|after| after.chars().next());
            skipped = match after_mark {
                Some(None) => Skipped::Nothing,
                Some(Some(next)) if next.is_whitespace() => Skipped::Nothing,
                _ => Skipped::Routines,
            };
        } else if skipped == Skipped::Routines || line.starts_with('\\') {
        } else if line.starts_with("COPY ") && line.ends_with("FROM stdin;") {
            skipped = Skipped::Rows;
        } else {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    let Some((first, mut rest)) = split_once(&kept, "/*!") else {
        return Ok(kept);
    };
    let mut open = with_room(kept.len())?;
    open.push_str(first);
    loop {
        let (part, next) =
            split_once(rest, "/*!").map_or((rest, None), |(part, next)| (part, Some(next)));
        let part = skip_chars(part, |c| c.is_ascii_digit());
        match split_once(part, "*/") {
            Some((statement, rest)) => open.extend([" ", statement, " ", rest]),
            None => open.push_str(part),
        }
        match next {
            Some(next) => rest = next,
            None => return Ok(open),
        }
    }
}

fn with_room(len: usize) -> Result<String> {
    let mut text = String::new();
    let has_room = has_room(text.try_reserve_exact(len));
    has_room.then_some(text).ok_or(Failure::Limit)
}

pub(super) fn script(text: &str) -> Result<Script> {
    let is_mysql =
        find(text, "`").is_some() || lines(text).any(|line| after_delimiter(line).is_some());
    let syntax = if is_mysql { &MYSQL } else { &STANDARD };
    let text = prepare(text)?;
    let tokens = Tokens::read(&text, syntax)?;
    let mut parser = Parser {
        cursor: Cursor::new(&tokens),
        is_mysql,
        script: Kept::default(),
    };
    while parser.cursor.peek().is_some() {
        parser.statement()?;
    }
    Ok(Kept::into_inner(parser.script))
}

struct Parser<'s, 't> {
    cursor: Cursor<'s, 't>,
    is_mysql: bool,
    script: Kept<Script>,
}

const COLUMN_WORDS: [&str; 29] = [
    "NOT",
    "NULL",
    "DEFAULT",
    "PRIMARY",
    "UNIQUE",
    "REFERENCES",
    "CHECK",
    "CONSTRAINT",
    "COLLATE",
    "GENERATED",
    "IDENTITY",
    "AUTO_INCREMENT",
    "AUTOINCREMENT",
    "COMMENT",
    "ON",
    "AS",
    "KEY",
    "ENCODE",
    "INVISIBLE",
    "VISIBLE",
    "SPARSE",
    "ROWGUIDCOL",
    "ENABLE",
    "DISABLE",
    "DEFERRABLE",
    "INITIALLY",
    "STORED",
    "VIRTUAL",
    "PERSISTED",
];

/// The kinds of objects that the reader skips after `CREATE`. The word
/// `TABLE` or `INDEX` can come later in such a statement.
const SKIPPED_OBJECTS: [&str; 16] = [
    "FUNCTION",
    "PROCEDURE",
    "PROC",
    "TRIGGER",
    "SCHEMA",
    "SEQUENCE",
    "EXTENSION",
    "DATABASE",
    "ROLE",
    "USER",
    "POLICY",
    "RULE",
    "EVENT",
    "AGGREGATE",
    "OPERATOR",
    "PACKAGE",
];

fn is_one_of(token: Token<'_>, words: &[&str]) -> bool {
    words.iter().any(|word| token.is_word(word))
}

fn is_column_word(token: Token<'_>) -> bool {
    is_one_of(token, &COLUMN_WORDS)
}

impl<'t> Parser<'_, 't> {
    /// Tells that `token` ends a statement. SQL Server has the line `GO`
    /// between its statements.
    fn is_end(&self, token: Token<'t>) -> bool {
        token.is_mark(b';') || (token.is_word("GO") && token.starts_line)
    }

    /// Tells that `token` starts a statement. A script for SQL Server can
    /// have no mark between two statements.
    fn is_start(&self, token: Token<'t>) -> bool {
        token.is_word("CREATE") && token.starts_line
    }

    fn find_end(&mut self) {
        while let Some(token) = self.cursor.peek() {
            if self.is_end(token) || self.is_start(token) {
                break;
            }
            self.cursor.at += 1;
        }
    }

    fn rest_of_statement(&mut self) -> String {
        let start = self.cursor.at;
        self.find_end();
        copy(self.cursor.source_from(start))
    }

    fn statement(&mut self) -> Result<()> {
        // Oracle has the line `/` between its statements.
        self.cursor.eat_mark(b'/');
        let comment = self.cursor.leading_comment();
        if self.cursor.eat_word("CREATE") {
            self.create(comment)?;
        } else if self.cursor.eat_words(&["ALTER", "TABLE"]) {
            self.alter_table()?;
        } else if self.cursor.eat_words(&["COMMENT", "ON"]) {
            self.comment()?;
        }
        self.find_end();
        while self.cursor.peek().is_some_and(|token| self.is_end(token)) {
            self.cursor.at += 1;
        }
        Ok(())
    }

    fn create(&mut self, comment: String) -> Result<()> {
        let mut is_unique = false;
        while let Some(token) = self.cursor.peek() {
            if self.is_end(token) || is_one_of(token, &SKIPPED_OBJECTS) {
                return Ok(());
            }
            self.cursor.at += 1;
            if token.is_word("UNIQUE") {
                is_unique = true;
            } else if token.is_word("TABLE") {
                return self.table(comment);
            } else if token.is_word("VIEW") {
                return self.view(comment);
            } else if token.is_word("INDEX") {
                return self.index(is_unique, comment);
            } else if token.is_word("TYPE") || token.is_word("DOMAIN") {
                return self.type_definition(comment);
            }
        }
        Ok(())
    }

    fn string(&self, token: Token<'t>) -> String {
        const UNITS_PER_BYTE: u64 = 140;
        if !proceed(token.text.len() as u64 * UNITS_PER_BYTE) {
            return String::new();
        }
        let text = replace(token.text, "''", "'");
        if self.is_mysql {
            replace(&replace(&text, "\\'", "'"), "\\n", "\n")
        } else {
            text
        }
    }

    fn name_part(&mut self) -> Result<&'t str> {
        let token = self.cursor.next()?;
        match token.kind {
            Kind::Word | Kind::QuotedName => Ok(token.text),
            Kind::QuotedText | Kind::Mark(_) => Err(Failure::Malformed),
        }
    }

    fn name(&mut self) -> Result<String> {
        let mut name = copy(self.name_part()?);
        while self.cursor.eat_mark(b'.') {
            name.push('.');
            name.push_str(self.name_part()?);
        }
        Ok(name)
    }

    fn object_name(&mut self) -> Result<String> {
        self.cursor.eat_words(&["IF", "NOT", "EXISTS"]);
        self.cursor.eat_words(&["IF", "EXISTS"]);
        self.cursor.eat_word("ONLY");
        self.name()
    }

    fn group(&mut self) -> Result<String> {
        if !self.cursor.is_at_mark(b'(') {
            return Err(Failure::Malformed);
        }
        let start = self.cursor.at;
        self.cursor.skip_group()?;
        let text = self.cursor.text_from(start);
        let inner = text
            .strip_prefix('(')
            .and_then(|text| text.strip_suffix(')'));
        Ok(copy(inner.unwrap_or_default().trim()))
    }

    fn name_list(&mut self) -> Result<List<String>> {
        self.cursor.expect_mark(b'(')?;
        let mut names = List::default();
        while !self.cursor.eat_mark(b')') {
            let start = self.cursor.at;
            self.cursor
                .skip_until(|token| token.is_mark(b',') || token.is_mark(b')'))?;
            if self.cursor.peek().is_none() {
                return Err(Failure::Malformed);
            }
            let is_name = self.cursor.at == start + 1;
            let mut cursor = Cursor {
                at: start,
                ..self.cursor
            };
            let first = cursor.next()?;
            let is_ascending = self.cursor.at == start + 2 && cursor.is_at_word("ASC");
            let name = if is_name || is_ascending {
                copy(first.text)
            } else {
                self.cursor.text_from(start)
            };
            push(&mut names, name)?;
            self.cursor.eat_mark(b',');
        }
        Ok(names)
    }

    fn table(&mut self, comment: String) -> Result<()> {
        // The name of a temporary table of SQL Server starts with `#`.
        if self.cursor.is_at_mark(b'#') {
            return Ok(());
        }
        let mut table = Table {
            name: self.object_name()?,
            description: comment,
            ..Table::default()
        };
        if self.cursor.is_at_mark(b'(') {
            self.table_body(&mut table)?;
            self.table_options(&mut table);
        } else {
            table.definition = self.rest_of_statement();
        }
        self.script.add_table(table)
    }

    fn table_body(&mut self, table: &mut Table) -> Result<()> {
        self.cursor.expect_mark(b'(')?;
        while !self.cursor.eat_mark(b')') {
            let leading = self.cursor.leading_comment();
            let start = self.cursor.at;
            let mut element = self.cursor;
            element.skip_until(|token| token.is_mark(b',') || token.is_mark(b')'))?;
            if element.peek().is_none() {
                return Err(Failure::Malformed);
            }
            let whole = std::mem::replace(&mut self.cursor.end, element.at);
            let mut column = None;
            if self.is_table_constraint() {
                self.table_constraint(table)?;
            } else if start < element.at {
                column = Some(self.column()?);
            }
            self.cursor.end = whole;
            self.cursor.at = element.at;
            let mut trailing = self.cursor.trailing_comment();
            if self.cursor.eat_mark(b',') && trailing.is_empty() {
                trailing = self.cursor.trailing_comment();
            }
            if let Some(mut column) = column {
                if column.description.is_empty() {
                    column.description = join_comments(leading, trailing);
                }
                push(&mut table.columns, column)?;
            }
        }
        Ok(())
    }

    /// Reads the options after the columns of a table. MySQL has the comment
    /// of the table there.
    fn table_options(&mut self, table: &mut Table) {
        while let Some(token) = self.cursor.peek() {
            if self.is_end(token) || self.is_start(token) {
                return;
            }
            self.cursor.at += 1;
            if token.is_word("COMMENT") {
                self.cursor.eat_mark(b'=');
                if let Some(text) = self
                    .cursor
                    .peek()
                    .filter(|token| token.kind == Kind::QuotedText)
                {
                    table.description = self.string(text);
                }
            }
        }
    }

    fn is_table_constraint(&self) -> bool {
        let Some(first) = self.cursor.peek() else {
            return false;
        };
        let is_next = |ahead, words: &[&str]| {
            self.cursor
                .peek_at(ahead)
                .is_some_and(|token| is_one_of(token, words))
        };
        let opens = |ahead| {
            self.cursor
                .peek_at(ahead)
                .is_some_and(|token| token.is_mark(b'('))
        };
        if is_one_of(first, &["PRIMARY", "FOREIGN"]) {
            return is_next(1, &["KEY"]);
        }
        if is_one_of(first, &["CONSTRAINT", "EXCLUDE", "LIKE"]) {
            return true;
        }
        if first.is_word("CHECK") {
            return opens(1);
        }
        if is_one_of(first, &["UNIQUE", "KEY", "INDEX", "FULLTEXT", "SPATIAL"]) {
            // A column can have the name `key`, as in `key varchar(10)`.
            let is_length = self
                .cursor
                .peek_at(3)
                .is_some_and(|token| token.text.starts_with(|c: char| c.is_ascii_digit()));
            return opens(1)
                || is_next(1, &["KEY", "INDEX", "CLUSTERED", "NONCLUSTERED"])
                || (opens(2) && !is_length)
                || is_next(2, &["USING"]);
        }
        false
    }

    fn table_constraint(&mut self, table: &mut Table) -> Result<()> {
        let mut constraint = Constraint::default();
        if self.cursor.eat_word("CONSTRAINT") {
            constraint.name = self.name()?;
        }
        if self.cursor.eat_words(&["PRIMARY", "KEY"]) {
            constraint.kind = "Primary key";
            self.skip_to_list();
            constraint.columns = self.name_list()?;
            let columns = constraint.columns.iter().map(String::as_str);
            let names = NameSet::new(columns);
            for column in fueled(table.columns.iter_mut()) {
                column.is_primary |= names.contains(&column.name);
            }
        } else if self.cursor.eat_words(&["FOREIGN", "KEY"]) {
            constraint.kind = "Foreign key";
            self.skip_to_list();
            constraint.columns = self.name_list()?;
            if self.cursor.eat_word("REFERENCES") {
                constraint.reference = Some(self.reference()?);
            }
        } else if self.cursor.eat_word("UNIQUE") {
            constraint.kind = "Unique";
            if !self.cursor.eat_word("KEY") {
                self.cursor.eat_word("INDEX");
            }
            if constraint.name.is_empty()
                && let Some(token) = self.cursor.peek()
                && matches!(token.kind, Kind::Word | Kind::QuotedName)
                && !is_one_of(token, &["CLUSTERED", "NONCLUSTERED", "USING"])
            {
                constraint.name = self.name()?;
            }
            self.skip_to_list();
            constraint.columns = self.name_list()?;
        } else if self.cursor.eat_word("CHECK") {
            constraint.kind = "Check";
            constraint.details = self.group()?;
        } else if self
            .cursor
            .peek()
            .is_some_and(|token| is_one_of(token, &["KEY", "INDEX", "FULLTEXT", "SPATIAL"]))
        {
            return self.table_index(table);
        } else {
            constraint.kind = "Other";
            let start = self.cursor.at;
            self.cursor.at = self.cursor.end;
            constraint.details = self.cursor.text_from(start);
        }
        push(&mut table.constraints, constraint)
    }

    fn skip_to_list(&mut self) {
        while self.cursor.peek().is_some_and(|token| !token.is_mark(b'(')) {
            self.cursor.at += 1;
        }
    }

    /// Reads an index in the body of a MySQL table.
    fn table_index(&mut self, table: &mut Table) -> Result<()> {
        let mut index = Index::default();
        let word = self.cursor.word()?;
        if !word.eq_ignore_ascii_case("KEY") && !word.eq_ignore_ascii_case("INDEX") {
            index.details = upper_case(word);
            if !self.cursor.eat_word("KEY") {
                self.cursor.eat_word("INDEX");
            }
        }
        if !self.cursor.is_at_mark(b'(') && !self.cursor.is_at_word("USING") {
            index.name = self.name()?;
        }
        self.skip_to_list();
        index.columns = self.name_list()?;
        push(&mut table.indexes, index)
    }

    fn reference(&mut self) -> Result<Reference> {
        let mut reference = Reference {
            table: self.name()?,
            ..Reference::default()
        };
        if self.cursor.is_at_mark(b'(') {
            reference.columns = self.name_list()?;
        }
        while let Some(token) = self.cursor.peek() {
            let start = self.cursor.at;
            if !token.is_word("ON") {
                if token.is_word("MATCH") {
                    self.cursor.at += 2;
                    continue;
                }
                break;
            }
            self.cursor.at += 2;
            if !self.cursor.eat_words(&["SET", "NULL"])
                && !self.cursor.eat_words(&["SET", "DEFAULT"])
                && !self.cursor.eat_words(&["NO", "ACTION"])
            {
                self.cursor.word()?;
            }
            let action = lower_case(&self.cursor.text_from(start));
            push(&mut reference.actions, action)?;
        }
        Ok(reference)
    }

    fn column(&mut self) -> Result<Column> {
        let mut column = Column {
            name: copy(self.name_part()?),
            ..Column::default()
        };
        let start = self.cursor.at;
        while let Some(token) = self.cursor.peek() {
            let is_character_set = token.is_word("CHARACTER")
                && self
                    .cursor
                    .peek_at(1)
                    .is_some_and(|next| next.is_word("SET"));
            if is_column_word(token) || is_character_set {
                break;
            }
            self.cursor.skip_group()?;
        }
        column.kind = self.cursor.text_from(start);
        if column.kind.starts_with('[') {
            column.kind.retain(|c| !matches!(c, '[' | ']'));
        }
        while self.cursor.peek().is_some() {
            self.column_option(&mut column)?;
        }
        Ok(column)
    }

    fn column_option(&mut self, column: &mut Column) -> Result<()> {
        let start = self.cursor.at;
        let token = self.cursor.next()?;
        if token.is_word("NOT") && self.cursor.eat_word("NULL") {
            column.is_required = true;
        } else if token.is_word("NULL") {
        } else if token.is_word("DEFAULT") {
            let start = self.cursor.at;
            self.cursor.skip_group()?;
            self.cursor.skip_until(is_column_word)?;
            column.default = self.cursor.text_from(start);
        } else if token.is_word("PRIMARY") {
            self.cursor.eat_word("KEY");
            column.is_primary = true;
            self.cursor.skip_until(is_column_word)?;
        } else if token.is_word("UNIQUE") {
            self.cursor.eat_word("KEY");
            column.is_unique = true;
        } else if token.is_word("REFERENCES") {
            column.reference = Some(self.reference()?);
        } else if token.is_word("CONSTRAINT") {
            self.name()?;
        } else if token.is_word("CHECK") {
            let check = self.group()?;
            push(&mut column.facts, ("Check", check))?;
        } else if token.is_word("COMMENT") {
            column.description = {
                let text = self.cursor.next()?;
                self.string(text)
            };
        } else if token.is_word("AUTO_INCREMENT") || token.is_word("AUTOINCREMENT") {
            push(&mut column.facts, ("Auto increment", String::new()))?;
        } else if token.is_word("GENERATED") || token.is_word("AS") || token.is_word("IDENTITY") {
            self.cursor.eat_words(&["ALWAYS"]);
            self.cursor.eat_words(&["BY", "DEFAULT"]);
            self.cursor.eat_words(&["ON", "NULL"]);
            self.cursor.eat_word("AS");
            self.cursor.eat_word("IDENTITY");
            if self.cursor.is_at_mark(b'(') {
                self.cursor.skip_group()?;
            }
            for word in ["STORED", "VIRTUAL", "PERSISTED"] {
                self.cursor.eat_word(word);
            }
            push(&mut column.facts, ("Option", self.cursor.text_from(start)))?;
        } else {
            if token.is_word("NOT") && self.cursor.peek().is_some() {
                self.cursor.skip_group()?;
            }
            self.cursor.skip_until(is_column_word)?;
            push(&mut column.facts, ("Option", self.cursor.text_from(start)))?;
        }
        Ok(())
    }

    fn view(&mut self, comment: String) -> Result<()> {
        let name = self.object_name()?;
        let mut columns = List::default();
        if self.cursor.is_at_mark(b'(') {
            columns = self.name_list()?;
        }
        self.cursor
            .skip_until(|token| token.is_word("AS") || token.is_mark(b';'))?;
        self.cursor.eat_word("AS");
        let query = self.rest_of_statement();
        let view = View {
            name,
            description: comment,
            columns,
            query,
            indexes: List::default(),
        };
        push(&mut self.script.views, view)
    }

    fn index(&mut self, is_unique: bool, comment: String) -> Result<()> {
        self.cursor.eat_word("CONCURRENTLY");
        self.cursor.eat_words(&["IF", "NOT", "EXISTS"]);
        let mut index = Index {
            is_unique,
            description: comment,
            ..Index::default()
        };
        if !self.cursor.is_at_word("ON") {
            index.name = self.name()?;
        }
        self.cursor
            .skip_until(|token| token.is_word("ON") || token.is_mark(b';'))?;
        if !self.cursor.eat_word("ON") {
            return Err(Failure::Malformed);
        }
        self.cursor.eat_word("ONLY");
        let owner = self.name()?;
        if self.cursor.eat_word("USING") {
            index.details = concat(&["USING ", self.cursor.word()?]);
        }
        index.columns = self.name_list()?;
        let start = self.cursor.at;
        self.find_end();
        let rest = self.cursor.text_from(start);
        if !index.details.is_empty() && !rest.is_empty() {
            index.details.push(' ');
        }
        push_text(&mut index.details, &rest)?;
        self.script.add_index(owner, index)
    }

    fn type_definition(&mut self, comment: String) -> Result<()> {
        let name = self.object_name()?;
        let start = self.cursor.at;
        let is_enum = self.cursor.eat_words(&["AS", "ENUM"]);
        let is_object = self.cursor.eat_words(&["AS", "OBJECT"]) || self.cursor.eat_word("AS");
        let body = if is_enum && self.cursor.is_at_mark(b'(') {
            self.cursor.at += 1;
            let mut values = List::default();
            while !self.cursor.eat_mark(b')') {
                let token = self.cursor.next()?;
                if token.kind == Kind::QuotedText {
                    push(&mut values, self.string(token))?;
                }
            }
            TypeBody::Enum(values)
        } else if is_object && self.cursor.is_at_mark(b'(') {
            let mut fields = Table::default();
            self.table_body(&mut fields)?;
            TypeBody::Fields(fields.columns)
        } else {
            self.cursor.at = start;
            TypeBody::Other(self.rest_of_statement())
        };
        let known = Type {
            name,
            description: comment,
            body,
        };
        push(&mut self.script.types, known)
    }

    fn alter_table(&mut self) -> Result<()> {
        let name = self.object_name()?;
        let Some(at) = self.script.find_table(&name) else {
            return Ok(());
        };
        let Some(mut table) = self.script.tables.get_mut(at).map(std::mem::take) else {
            return Ok(());
        };
        let changed = self.alter_actions(&mut table);
        if let Some(place) = self.script.tables.get_mut(at) {
            *place = table;
        }
        changed
    }

    fn alter_actions(&mut self, table: &mut Table) -> Result<()> {
        while let Some(token) = self.cursor.peek() {
            if self.is_end(token) {
                break;
            }
            let is_add = self.cursor.eat_word("ADD");
            let mut action = self.cursor;
            while action
                .peek()
                .is_some_and(|t| !self.is_end(t) && !t.is_mark(b','))
            {
                action.skip_group()?;
            }
            if is_add {
                let whole = std::mem::replace(&mut self.cursor.end, action.at);
                if self.is_table_constraint() {
                    self.table_constraint(table)?;
                } else {
                    let is_column = self.cursor.eat_word("COLUMN");
                    self.cursor.eat_words(&["IF", "NOT", "EXISTS"]);
                    if is_column || self.cursor.peek_at(1).is_some() {
                        push(&mut table.columns, self.column()?)?;
                    }
                }
                self.cursor.end = whole;
            }
            self.cursor.at = action.at;
            self.cursor.eat_mark(b',');
        }
        Ok(())
    }

    fn comment(&mut self) -> Result<()> {
        let object = upper_case(self.cursor.word()?);
        let object = if object == "MATERIALIZED" {
            upper_case(self.cursor.word()?)
        } else {
            object
        };
        if !matches!(
            object.as_str(),
            "TABLE" | "COLUMN" | "VIEW" | "TYPE" | "DOMAIN"
        ) {
            return Ok(());
        }
        let name = self.name()?;
        if !self.cursor.eat_word("IS") {
            return Ok(());
        }
        let text = self.cursor.next()?;
        if text.kind == Kind::QuotedText {
            let text = self.string(text);
            self.script.describe(&object, &name, text);
        }
        Ok(())
    }
}
