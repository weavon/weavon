use weavon_plugin_kit::text::{can_look_up, find_char, skip_chars, split_once};
use weavon_plugin_sdk::Failure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    Json,
    Yaml,
    Graphql,
    Protobuf,
    Sql,
}

const PROTOBUF_WORDS: [&str; 7] = [
    "syntax", "edition", "package", "import", "option", "message", "service",
];

const GRAPHQL_WORDS: [&str; 8] = [
    "type",
    "interface",
    "union",
    "enum",
    "input",
    "scalar",
    "schema",
    "directive",
];

const SQL_WORDS: [&str; 24] = [
    "ALTER",
    "BEGIN",
    "CALL",
    "COMMENT",
    "COMMIT",
    "CONNECT",
    "CREATE",
    "DECLARE",
    "DELETE",
    "DELIMITER",
    "DO",
    "DROP",
    "EXEC",
    "GO",
    "GRANT",
    "IF",
    "INSERT",
    "LOCK",
    "PRAGMA",
    "PRINT",
    "SELECT",
    "SET",
    "START",
    "USE",
];

fn content(text: &str) -> &str {
    let mut text = text;
    loop {
        // An empty SQL statement can follow a comment.
        text = skip_chars(text, |c| c == ';' || c.is_whitespace());
        let end = if let Some(comment) = text.strip_prefix("/*") {
            split_once(comment, "*/")
        } else if text.starts_with(['#', '%', '\\'])
            || text.starts_with("--")
            || text.starts_with("//")
        {
            split_once(text, "\n")
        } else {
            return text;
        };
        text = end.map_or("", |(_, rest)| rest);
    }
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-')
}

fn first_word(text: &str) -> (&str, &str) {
    let end = find_char(text, |c| c.is_ascii() && !is_name(c));
    let start = text.get(..end.unwrap_or(text.len()));
    let start = start.filter(|start| can_look_up(start)).unwrap_or_default();
    text.split_at(find_char(start, |c| !is_name(c)).unwrap_or(start.len()))
}

fn is_yaml_value(text: &str) -> bool {
    let value = skip_chars(text, |c| matches!(c, ' ' | '\t')).strip_prefix(':');
    value.is_some_and(|value| value.is_empty() || value.starts_with(char::is_whitespace))
}

pub(crate) fn language(text: &str) -> Result<Language, Failure> {
    let text = content(text);
    if text.starts_with('{') {
        return Ok(Language::Json);
    }
    let quote = text.get(..1).filter(|first| matches!(*first, "\"" | "'"));
    if let Some(quote) = quote {
        let string = text.get(1..).and_then(|rest| split_once(rest, quote));
        return match string {
            Some((_, rest)) if is_yaml_value(rest) => Ok(Language::Yaml),
            _ if quote == "\"" => Ok(Language::Graphql),
            _ => Err(Failure::UnknownFormat),
        };
    }
    let (word, rest) = first_word(text);
    if word.is_empty() {
        return Err(Failure::UnknownFormat);
    }
    if is_yaml_value(rest) {
        return Ok(Language::Yaml);
    }
    if PROTOBUF_WORDS.contains(&word) {
        return Ok(Language::Protobuf);
    }
    if word == "enum" {
        // Each value of an enum of Protocol Buffers ends with a semicolon.
        let body = split_once(rest, "}").map_or(rest, |(body, _)| body);
        let has = |mark| find_char(body, |c| c == mark).is_some();
        let is_protobuf = has('=') && has(';');
        return Ok(if is_protobuf {
            Language::Protobuf
        } else {
            Language::Graphql
        });
    }
    if word == "extend" {
        let (extended, _) = first_word(skip_chars(rest, char::is_whitespace));
        return Ok(if GRAPHQL_WORDS.contains(&extended) {
            Language::Graphql
        } else {
            Language::Protobuf
        });
    }
    if GRAPHQL_WORDS.contains(&word) {
        return Ok(Language::Graphql);
    }
    if SQL_WORDS
        .iter()
        .any(|known| word.eq_ignore_ascii_case(known))
    {
        return Ok(Language::Sql);
    }
    Err(Failure::UnknownFormat)
}
