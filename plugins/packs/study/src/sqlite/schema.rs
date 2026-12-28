use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::work::{add, check_fuel, push};
use weavon_plugin_sdk::Failure;

use super::read::MAX_COLUMNS;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Columns {
    pub(super) names: Vec<String>,
    /// The column that is an alias of the row identifier. Its record value
    /// is NULL.
    pub(super) rowid: Option<usize>,
    pub(super) has_rowid: bool,
}

const CONSTRAINTS: [&str; 5] = ["constraint", "primary", "unique", "check", "foreign"];

/// Tells whether `c` can be in a name. For SQLite, each character that is not ASCII can.
fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii()
}

type Token<'s> = (&'s str, bool);

fn tokens(sql: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut rest = sql;
    while let Some(first) = rest.chars().next() {
        let tail = rest.get(first.len_utf8()..).unwrap_or_default();
        let close = match first {
            '"' | '\'' | '`' => Some(first),
            '[' => Some(']'),
            _ => None,
        };
        let len = if let Some(close) = close {
            let end = tail.find(close).unwrap_or(tail.len());
            add(&mut tokens, (tail.get(..end).unwrap_or_default(), true));
            first.len_utf8() + end + close.len_utf8()
        } else if rest.starts_with("--") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |end| end + 2)
        } else if is_name(first) {
            let end = rest.find(|c| !is_name(c));
            let end = end.unwrap_or(rest.len());
            add(&mut tokens, (rest.get(..end).unwrap_or_default(), false));
            end
        } else {
            let len = first.len_utf8();
            if !first.is_whitespace() {
                add(&mut tokens, (rest.get(..len).unwrap_or_default(), false));
            }
            len
        };
        rest = rest.get(len..).unwrap_or_default();
    }
    tokens
}

pub(super) fn columns(sql: &str) -> Result<Columns, Failure> {
    /// The measured fuel to compare a name with a column of the key.
    const UNITS_PER_COLUMN: u64 = 50;
    const UNITS_PER_BYTE: u64 = 30;
    const UNITS_PER_STATEMENT_BYTE: u64 = 500;
    check_fuel(sql.len() as u64 * UNITS_PER_STATEMENT_BYTE)?;
    let tokens = tokens(sql);
    let is = |token: &Token<'_>, word: &str| !token.1 && token.0.eq_ignore_ascii_case(word);
    let has_words = |tokens: &[Token<'_>], words: &[&str]| {
        tokens.windows(words.len()).any(|found| {
            let mut pairs = found.iter().zip(words);
            pairs.all(|(token, word)| is(token, word))
        })
    };
    let open = tokens.iter().position(|token| is(token, "("));
    let body = open.and_then(|open| tokens.get(open + 1..));
    let mut definitions = vec![Vec::new()];
    let mut depth = 0_usize;
    let mut options: &[Token<'_>] = &[];
    for (at, token) in body.ok_or(Failure::Malformed)?.iter().enumerate() {
        if is(token, ")") && depth == 0 {
            options = body.and_then(|body| body.get(at..)).unwrap_or_default();
            break;
        }
        depth += usize::from(is(token, "("));
        depth -= usize::from(is(token, ")"));
        if is(token, ",") && depth == 0 {
            if definitions.len() == MAX_COLUMNS {
                return Err(Failure::Limit);
            }
            definitions.push(Vec::new());
        } else if let Some(last) = definitions.last_mut() {
            push(last, *token)?;
        }
    }

    let mut names: Vec<String> = Vec::new();
    let mut key: Vec<&str> = Vec::new();
    let mut rowid = None;
    for definition in &definitions {
        let Some(first) = definition.first() else {
            continue;
        };
        if CONSTRAINTS.iter().any(|word| is(first, word)) {
            if has_words(definition, &["primary", "key"]) {
                let columns = definition.iter().skip_while(|token| !is(token, "("));
                let columns = columns.skip(1).take_while(|token| !is(token, ")"));
                key = columns.map(|(name, _)| *name).collect();
            }
            continue;
        }
        if has_words(definition, &["primary", "key"]) {
            key = vec![first.0];
            if definition.get(1).is_some_and(|token| is(token, "integer")) {
                rowid = Some(names.len());
            }
        }
        names.push(copy(first.0));
    }
    let has_rowid = !has_words(options, &["without", "rowid"]);
    if !has_rowid {
        // The record of such a table starts with the columns of its key.
        rowid = None;
        let key_bytes: usize = key.iter().map(|column| column.len()).sum();
        let units = key.len() as u64 * UNITS_PER_COLUMN + key_bytes as u64 * UNITS_PER_BYTE;
        check_fuel(names.len() as u64 * units)?;
        let place = |name: &String| {
            let mut key = key.iter();
            key.position(|column| column.eq_ignore_ascii_case(name))
        };
        names.sort_by_cached_key(|name| place(name).unwrap_or(usize::MAX));
    }
    Ok(Columns {
        names,
        rowid,
        has_rowid,
    })
}

#[cfg(test)]
mod tests {
    use super::{Columns, columns};

    fn given(names: &[&str], rowid: Option<usize>, has_rowid: bool) -> Columns {
        Columns {
            names: names.iter().map(|&name| name.to_owned()).collect(),
            rowid,
            has_rowid,
        }
    }

    #[test]
    fn columns_come_from_the_create_statement() {
        let cases = [
            (
                "CREATE TABLE notes (id integer primary key, guid text not null, flds text)",
                given(&["id", "guid", "flds"], Some(0), true),
            ),
            (
                "create table \"a (b\" ([x,1] int, `y` decimal(10, 2) default (1), -- note, z\n check (x > 0), /* , */ 'z')",
                given(&["x,1", "y", "z"], None, true),
            ),
            (
                "CREATE TABLE fields (name text, ntid integer, ord integer, primary key (ntid, ord)) without rowid",
                given(&["ntid", "ord", "name"], None, false),
            ),
            (
                "CREATE TABLE config (val blob, key text NOT NULL PRIMARY KEY) WITHOUT ROWID",
                given(&["key", "val"], None, false),
            ),
            (
                "CREATE TABLE words (mot_e\u{301}tranger text, \u{20ac}2 int)",
                given(&["mot_e\u{301}tranger", "\u{20ac}2"], None, true),
            ),
        ];
        for (sql, expected) in cases {
            assert_eq!(columns(sql), Ok(expected), "{sql}");
        }
        assert!(columns("CREATE TABLE x").is_err());
    }
}
