use std::fmt::{Display, Write as _};

pub(crate) enum Json {
    /// A number, already in the form of JSON.
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

impl Json {
    pub(crate) fn number(value: impl Display) -> Self {
        Json::Number(value.to_string())
    }

    pub(crate) fn text(value: impl Display) -> Self {
        Json::String(value.to_string())
    }

    pub(crate) fn list<T>(items: impl IntoIterator<Item = T>, json: impl Fn(T) -> Json) -> Self {
        Json::Array(items.into_iter().map(json).collect())
    }

    /// Writes the value with two spaces of indent and a final newline.
    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        match self {
            Json::Number(value) => out.push_str(value),
            Json::String(text) => write_string(out, text),
            Json::Array(items) => write_items(out, depth, ['[', ']'], items, |out, item| {
                item.write(out, depth + 1);
            }),
            Json::Object(fields) => {
                write_items(out, depth, ['{', '}'], fields, |out, (key, value)| {
                    write_string(out, key);
                    out.push_str(": ");
                    value.write(out, depth + 1);
                })
            }
        }
    }
}

fn write_items<T>(
    out: &mut String,
    depth: usize,
    brackets: [char; 2],
    items: &[T],
    write: impl Fn(&mut String, &T),
) {
    out.push(brackets[0]);
    for (index, item) in items.iter().enumerate() {
        out.push_str(if index == 0 { "\n" } else { ",\n" });
        out.push_str(&"  ".repeat(depth + 1));
        write(out, item);
    }
    if !items.is_empty() {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    }
    out.push(brackets[1]);
}

fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
