//! When a document is larger than the alias budget, its own size is the
//! budget. Each expected size is the number in the error of the Pandoc
//! oracle for the same text (I-MD-53).

use weavon_yaml::{Limits, parse};

fn budget(text: &str) -> Option<usize> {
    let message = parse(text, Limits::default()).err()?.error.message;
    let (_, rest) = message.split_once("the aliases add more than ")?;
    rest.split_once(' ')?.0.parse().ok()
}

#[test]
fn the_budget_counts_nodes_scalar_text_anchor_names_and_tags() {
    let x = "x".repeat(100_000);
    let cases = [
        (format!("a: &a {x}\nb: [*a, *a, *a]\n"), 100_011),
        (format!("a: &a {x}\nb: [*a, *a, *a, *a]\n"), 100_012),
        (format!("a: &abc {x}\nb: [*abc, *abc, *abc]\n"), 100_013),
        (format!("- &a {x}\n- [*a, *a, *a]\n"), 100_007),
        (format!("a: &a {x}\n*a : [*a, *a, *a]\n"), 100_010),
        (format!("&k a: &a {x}\nb: [*a, *a, *a]\n"), 100_012),
        (format!("&m\na: &a {x}\nb: [*a, *a, *a]\n"), 100_012),
        (format!("a: &a {x}\ne: &eee yy\nb: [*a, *a, *a]\n"), 100_019),
        (format!("a: &a !t {x}\nb: [*a, *a, *a]\n"), 100_013),
        (format!("a: &a ! {x}\nb: [*a, *a, *a]\n"), 100_011),
        (format!("a: &a !!str {x}\nb: [*a, *a, *a]\n"), 100_032),
        (format!("a: &a !<!v> {x}\nb: [*a, *a, *a]\n"), 100_013),
        (
            format!("a: &a !<tag:x.org,1:u> {x}\nb: [*a, *a, *a]\n"),
            100_024,
        ),
        (
            format!("%TAG !e! tag:e.org,1:\n---\na: &a !e!u {x}\nb: [*a, *a, *a]\n"),
            100_024,
        ),
        (
            format!("a: &a {}\nb: [*a, *a, *a]\n", "é".repeat(100_000)),
            100_011,
        ),
    ];
    let wrong: Vec<_> = cases
        .iter()
        .map(|(text, oracle)| (&text[..text.len().min(20)], *oracle, budget(text)))
        .filter(|(_, oracle, ours)| *ours != Some(*oracle))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The largest number of aliases of `a` that the oracle accepts for each node.
#[test]
fn a_copy_counts_the_tags_and_the_anchor_names_of_its_nodes() {
    let v = "v".repeat(999);
    let name = "n".repeat(1_000);
    let tag = format!("!{}", "t".repeat(999));
    let cases = [
        (format!("&a {v}"), 100),
        (format!("&a ! {v}"), 100),
        (format!("&a !{} {v}", "t".repeat(99)), 90),
        (format!("&a {tag} {v}"), 50),
        (format!("&a !<tag:{}> {v}", "u".repeat(996)), 50),
        (format!("&a {tag} [{v}]"), 49),
        (format!("&a [{tag} {v}]"), 49),
        (format!("&a [&{name} {v}]"), 49),
        (format!("&a {{{tag} k: {v}}}"), 49),
        (format!("&a [{}v]", "!!str v, ".repeat(39)), 111),
    ];
    for (node, most) in cases {
        let text = |count| format!("a: {node}\nb: [{}]\n", vec!["*a"; count].join(", "));
        let shown = &node[..node.len().min(24)];
        assert_eq!(budget(&text(most)), None, "{most} copies of {shown}");
        assert_eq!(
            budget(&text(most + 1)),
            Some(100_000),
            "{} copies of {shown}",
            most + 1
        );
    }
}
