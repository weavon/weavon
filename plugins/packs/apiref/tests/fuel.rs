//! Long and damaged API descriptions in hosts with little fuel.

mod fixtures;

use weavon_plugin_kit::testing::{
    check_each_fuel, check_each_memory, check_no_host_error, damaged_files, module, repeat_part,
};

const PACK: &str = "weavon-plugin-apiref";

/// The start of a file, the part that the file has many times, and its end.
const LONG: [(&str, [&str; 3]); 24] = [
    (
        "YAML tags",
        [
            "openapi: 3.0.0\ninfo: {title: a, version: \"1\"}\n",
            "x: &a# b\n",
            "",
        ],
    ),
    (
        "empty lines in YAML",
        ["openapi: 3.0.0\ninfo: {title: a}\n", "\n", ""],
    ),
    (
        "colons in YAML",
        ["openapi: 3.0.0\ninfo: {title: a}\nx: a", ":", "b\n"],
    ),
    (
        "values",
        [
            "openapi: 3.0.0\ninfo: {title: a}\ncomponents:\n  schemas:\n",
            "    S#: {enum: [a, b, c]}\n",
            "",
        ],
    ),
    (
        "aliases",
        [
            "openapi: 3.0.0\ninfo: {title: a}\na: &a [1,2,3]\nb:\n",
            "  - *a\n",
            "",
        ],
    ),
    (
        "quotes in a description",
        [
            "openapi: 3.0.0\ninfo:\n  title: a\n  description: \"",
            "> ",
            "\"\n",
        ],
    ),
    (
        "backslashes in a description",
        [
            r#"{"openapi":"3.0.0","info":{"title":"a","description":""#,
            r"\\*",
            r#""}}"#,
        ],
    ),
    (
        "JSON numbers",
        [r#"{"openapi":"3.0.0","info":{},"x":["#, "1,", "1]}"],
    ),
    (
        "types",
        [
            "type Q { a: Int }\n",
            "type T# { a: Int b(c: Int = 1): [String!]! }\n",
            "",
        ],
    ),
    ("arguments", ["type Q { a(", "b: Int ", "): Int }\n"]),
    (
        "marks in a comment",
        [
            "syntax = \"proto3\";\n/* ",
            "_`[]<",
            " */ message A { int32 a = 1; }",
        ],
    ),
    (
        "backslashes in SQL",
        ["CREATE TABLE t (a int DEFAULT '", r#"\"#, "');"],
    ),
    (
        "lines of a block string",
        ["\"\"\"\n", "  a b.\n", "\"\"\"\ntype Q { a: Int }\n"],
    ),
    (
        "short lines of a block string",
        ["\"\"\"\n", "\u{301}\n", "\"\"\"\ntype Q { a: Int }\n"],
    ),
    (
        "attributes of a column",
        ["CREATE TABLE t (a int", " COLLATE \"C\"", ");"],
    ),
    (
        "brackets in SQL",
        ["CREATE TABLE t (a int DEFAULT a", "[1]", ");"],
    ),
    (
        "formulas in a description",
        ["\"\"\"", "$a", "\"\"\"\ntype Q { a: Int }\n"],
    ),
    (
        "addresses in a description",
        [
            "\"\"\"",
            "http://a.b/\u{1E9E}#\u{130} ",
            "\"\"\"\ntype Q { a: Int }\n",
        ],
    ),
    (
        "one long address in a description",
        ["\"\"\"www.a.b/", "\u{1039}", "\"\"\"\ntype Q { a: Int }\n"],
    ),
    (
        "words after an angle bracket in a description",
        [
            "\"\"\"",
            "<abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz ",
            "\"\"\"\ntype Q { a: Int }\n",
        ],
    ),
    (
        "ampersands in a description",
        ["\"\"\"", "&a", "\"\"\"\ntype Q { a: Int }\n"],
    ),
    (
        "line comments",
        [
            "",
            "// a b\n",
            "syntax = \"proto3\";\nmessage A { int32 a = 1; }\n",
        ],
    ),
    (
        "scopes",
        [
            "openapi: 3.0.0\ninfo: {title: a}\ncomponents:\n  securitySchemes:\n    a:\n      type: oauth2\n      flows:\n        implicit:\n          scopes:\n",
            "            s#: a\n",
            "      description: a *b*\n",
        ],
    ),
    (
        "messages",
        [
            "asyncapi: 2.6.0\ninfo: {title: a}\nchannels:\n  a:\n    publish:\n      message:\n        oneOf:\n",
            "          - name: a\n",
            "",
        ],
    ),
];

#[test]
fn files_with_one_part_many_times_end_with_a_status_in_each_limit() {
    let files = LONG.into_iter().flat_map(|(name, parts)| {
        [60_000, 600_000].map(|len| (format!("{name}, {len} bytes"), repeat_part(parts, len)))
    });
    let letters = ["\"\"\"", "^\u{1E9E}[a]: ", "\"\"\"\ntype Q { a: Int }\n"];
    let letters = repeat_part(letters, 260_000);
    let files = files.chain([("letters that are not ASCII".to_owned(), letters)]);
    check_no_host_error(module(PACK), &files.collect::<Vec<_>>());
}

#[test]
fn long_lists_end_with_a_status_at_each_size_of_the_memory() {
    let mut fixtures = fixtures::FIXTURES.into_iter();
    let asyncapi = fixtures.find(|fixture| fixture.name == "asyncapi-2.yaml");
    let (before, after) = asyncapi.unwrap().input.split_once("      room:\n").unwrap();
    let addresses = ["\"\"\"", " www.a", "\"\"\"\ntype Q { a: Int }\n"];
    let accents = ["\"\"\"*a*", "\u{344}", "\"\"\"\ntype Q { a: Int }\n"];
    let files = [
        ("parameters", [before, "      room:\n", after], 1_000_000),
        ("addresses with no marks", addresses, 215_000),
        ("accents", accents, 215_000),
    ];
    let files = files.map(|(name, parts, len)| (name.to_owned(), repeat_part(parts, len)));
    let word = "a".repeat(2_000_000);
    let texts = [
        format!("\"\\n{word}\"\ntype Q {{ a: Int }}\n"),
        format!("CREATE TABLE a (a int);\nCREATE INDEX i ON a (a) WHERE a = '{word}';\n"),
        format!("syntax = \"proto3\";\nenum E {{ A = 0 [(x) = \"{word}\"]; }}\n"),
    ];
    let names = [
        "a text with an escape",
        "a condition of an index",
        "an option",
    ];
    let texts = names
        .into_iter()
        .zip(texts)
        .map(|(name, text)| (name.to_owned(), text.into_bytes()));
    check_each_memory(
        module(PACK),
        &files.into_iter().chain(texts).collect::<Vec<_>>(),
    );
}

#[test]
fn damaged_files_end_with_a_status_at_each_fuel() {
    let files = fixtures::FIXTURES.map(|fixture| (fixture.name, fixture.input));
    let files = files.into_iter();
    let files = files.flat_map(|(name, file)| damaged_files(name, file.as_bytes()));
    check_each_fuel(module(PACK), &files.collect::<Vec<_>>());
}
