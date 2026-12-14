//! Deterministic property tests for the Mermaid parsers.
//!
//! Random and hostile sources must give an error or an SVG, never a panic.

use weavon::diagrams::{DiagramOptions, render_diagram_svg};

/// A small deterministic generator, so a failure reproduces.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() >> 33) as usize % limit.max(1)
    }
}

/// Mermaid words and punctuation that reach different parser paths.
const TOKENS: &[&str] = &[
    "flowchart",
    "graph",
    "LR",
    "TB",
    "sequenceDiagram",
    "erDiagram",
    "classDiagram",
    "stateDiagram-v2",
    "gantt",
    "subgraph",
    "end",
    "direction",
    "-->",
    "---",
    "-.->",
    "==>",
    "|",
    "[",
    "]",
    "(",
    ")",
    "{",
    "}",
    "\"",
    "%%",
    "%%{init: ",
    "}%%",
    ":::",
    "a",
    "b",
    "note",
    "loop",
    "alt",
    "else",
    "section",
    "title",
    "#quot;",
    "#35;",
    " ",
    "\n",
    "\t",
    "→",
    "中文",
];

fn options() -> DiagramOptions {
    DiagramOptions {
        max_nodes: 64,
        max_edges: 128,
        ..DiagramOptions::default()
    }
}

/// Renders one source and checks the shape of the result.
fn check(source: &str) {
    let shown: String = source.chars().take(80).collect();
    match render_diagram_svg("mermaid", source, &options()) {
        Ok(svg) => {
            assert!(svg.starts_with("<svg "), "{shown:?}");
            assert!(svg.ends_with("</svg>"), "{shown:?}");
        }
        Err(message) => assert!(!message.is_empty(), "{shown:?}"),
    }
}

#[test]
fn random_sources_do_not_panic() {
    let mut rng = Rng(1);
    for _ in 0..1000 {
        let mut source = String::new();
        let parts = rng.below(40);
        for _ in 0..parts {
            if rng.below(4) == 0 {
                source.push(char::from(32 + rng.below(95) as u8));
            } else if let Some(token) = TOKENS.get(rng.below(TOKENS.len())) {
                source.push_str(token);
            }
        }
        check(&source);
    }
}

#[test]
fn hostile_sources_do_not_panic() {
    let cases = [
        String::new(),
        "flowchart".to_owned(),
        "flowchart LR\n".to_owned() + &"a --> b\n".repeat(2000),
        "flowchart LR\n".to_owned() + &"subgraph\n".repeat(100),
        format!("flowchart LR\n  a[{}]", "x".repeat(10_000)),
        "flowchart LR\n  a --> ".to_owned(),
        "%%{init:".to_owned(),
        "erDiagram\n".to_owned() + &"A {\n".repeat(100),
        "\u{FEFF}flowchart LR\n a --> b".to_owned(),
        "flowchart LR\n  a --> b %% unclosed".to_owned(),
    ];
    for source in cases {
        check(&source);
    }
}
