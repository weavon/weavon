use std::fmt::Write as _;

use weavon_base::json::{Escapes, push_string};

pub(crate) enum Json {
    Number(u64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

impl Json {
    pub(crate) fn string(text: &str) -> Json {
        Json::String(text.to_owned())
    }

    pub(crate) fn write(&self, out: &mut String) {
        match self {
            Json::Number(number) => {
                let _ = write!(out, "{number}");
            }
            Json::String(text) => write_json_string(out, text),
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
                    write_json_string(out, key);
                    out.push(':');
                    value.write(out);
                }
                out.push('}');
            }
        }
    }

    pub(crate) fn render_line(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out.push('\n');
        out
    }
}

/// Appends a JSON string. It escapes each control character, also U+007F to U+009F.
pub(crate) fn write_json_string(out: &mut String, text: &str) {
    push_string(out, text, Escapes::Controls);
}
