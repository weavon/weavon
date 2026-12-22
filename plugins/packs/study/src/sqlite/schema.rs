use weavon_plugin_sdk::Failure;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Columns {
    pub(super) names: Vec<String>,
    /// The column that is an alias of the row identifier. Its record value
    /// is NULL.
    pub(super) rowid: Option<usize>,
    pub(super) has_rowid: bool,
}

const CONSTRAINTS: [&str; 5] = ["constraint", "primary", "unique", "check", "foreign"];

fn tokens(sql: &str) -> Vec<(String, bool)> {
    let mut tokens: Vec<(String, bool)> = Vec::new();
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
            tokens.push((tail.get(..end).unwrap_or_default().to_owned(), true));
            first.len_utf8() + end + close.len_utf8()
        } else if rest.starts_with("--") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |end| end + 2)
        } else if first.is_alphanumeric() || first == '_' {
            let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
            let end = end.unwrap_or(rest.len());
            tokens.push((rest.get(..end).unwrap_or_default().to_owned(), false));
            end
        } else {
            if !first.is_whitespace() {
                tokens.push((first.into(), false));
            }
            first.len_utf8()
        };
        rest = rest.get(len..).unwrap_or_default();
    }
    tokens
}

pub(super) fn columns(sql: &str) -> Result<Columns, Failure> {
    let tokens = tokens(sql);
    let is = |token: &(String, bool), word: &str| !token.1 && token.0.eq_ignore_ascii_case(word);
    let has_words = |tokens: &[(String, bool)], words: &[&str]| {
        tokens.windows(words.len()).any(|found| {
            let mut pairs = found.iter().zip(words);
            pairs.all(|(token, word)| is(token, word))
        })
    };
    let open = tokens.iter().position(|token| is(token, "("));
    let body = open.and_then(|open| tokens.get(open + 1..));
    let mut definitions = vec![Vec::new()];
    let mut depth = 0_usize;
    let mut options: &[(String, bool)] = &[];
    for (at, token) in body.ok_or(Failure::Malformed)?.iter().enumerate() {
        if is(token, ")") && depth == 0 {
            options = body.and_then(|body| body.get(at..)).unwrap_or_default();
            break;
        }
        depth += usize::from(is(token, "("));
        depth -= usize::from(is(token, ")"));
        if is(token, ",") && depth == 0 {
            definitions.push(Vec::new());
        } else if let Some(last) = definitions.last_mut() {
            last.push(token.clone());
        }
    }

    let mut names: Vec<String> = Vec::new();
    let mut key: Vec<String> = Vec::new();
    let mut rowid = None;
    for definition in &definitions {
        let Some(first) = definition.first() else {
            continue;
        };
        if CONSTRAINTS.iter().any(|word| is(first, word)) {
            if has_words(definition, &["primary", "key"]) {
                let columns = definition.iter().skip_while(|token| !is(token, "("));
                let columns = columns.skip(1).take_while(|token| !is(token, ")"));
                key = columns.map(|(name, _)| name.clone()).collect();
            }
            continue;
        }
        if has_words(definition, &["primary", "key"]) {
            key = vec![first.0.clone()];
            if definition.get(1).is_some_and(|token| is(token, "integer")) {
                rowid = Some(names.len());
            }
        }
        names.push(first.0.clone());
    }
    let has_rowid = !has_words(options, &["without", "rowid"]);
    if !has_rowid {
        // The record of such a table starts with the columns of its key.
        rowid = None;
        let place = |name: &String| {
            let mut key = key.iter();
            key.position(|column| column.eq_ignore_ascii_case(name))
        };
        names.sort_by_key(|name| place(name).unwrap_or(usize::MAX));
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
        ];
        for (sql, expected) in cases {
            assert_eq!(columns(sql), Ok(expected), "{sql}");
        }
        assert!(columns("CREATE TABLE x").is_err());
    }
}
