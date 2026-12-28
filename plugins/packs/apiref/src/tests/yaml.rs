use weavon_ast::json::{JsonKind, JsonTape, JsonValue};
use weavon_plugin_sdk::Failure;
use weavon_yaml::{Limits, Node, Value};

use super::fixtures::{ASYNCAPI_2_YAML, OPENAPI_YAML};
use crate::yaml::{MAX_DEPTH, to_json};

fn node_text(node: &Node) -> String {
    match node.value().expect("the value resolves") {
        Value::Null => "null".to_owned(),
        Value::Bool(value) => value.to_string(),
        Value::Integer(_) | Value::Float(_) => {
            format!("{:?}", node.scalar_text().unwrap_or_default())
        }
        Value::String(text) => format!("{text:?}"),
        Value::Sequence(items) => {
            let items: Vec<_> = items.iter().map(node_text).collect();
            format!("[{}]", items.join(","))
        }
        Value::Mapping(entries) => {
            let entries: Vec<_> = entries
                .iter()
                .map(|(key, value)| {
                    let key = key.scalar_text().unwrap_or_default();
                    format!("{key:?}:{}", node_text(value))
                })
                .collect();
            format!("{{{}}}", entries.join(","))
        }
    }
}

fn json_text(value: JsonValue<'_>) -> String {
    match value.kind() {
        JsonKind::Null => "null".to_owned(),
        JsonKind::Bool(value) => value.to_string(),
        JsonKind::Number(text) | JsonKind::String(text) => format!("{text:?}"),
        JsonKind::Array => {
            let items: Vec<_> = value.items().map(json_text).collect();
            format!("[{}]", items.join(","))
        }
        JsonKind::Object => {
            let entries: Vec<_> = value
                .entries()
                .map(|(key, value)| format!("{key:?}:{}", json_text(value)))
                .collect();
            format!("{{{}}}", entries.join(","))
        }
    }
}

fn own(text: &str) -> Result<String, Failure> {
    let json = to_json(&crate::with_unix_line_ends(text.to_owned())?)?;
    let tape = JsonTape::parse_with_max_values(json.as_bytes(), usize::MAX)
        .unwrap_or_else(|error| panic!("the JSON of {text:?} is {json:?}: {error}"));
    Ok(json_text(tape.root()))
}

fn oracle(text: &str) -> Option<String> {
    let nodes = weavon_yaml::parse_all(text, Limits::default()).ok()?;
    nodes.first().map(node_text)
}

const TEXTS: [&str; 33] = [
    "a: 1\nb: two\n",
    "a:\n  b:\n    - c\n    - d: e\n      f: g\n",
    "a:\n- b\n- c\nd: e\n",
    "- - a\n  - b\n- c\n",
    "- a: 1\n\n  b: 2\n-\n  c: 3\n- \n",
    "a: |\n  one\n  two\n\n  three\n\nb: 1\n",
    "a: >\n  one\n  two\n\n  three\n    more\n  end\nb: 1\n",
    "a: |-\n  one\n\nb: |+\n  two\n\nc: >-\n\n  three\n",
    "a: |2\n    one\n   two\n",
    "- |\n one\n- >\n two\n",
    "a: \"one\\ttwo \\u00e9 \\x41 \\\n  joined\"\n",
    "a: \"one\n  two\n\n  three\"\nb: 'it''s'\n",
    "a: one\n  two\n\n  three\nb: 1\n",
    "a: [1, two, \"three\", 'four', [five], {six: 7}]\n",
    "a: {b: 1, \"c\":2, d: , e}\n",
    "a: [\n  1, # one\n  2,\n  ]\n",
    "{a: b, c: [d e, f\n  g]}\n",
    "a: &x\n  b: 1\nc: *x\nd: [*x, *x]\n",
    "a: &x one\nb: *x\n",
    "a: !!str 1\nb: !local two\n",
    "%YAML 1.2\n---\na: 1\n...\n",
    "# comment\n---\n# comment\na: 1 # comment\nb: c#d\n---\nz: 1\n",
    "a: http://x.example:80/y\nb: a:b\n",
    "\"a b\": 1\n'c': 2\n",
    "a: null\nb: ~\nc:\nd: true\ne: False\nf: 'true'\n",
    "a: 0x1F\nb: 1e3\nc: -1.5\nd: 007\ne: .5\nf: 1.\n",
    "a: \"\"\nb: ''\n",
    "a: - b\n",
    "a:\n\tb: 1\n",
    "a: b: c\n",
    "a: '#x'\nb: #x\nc: '1'\n",
    "just text\nin two lines\n",
    "a: 1\r\nb:\r\n  - 2\r\n",
];

