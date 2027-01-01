//! `tools/list` can go to a model, so a schema names only the members that a
//! tool adds to its result and `untrusted`.

pub(super) fn json(fields: &str) -> String {
    let properties: Vec<String> = fields
        .split(' ')
        .filter_map(|entry| entry.split_once(':'))
        .map(|(name, code)| {
            let kind = match code {
                "s" => "string",
                "i" => "integer",
                "b" => "boolean",
                "a" => "array",
                _ => "object",
            };
            weavon_data::concat5("\"", name, "\":{\"type\":\"", kind, "\"}")
        })
        .collect();
    weavon_data::concat3(
        r#"{"type":"object","properties":{"#,
        &properties.join(","),
        "}}",
    )
}
