#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a test stops at a failed step"
)]

#[path = "../../tests/fixtures/mod.rs"]
mod fixtures;
mod yaml;

use weavon_ast::{Block, Inline};
use weavon_plugin_kit::testing::canonical_outline;
use weavon_plugin_sdk::{Failure, run_on_bytes};

use crate::markdown::{Markdown, simple_paragraphs};
use crate::{MAX_INPUT_BYTES, MAX_TOKENS, MAX_VALUES};
use fixtures::{FIXTURES, deep_openapi, deep_proto, wide_table};

const UNKNOWN: i32 = Failure::UnknownFormat.status();
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % limit.max(1) as u64).unwrap_or_default()
    }

    fn change(&mut self, input: &[u8]) -> Vec<u8> {
        const MARKS: &[u8] = b"{}[]()<>:;,.\"'`$#&*!|-=@/\\ \n\tA0";
        let mut bytes = input.to_vec();
        for _ in 0..=self.below(3) {
            let at = self.below(bytes.len());
            let end = (at + 1 + self.below(12)).min(bytes.len());
            let mark = MARKS.get(self.below(MARKS.len())).copied().unwrap_or(b' ');
            match self.below(4) {
                0 => drop(bytes.drain(at..end)),
                1 => bytes.insert(at, mark),
                2 => {
                    if let Some(byte) = bytes.get_mut(at) {
                        *byte = mark;
                    }
                }
                _ => {
                    let copy = bytes.get(at..end).unwrap_or_default().to_vec();
                    let target = self.below(bytes.len());
                    bytes.splice(target..target, copy);
                }
            }
        }
        bytes
    }
}

fn status(input: impl AsRef<[u8]>) -> i32 {
    run_on_bytes(crate::run, input.as_ref()).status
}

fn convert(input: impl AsRef<[u8]>) -> String {
    let run = run_on_bytes(crate::run, input.as_ref());
    assert_eq!(run.status, 0, "the plugin fails");
    canonical_outline(&run.output)
}

#[test]
fn each_fixture_gives_its_outline() {
    for fixture in FIXTURES {
        assert_eq!(
            convert(fixture.input) + "\n",
            fixture.outline,
            "{}",
            fixture.name
        );
    }
}

#[test]
fn encoding_and_line_ends_do_not_change_the_output() {
    for fixture in FIXTURES {
        let input = fixture.input;
        let utf16: Vec<u8> = ("\u{FEFF}".to_owned() + input)
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(convert(utf16) + "\n", fixture.outline, "{}", fixture.name);
        let input = input.replace('\n', "\r\n");
        assert_eq!(convert(input) + "\n", fixture.outline, "{}", fixture.name);
    }
}

#[test]
fn changed_inputs_give_a_status_and_a_valid_document() {
    let mut random = Random(1);
    for fixture in FIXTURES {
        for _ in 0..300 {
            let input = random.change(fixture.input.as_bytes());
            let run = run_on_bytes(crate::run, &input);
            if run.status == 0 {
                canonical_outline(&run.output);
            }
        }
    }
}

#[test]
fn input_in_no_format_is_unknown() {
    for input in [
        "",
        "# only a comment\n",
        "Dear reader,",
        "title: A YAML file\n",
        "{\"name\": \"x\"}",
        "[1, 2]",
        "<svg/>",
        "swagger: '2.0'\ninfo: {title: Old}\n",
        "openapi: 4.0.0\ninfo: {title: New}\n",
    ] {
        assert_eq!(status(input), UNKNOWN, "{input}");
    }
}

#[test]
fn broken_input_is_malformed() {
    for input in [
        "{\"openapi\": \"3.0.0\"",
        "{\"openapi\": \"3.0.0\"}",
        "openapi: 3.0.0\n bad: indent\n",
        "openapi: \"3.0.0\n",
        "type Query { a: ",
        "type Query { a Int }",
        "\"\"\"open",
        "syntax = \"proto3\"; message A {",
        "message A { string = 1; }",
        "CREATE TABLE t (a int",
        "CREATE TABLE t (a int, PRIMARY KEY (a",
        "CREATE INDEX i ON t (a",
        "CREATE TABLE t (a text DEFAULT 'open);",
    ] {
        assert_eq!(status(input), MALFORMED, "{input}");
    }
}

#[test]
fn input_that_passes_a_cap_gives_a_limit() {
    let bytes = usize::try_from(MAX_INPUT_BYTES).expect("the cap fits in usize");
    assert_eq!(status("-- a\n".repeat(bytes / 5 + 1)), LIMIT);
    let values = "1,".repeat(MAX_VALUES);
    assert_eq!(status(format!("{{\"openapi\":[{values}1]}}")), LIMIT);
    assert_eq!(
        status(format!("type A {{ {} }}", "a:B ".repeat(MAX_TOKENS / 3))),
        LIMIT
    );
    assert_eq!(status(wide_table(30_000)), 0);
    assert_eq!(status(wide_table(70_000)), LIMIT);
    assert_eq!(status(deep_proto(100)), LIMIT);
}

