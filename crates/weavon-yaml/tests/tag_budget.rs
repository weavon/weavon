//! `%TAG` directive expansion stays within the document budget.

use weavon_yaml::{Kind, Limits, Node, Value, parse, parse_all};

fn expanded_tag_bytes(node: &Node) -> usize {
    let own = node.tag.as_ref().map_or(0, String::len);
    match &node.kind {
        Kind::Scalar { .. } => own,
        Kind::Sequence(items) => items
            .iter()
            .fold(own, |acc, item| acc + expanded_tag_bytes(item)),
        Kind::Mapping(entries) => entries.iter().fold(own, |acc, (k, v)| {
            acc + expanded_tag_bytes(k) + expanded_tag_bytes(v)
        }),
    }
}

#[test]
fn tag_directive_expansion_is_bounded_by_budget() {
    let prefix = format!("tag:example.com,2000:{}", "a".repeat(2_535));
    let mut yaml = format!("%TAG !e! {prefix}\n---\n");
    for _ in 0..1_530 {
        yaml.push_str("- !e!x\n");
    }
    assert!(
        (13_000..=13_500).contains(&yaml.len()),
        "input size was {} bytes",
        yaml.len()
    );

    let err = match parse(&yaml, Limits::default()) {
        Err(err) => err,
        Ok(node) => panic!(
            "large %TAG expansion was accepted with {} expanded tag bytes",
            expanded_tag_bytes(&node)
        ),
    };
    assert!(
        err.error.message.contains("%TAG"),
        "unexpected error: {}",
        err.error.message
    );
}

#[test]
fn tag_directive_expansion_is_bounded_across_multiple_documents() {
    let prefix = format!("tag:example.com,2000:{}", "b".repeat(2_000));
    let mut doc = format!("%TAG !e! {prefix}\n---\n");
    for _ in 0..40 {
        doc.push_str("- !e!x\n");
    }
    doc.push_str("...\n");
    let stream = doc.repeat(4);

    let err = match parse_all(&stream, Limits::default()) {
        Err(err) => err,
        Ok(nodes) => {
            let total: usize = nodes.iter().map(expanded_tag_bytes).sum();
            panic!("multi-document %TAG expansion was accepted with {total} expanded tag bytes");
        }
    };
    assert!(
        err.error.message.contains("%TAG"),
        "unexpected error: {}",
        err.error.message
    );
}

#[test]
fn normal_tag_directive_documents_parse_identically() {
    let yaml = "\
%TAG !e! tag:example.com,2026:
%TAG ! tag:yaml.org,2002:
---
a: !int 42
b: !e!item hello
c:
  - !e!one 1
  - !e!two 2
";
    let node = parse(yaml, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let a = node.get("a").unwrap_or_else(|| panic!("missing a"));
    assert_eq!(a.tag.as_deref(), Some("!!int"));
    assert_eq!(a.value(), Ok(Value::Integer(42)));
    let b = node.get("b").unwrap_or_else(|| panic!("missing b"));
    assert_eq!(b.tag.as_deref(), Some("!<tag:example.com,2026:item>"));
    assert_eq!(b.value(), Ok(Value::String("hello")));
    assert!(expanded_tag_bytes(&node) < 256);
}