#[test]
fn reader_agrees_with_the_yaml_reader_of_weavon() {
    for text in TEXTS.into_iter().chain([OPENAPI_YAML, ASYNCAPI_2_YAML]) {
        assert_eq!(own(text).ok(), oracle(text), "{text}");
    }
}

#[test]
fn changed_texts_never_give_a_different_value() {
    let mut random = super::Random(7);
    let mut both = 0;
    for text in TEXTS.into_iter().chain([ASYNCAPI_2_YAML]) {
        for _ in 0..400 {
            let changed = random.change(text.as_bytes());
            let Ok(changed) = String::from_utf8(changed) else {
                continue;
            };
            // `weavon-yaml` keeps blanks at the end of the last line, and reads
            // the line `:b` in a flow sequence as a mapping.
            let changed = changed.trim_end();
            if changed
                .lines()
                .any(|line| line.trim_start().starts_with(':'))
            {
                continue;
            }
            if let (Ok(own), Some(oracle)) = (own(changed), oracle(changed)) {
                assert_eq!(own, oracle, "{changed:?}");
                both += 1;
            }
        }
    }
    assert!(both > 5_000, "only {both} texts are valid");
}

#[test]
fn pair_of_surrogate_escapes_is_one_character() {
    // JSON has these pairs, and each JSON text is a YAML text.
    let json = to_json(r#"a: "\ud83d\ude00""#);
    assert_eq!(json.as_deref(), Ok("{\"a\":\"\u{1F600}\"}"));
    assert_eq!(to_json(r#"a: "\ud83d""#), Err(Failure::Malformed));
}

#[test]
fn key_that_is_not_a_scalar_or_has_properties_is_malformed() {
    for text in [
        "? [a]\n: b\n",
        "[a]: b\n",
        "a: [b: c]\n",
        "{[a]: b}\n",
        "&a b: c\n",
        "b: c\n!!str d: e\n",
    ] {
        assert_eq!(to_json(text), Err(Failure::Malformed), "{text}");
    }
}

#[test]
fn deep_collections_stop_at_the_cap() {
    let nested = |depth: usize| "[".repeat(depth) + &"]".repeat(depth);
    assert!(to_json(&nested(MAX_DEPTH)).is_ok());
    assert_eq!(to_json(&nested(MAX_DEPTH + 1)), Err(Failure::Limit));
    let nested = |depth: usize| "- ".repeat(depth) + "a";
    assert!(to_json(&nested(MAX_DEPTH)).is_ok());
    assert_eq!(to_json(&nested(MAX_DEPTH + 1)), Err(Failure::Limit));
    assert_eq!(to_json(&"&a\n".repeat(MAX_DEPTH + 2)), Err(Failure::Limit));
}

#[test]
fn aliases_of_aliases_stop_at_the_cap() {
    let mut text = String::from("a0: &a0 [text, text, text, text]\n");
    for level in 1..12 {
        let alias = format!("*a{}, ", level - 1).repeat(8);
        text.push_str(&format!("a{level}: &a{level} [{alias}]\n"));
    }
    assert_eq!(to_json(&text), Err(Failure::Limit));
}