#[test]
fn output_that_passes_a_cap_gives_a_limit() {
    let text = "word ".repeat(20_000);
    let operations: String = (0..100)
        .map(|index| {
            format!(
                "  /{index}: {{get: {{parameters: [{{$ref: '#/components/parameters/a'}}]}}}}\n"
            )
        })
        .collect();
    let input = format!(
        "openapi: 3.0.0\ninfo: {{}}\npaths:\n{operations}components:\n  parameters:\n    a: {{name: a, in: query, description: {text}}}\n"
    );
    assert_eq!(status(input), LIMIT);
}

#[test]
fn definition_with_the_prefix_of_an_extension_is_shown() {
    let outline = convert(
        r##"
openapi: 3.1.0
info: {title: Keys}
components:
  securitySchemes:
    x-api-key: {type: apiKey, in: header, name: X-Api-Key}
paths:
  x-owner: {get: {summary: No operation}}
  /keys:
    get:
      responses:
        x-note: {description: No response}
        '200':
          description: The keys.
          headers:
            x-rate-limit: {schema: {type: integer}}
"##,
    );
    assert!(outline.contains("`x-api-key`"), "{outline}");
    assert!(outline.contains("`x-rate-limit`"), "{outline}");
    assert!(!outline.contains("No operation"), "{outline}");
    assert!(!outline.contains("No response"), "{outline}");
}

#[test]
fn graphql_descriptions_keep_line_breaks_and_escapes() {
    let outline = convert(concat!(
        "\"\"\"\n  \n  First.  \n  Second.\n  \"\"\"\ntype A { a: Int }\n",
        r#""\u{1F600} \uD83D\uDE00 \u{22}b\u{22} \\u{41}" type B { b: Int }"#,
    ));
    assert!(outline.contains("First.<br>Second."), "{outline}");
    assert!(outline.contains("😀 😀 \"b\" \\u{41}"), "{outline}");
    for escape in [r"\u{}", r"\u{D800}", r"\u{41", r"\u{110000}"] {
        let text = format!("\"{escape}\" type A {{ a: Int }}");
        assert_eq!(status(text), MALFORMED, "{escape}");
    }
}

#[test]
fn circular_references_end() {
    let input = r##"{"openapi": "3.0.0", "info": {}, "components": {"schemas": {
        "A": {"$ref": "#/components/schemas/B"},
        "B": {"$ref": "#/components/schemas/A"},
        "C": {"allOf": [{"$ref": "#/components/schemas/C"}]}
    }}, "paths": {"/": {"$ref": "#/paths/~1"}}}"##;
    assert_eq!(
        convert(input),
        "term: OpenAPI
: plain: 3.0.0
h1: Schemas
h2#schema-A: A
para: Type [`B`](#schema-B).
h2#schema-B: B
para: Type [`A`](#schema-A).
h2#schema-C: C
para: Type [`C`](#schema-C)."
    );
}

#[test]
fn deep_schema_shows_the_first_levels() {
    let outline = convert(deep_openapi(25));
    let rows: Vec<_> = outline
        .lines()
        .filter(|line| line.starts_with("td: "))
        .collect();
    assert_eq!(rows.first(), Some(&"td: `a` | object"));
    assert_eq!(rows.len(), 11);
}

#[test]
fn second_heading_with_a_name_has_no_identifier() {
    let outline = convert("CREATE TABLE a (x int); CREATE TABLE a (y int);");
    let headings: Vec<_> = outline
        .lines()
        .filter(|line| line.starts_with("h2"))
        .collect();
    assert_eq!(headings, ["h2#table-a: a", "h2: a"]);
}

fn normal(inlines: &[Inline]) -> Vec<Inline> {
    let normal = inlines.iter().map(|inline| match inline {
        Inline::SoftBreak => Inline::Space,
        other => other.clone(),
    });
    normal.collect()
}

#[test]
fn fast_path_agrees_with_the_commonmark_reader() {
    let texts = [
        "One line.",
        "Two\nlines and `code_span`.\n\nA second paragraph\n",
        "The `a` and `b  c` keys of snake_case names, 50% (more) - 3 + 4 = 7.",
        "`only`",
        "A `*b*` c\n   d: e; f! \"g\" 'h' #i $j ^k {l}",
        "1a 2. b\nthe 3) c",
        "_a_ __b__ c__d e_ _f",
        "`a``b` ` c ` `d",
        "a\n===\n\nb\n---\n- c\n1. d\n> e\n# f",
        "    code\n\n\ta",
        "a  \nb\\\nc",
    ];
    let mut random = Random(3);
    let mut simple = 0;
    for text in texts {
        for change in 0..400 {
            let text = if change == 0 {
                text.to_owned()
            } else {
                String::from_utf8_lossy(&random.change(text.as_bytes())).into_owned()
            };
            let Some(blocks) = simple_paragraphs(&text) else {
                continue;
            };
            simple += 1;
            let read = Markdown::default()
                .read(&text)
                .expect("the reader reads the text");
            let paragraph = |block: &Block| match block {
                Block::Para(inlines) => normal(inlines),
                other => panic!("{text:?} gives {other:?}"),
            };
            let read: Vec<_> = read.iter().map(paragraph).collect();
            let blocks: Vec<_> = blocks.iter().map(paragraph).collect();
            assert_eq!(blocks, read, "{text:?}");
        }
    }
    assert!(simple > 1_000, "only {simple} texts are simple");
}
