use std::fmt::Write as _;

pub(crate) enum Json {
    Integer(i128),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(&'static str, Json)>),
}

impl Json {
    pub(crate) fn text(value: impl ToString) -> Self {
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
            Json::Integer(value) => {
                let _ = write!(out, "{value}");
            }
            Json::Number(value) => {
                let _ = write!(out, "{value}");
            }
            Json::String(text) => {
                weavon_base::json::push_string(out, text, weavon_base::json::Escapes::ControlsHex)
            }
            Json::Array(items) => {
                weavon_base::json::push_items(out, depth, ['[', ']'], items, |out, item| {
                    item.write(out, depth + 1);
                })
            }
            Json::Object(fields) => weavon_base::json::push_items(
                out,
                depth,
                ['{', '}'],
                fields,
                |out, (key, value)| {
                    weavon_base::json::push_string(
                        out,
                        key,
                        weavon_base::json::Escapes::ControlsHex,
                    );
                    out.push_str(": ");
                    value.write(out, depth + 1);
                },
            ),
        }
    }
}
