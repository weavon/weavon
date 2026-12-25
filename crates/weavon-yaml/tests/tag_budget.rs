//! `%TAG` directive expansion budget, handle lookup, and flow explicit key
//! errors match the Pandoc oracle.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use weavon_yaml::{Kind, Limits, Mark, Node, Value, parse, parse_all};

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
    let mut yaml = format!("%TAG !e! {prefix}\n---\nitems:\n");
    for _ in 0..1_530 {
        yaml.push_str("- !e!x\n");
    }
    assert_eq!(yaml.len(), 13_287);

    let err = match parse(&yaml, Limits::default()) {
        Err(err) => err,
        Ok(node) => panic!(
            "large %TAG expansion was accepted with {} expanded tag bytes",
            expanded_tag_bytes(&node)
        ),
    };
    assert_eq!(
        err.error.mark,
        Mark {
            line: 43,
            column: 3
        }
    );
    assert_eq!(
        err.error.message,
        "the prefixes of %TAG directives add more than 100000 bytes to the tags"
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
    assert_eq!(
        err.error.message,
        "the prefixes of %TAG directives add more than 100000 bytes to the tags"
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

#[test]
fn valid_primary_handle_documents_within_pandoc_budget_are_accepted() {
    let valid_4500 = format!(
        "%TAG ! tag:example.com,2026:\n---\nitems:\n{}",
        "- !item 1\n".repeat(4_500)
    );
    assert!(
        parse(&valid_4500, Limits::default()).is_ok(),
        "4,500 uses of 21-byte prefix (94,500 bytes <= 100,000) must pass"
    );

    let valid_40k = format!("%TAG ! tag:e:\n---\nitems:\n{}", "- !x 1\n".repeat(40_000));
    assert!(
        parse(&valid_40k, Limits::default()).is_ok(),
        "40,000 uses of 6-byte prefix (240,000 bytes <= 280,025 input bytes) must pass"
    );
}

#[test]
fn default_repeating_tag_directives_do_not_consume_budget() {
    let secondary = format!(
        "%TAG !! tag:yaml.org,2002:\n---\nitems:\n{}",
        "- !!str x\n".repeat(12_000)
    );
    assert!(parse(&secondary, Limits::default()).is_ok());

    let primary = format!("%TAG ! !\n---\nitems:\n{}", "- !x\n".repeat(30_000));
    assert!(parse(&primary, Limits::default()).is_ok());

    let combined_primary = format!(
        "%TAG ! !\n%TAG !e! {}\n---\nitems:\n{}{}",
        "a".repeat(1_000),
        "- !e!x\n".repeat(99),
        "- !x\n".repeat(1_500)
    );
    assert!(parse(&combined_primary, Limits::default()).is_ok());

    let named_core = format!(
        "%TAG !y! tag:yaml.org,2002:\n---\nitems:\n{}",
        "- !y!str x\n".repeat(12_000)
    );
    let err = parse(&named_core, Limits::default()).unwrap_err();
    assert_eq!(
        err.error.mark,
        Mark {
            line: 7339,
            column: 3
        }
    );
    assert_eq!(
        err.error.message,
        format!(
            "the prefixes of %TAG directives add more than {} bytes to the tags",
            named_core.len()
        )
    );
}

#[test]
fn flow_key_rewind_does_not_double_charge_tag_budget() {
    let prefix = format!("tag:e,2000:{}", "a".repeat(300));
    let yaml = format!(
        "%TAG !e! {prefix}\n---\nitems:\n{}",
        "- [!e!x k]: v\n".repeat(3_000)
    );
    let err = parse(&yaml, Limits::default()).unwrap_err();
    assert_eq!(
        err.error.mark,
        Mark {
            line: 325,
            column: 4
        }
    );
    assert_eq!(
        err.error.message,
        "the prefixes of %TAG directives add more than 100000 bytes to the tags"
    );
}

#[test]
fn escaped_tag_prefix_charges_written_prefix_bytes() {
    for prefix in [
        format!("tag:e,2000:{}", "%61".repeat(100)),
        format!("tag:e,2000:{}", "%C3%A9".repeat(50)),
    ] {
        let yaml = format!("%TAG !e! {prefix}\n---\nitems:\n{}", "- !e!x\n".repeat(400));
        let err = parse(&yaml, Limits::default()).unwrap_err();
        assert_eq!(
            err.error.mark,
            Mark {
                line: 325,
                column: 3
            },
            "prefix len {}",
            prefix.len()
        );
        assert_eq!(
            err.error.message,
            "the prefixes of %TAG directives add more than 100000 bytes to the tags"
        );
    }
}

#[test]
fn tag_handles_reject_duplicates_and_reset_between_documents() {
    let mut dup = String::new();
    for i in 0..200 {
        dup.push_str(&format!("%TAG !h{i}! tag:e:\n"));
    }
    dup.push_str("%TAG !h100! tag:other:\n---\na: 1\n");
    let err = parse(&dup, Limits::default()).unwrap_err();
    assert_eq!(err.error.message, "duplicate %TAG directive for !h100!");

    let multi = "%TAG !h0! tag:e:\n---\n- !h0!x\n...\n---\n- !h0!x\n";
    let err = parse_all(multi, Limits::default()).unwrap_err();
    assert_eq!(err.error.message, "undefined tag handle !h0!");
}

#[test]
fn flow_mapping_bare_question_mark_matches_pandoc_error() {
    let cases = [
        (
            "{? ? , ? ? ,}\n",
            Mark { line: 1, column: 4 },
            "expected ':', ',' or '}'",
        ),
        (
            "{?   ?    , ?   ?    ,}\n",
            Mark { line: 1, column: 6 },
            "expected ':', ',' or '}'",
        ),
        (
            "{a: ?}\n",
            Mark { line: 1, column: 5 },
            "expected ',' or '}'",
        ),
        (
            "a: 1\n{? ?}: 2\n",
            Mark { line: 2, column: 4 },
            "unexpected '?'",
        ),
    ];
    for (yaml, mark, message) in cases {
        let err = parse(yaml, Limits::default()).unwrap_err();
        assert_eq!(err.error.mark, mark, "{yaml:?}");
        assert_eq!(err.error.message, message, "{yaml:?}");
    }
}

#[test]
fn ten_thousand_tag_handles_parse_within_timing_budget() {
    let mut yaml = String::with_capacity(300_000);
    for i in 0..10_000 {
        let _ = writeln!(yaml, "%TAG !h{i}! tag:e:");
    }
    yaml.push_str("---\n");
    for i in 0..10_000 {
        let _ = writeln!(yaml, "- !h{i}!x");
    }

    let started = Instant::now();
    let node = parse(&yaml, Limits::default()).unwrap_or_else(|e| panic!("{e}"));
    let elapsed = started.elapsed();

    let Kind::Sequence(items) = &node.kind else {
        panic!("expected sequence of 10,000 tagged items");
    };
    assert_eq!(items.len(), 10_000);
    assert_eq!(
        items.first().and_then(|item| item.tag.as_deref()),
        Some("!<tag:e:x>")
    );
    assert_eq!(
        items.last().and_then(|item| item.tag.as_deref()),
        Some("!<tag:e:x>")
    );

    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            elapsed < Duration::from_millis(200),
            "10,000 %TAG handles took {elapsed:?}",
        );
    }
}
