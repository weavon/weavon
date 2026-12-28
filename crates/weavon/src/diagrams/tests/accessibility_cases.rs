use super::*;

/// The drawing with a fixed identifier prefix, to compare two sources.
fn drawing(source: &str) -> String {
    let ids = diagram_ids("mermaid", source, &DiagramOptions::default());
    render("mermaid", source).replace(&ids, "IDS")
}

const TYPES: [(&str, &str); 14] = [
    ("flowchart LR", "  a[\"accTitle: x\"] --> b\n"),
    ("sequenceDiagram", "  A->>B: accDescr: hi\n"),
    ("classDiagram", "  class Page {\n    +render()\n  }\n"),
    ("stateDiagram-v2", "  [*] --> Idle\n"),
    ("erDiagram", "  A ||--o{ B : has\n"),
    (
        "gantt",
        "  dateFormat YYYY-MM-DD\n  Build : a1, 2026-01-01, 3d\n",
    ),
    ("C4Context", "  Person(a, \"User\")\n"),
    ("gitGraph", "  commit\n  commit\n"),
    ("mindmap", "  root\n    one\n    two\n"),
    ("sankey-beta", "  a,b,10\n"),
    ("pie", "  title Pets\n  \"Dogs\" : 3\n  \"Cats\" : 1\n"),
    ("quadrantChart", "  Item: [0.3, 0.6]\n"),
    ("timeline", "  2024 : Start\n"),
    ("xychart-beta", "  bar [1, 2, 3]\n"),
];

#[test]
fn each_mermaid_type_names_its_drawing_and_keeps_its_shapes() {
    let forms = [
        ("  accDescr: Two words\n", "Two words"),
        ("  accDescr { Two words }\n", "Two words"),
        (
            "  accDescr {\n    Two\n\n    %% a comment\n    words\n  }\n",
            "Two words",
        ),
    ];
    for (header, body) in TYPES {
        let plain = drawing(&format!("{header}\n{body}"));
        assert!(plain.contains(" aria-label=\""), "{header}: {plain}");
        let (_, shapes) = plain.split_once('>').unwrap();
        for (statement, text) in forms {
            for source in [
                format!("{header}\n  accTitle: The name\n{statement}{body}"),
                format!("{header}\n{body}  accTitle: The name\n{statement}"),
            ] {
                let named = drawing(&source);
                assert_svg(&named);
                assert!(!named.contains(" aria-label="), "{source}\n{named}");
                assert!(
                    named.contains(
                        " aria-labelledby=\"rd-IDS-title\" aria-describedby=\"rd-IDS-desc\""
                    ),
                    "{source}\n{named}"
                );
                let elements = format!(
                    "<title id=\"rd-IDS-title\">The name</title><desc id=\"rd-IDS-desc\">{text}</desc>"
                );
                let (_, after) = named.split_once('>').unwrap();
                assert_eq!(after.strip_prefix(&elements), Some(shapes), "{source}");
            }
        }
    }
}

#[test]
fn a_description_alone_keeps_the_generic_name() {
    let svg = drawing("flowchart LR\n  accDescr: A user signs in\n  a --> b\n");
    assert!(
        svg.contains(" aria-label=\"Flowchart\" aria-describedby=\"rd-IDS-desc\""),
        "{svg}"
    );
    assert!(!svg.contains("<title"), "{svg}");
}

#[test]
fn an_empty_accessible_text_has_no_effect() {
    let plain = drawing("flowchart LR\n  a --> b\n");
    for statement in ["accTitle:", "accTitle: \"\"", "accDescr:", "accDescr { }"] {
        let source = format!("flowchart LR\n  {statement}\n  a --> b\n");
        assert_eq!(drawing(&source), plain, "{statement}");
    }
}

#[test]
fn the_accessible_text_accepts_each_spelling() {
    for (statements, element) in [
        ("accTitle : Login", ">Login</title>"),
        ("accTitle: \"Login\" %% note", ">Login</title>"),
        ("accTitle: One\naccTitle: Two", ">Two</title>"),
        ("accDescr{Login}", ">Login</desc>"),
        ("accDescr: One\naccDescr {\nTwo\n}", ">Two</desc>"),
        (
            "accDescr {\naccTitle: inside\n}",
            ">accTitle: inside</desc>",
        ),
    ] {
        let svg = drawing(&format!("flowchart LR\n{statements}\na --> b\n"));
        assert!(svg.contains(element), "{statements}: {svg}");
    }
}

#[test]
fn a_statement_after_a_description_block_is_drawn() {
    for block in [
        "accDescr { Text } a --> b\n",
        "accDescr {\n  Text\n} a --> b\n",
        "accDescr {\n  Text\n} %% note\na --> b\n",
    ] {
        let svg = drawing(&format!("flowchart LR\n{block}"));
        assert!(svg.contains(">Text</desc>"), "{block}: {svg}");
        assert!(
            svg.contains(">a</text>") && svg.contains(">b</text>"),
            "{block}: {svg}"
        );
    }
}

#[test]
fn a_description_block_without_an_end_is_an_error() {
    let source = "flowchart LR\n  accDescr {\n  a --> b\n";
    let message = render_diagram_svg("mermaid", source, &DiagramOptions::default()).unwrap_err();
    assert!(message.contains("accDescr"), "{message}");
}

#[test]
fn class_members_and_note_lines_keep_an_accessibility_word() {
    let class = drawing(
        "classDiagram\n  class Page {\n    accTitle: String\n    accDescr: String\n  }\n  accTitle: Pages\n",
    );
    assert!(class.contains(">accTitle: String</text>"), "{class}");
    assert!(class.contains(">accDescr: String</text>"), "{class}");
    assert!(class.contains(">Pages</title>"), "{class}");

    let state = drawing(
        "stateDiagram-v2\n  [*] --> A\n  note right of A\n    accTitle: kept\n  end note\n  accTitle: States\n",
    );
    assert!(state.contains("accTitle: kept"), "{state}");
    assert!(state.contains(">States</title>"), "{state}");
}

#[test]
fn an_accessible_text_is_escaped() {
    let hostile = "</title></desc><script>alert('1')</script> & \"q\" {x";
    let escaped = "&lt;/title&gt;&lt;/desc&gt;&lt;script&gt;alert(&#39;1&#39;)&lt;/script&gt; &amp; &quot;q&quot; &#123;x";
    for statements in [
        format!("accTitle: {hostile}\naccDescr: {hostile}"),
        format!("accTitle: {hostile}\naccDescr {{\n{hostile}\n}}"),
    ] {
        let source = format!("flowchart LR\n{statements}\na --> b\n");
        let svg = render("mermaid", &source);
        assert_svg(&svg);
        assert_eq!(svg.matches(escaped).count(), 2, "{svg}");
        assert!(!svg.contains("<script"), "{svg}");
        let ids = diagram_ids("mermaid", &source, &DiagramOptions::default());
        assert!(is_safe_svg(&svg, &ids), "{svg}");
    }
}
