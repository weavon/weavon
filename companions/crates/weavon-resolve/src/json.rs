use std::fmt::Write as _;

pub(crate) enum Json {
    Bool(bool),
    Integer(i64),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

impl Json {
    pub(crate) fn text(value: impl ToString) -> Self {
        Json::String(value.to_string())
    }

    pub(crate) fn array<T>(items: impl IntoIterator<Item = T>, json: impl Fn(T) -> Json) -> Self {
        Json::Array(items.into_iter().map(json).collect())
    }

    pub(crate) fn render_line(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out.push('\n');
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Json::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Json::Integer(value) => {
                let _ = write!(out, "{value}");
            }
            Json::Number(value) => {
                let _ = write!(out, "{}", if *value == 0.0 { 0.0 } else { *value });
            }
            Json::String(text) => write_string(out, text),
            Json::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Json::Object(fields) => {
                out.push('{');
                for (index, (key, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    write_string(out, key);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Fields(Vec<(&'static str, Json)>);

impl Fields {
    pub(crate) fn with(mut self, key: &'static str, value: Json) -> Self {
        self.0.push((key, value));
        self
    }

    pub(crate) fn with_some(self, key: &'static str, value: Option<Json>) -> Self {
        match value {
            Some(value) => self.with(key, value),
            None => self,
        }
    }

    pub(crate) fn with_non_empty_list(self, key: &'static str, items: Vec<Json>) -> Self {
        if items.is_empty() {
            return self;
        }
        self.with(key, Json::Array(items))
    }

    pub(crate) fn extend(mut self, other: Fields) -> Self {
        self.0.extend(other.0);
        self
    }

    pub(crate) fn object(self) -> Json {
        Json::Object(self.0)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_escape_quotes_and_control_characters() {
        let json = Json::text("a\"\\\n\u{1}\u{7f}é").render_line();
        assert_eq!(json, "\"a\\\"\\\\\\n\\u0001\\u007fé\"\n");
    }

    #[test]
    fn numbers_have_one_form() {
        let numbers = [-0.0, 612.0, 0.0004, 1e21].map(Json::Number);
        let json = Json::Array(numbers.into()).render_line();
        assert_eq!(json, "[0,612,0.0004,1000000000000000000000]\n");
    }

    #[test]
    fn absent_fields_are_not_written() {
        let json = Fields::default()
            .with("a", Json::Bool(true))
            .with_some("b", None)
            .with_non_empty_list("c", Vec::new())
            .object();
        assert_eq!(json.render_line(), "{\"a\":true}\n");
    }
}
