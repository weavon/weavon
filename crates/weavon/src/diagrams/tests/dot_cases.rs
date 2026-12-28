use super::*;

#[test]
fn dot_plus_joins_only_strings() {
    let svg = render("dot", "digraph { a + b \"c\" ; \"d\" + \"e\" }");
    for text in [">b<", ">c<", ">de<"] {
        assert!(svg.contains(text), "{text}: {svg}");
    }
    assert!(!svg.contains(">bc<"), "{svg}");
}

#[test]
fn dot_strict_merges_a_repeated_edge() {
    let plain = render("dot", "digraph { a -> b; a -> b }");
    assert_eq!(plain.matches("marker-end=").count(), 2, "{plain}");
    let strict = render("dot", "strict digraph { a -> b; a -> b }");
    assert_eq!(strict.matches("marker-end=").count(), 1, "{strict}");
}

#[test]
fn dot_strict_merges_both_directions_of_an_undirected_pair() {
    let svg = render("dot", "strict graph { a -- b; b -- a [label=\"y\"] }");
    assert_eq!(svg.matches("marker-end=").count(), 0, "{svg}");
    assert_eq!(svg.matches("<path d=").count(), 1, "{svg}");
    assert!(svg.contains(">y<"), "{svg}");
}

#[test]
fn dot_strict_applies_the_attributes_of_a_repeated_edge() {
    let svg = render("dot", "strict digraph { a -> b; a -> b [label=\"x\"] }");
    assert_eq!(svg.matches("marker-end=").count(), 1, "{svg}");
    assert!(svg.contains(">x<"), "{svg}");

    let svg = render(
        "dot",
        "strict digraph { a -> b [label=\"x\"]; a -> b [style=dashed, dir=both] }",
    );
    assert!(svg.contains(">x<"), "{svg}");
    assert!(svg.contains("stroke-dasharray"), "{svg}");
    assert_eq!(svg.matches("marker-start=").count(), 1, "{svg}");
}

#[test]
fn dot_strict_merges_a_long_run_of_repeated_edges() {
    let start = std::time::Instant::now();
    let mut source = String::from("strict digraph {\n");
    for i in 0..1022 {
        source.push_str(&format!("n{} -> m{}\n", i / 32, i % 32));
    }
    source.push_str("a->b");
    while source.len() < 250 << 10 {
        source.push_str("->a->b");
    }
    source.push('}');
    let svg = render("dot", &source);
    assert_eq!(svg.matches("marker-end=").count(), 1024);
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }
}

#[test]
fn dot_root_label_names_the_graph() {
    let labelled = render("dot", "digraph { label=\"My graph\"; a -> b }");
    assert!(labelled.contains("aria-label=\"My graph\""), "{labelled}");
    let attributed = render("dot", "digraph { graph [label=\"Attr graph\"]; a -> b }");
    assert!(
        attributed.contains("aria-label=\"Attr graph\""),
        "{attributed}"
    );
}

#[test]
fn dot_root_label_has_the_label_limit_and_one_line() {
    let options = DiagramOptions::default();
    let long = "A".repeat(600);
    for source in [
        format!("digraph {{ label=\"{long}\"; a -> b }}"),
        format!("digraph {{ graph [label=\"{long}\"]; a -> b }}"),
    ] {
        let error = render_diagram_svg("dot", &source, &options).err();
        assert!(
            error.as_deref().is_some_and(|e| e.contains("label limit")),
            "{error:?}"
        );
    }
    let source = "digraph { label=\"a<b & \\\"c\\\"\\nd\"; a }";
    let svg = render("dot", source);
    assert!(
        svg.contains("aria-label=\"a&lt;b &amp; &quot;c&quot; d\""),
        "{svg}"
    );
    assert!(is_safe_svg(&svg, &cache_key("dot", source, &options)[..8]));
}

#[test]
fn dot_unknown_values_warn_and_keep_the_fallback() {
    assert_eq!(
        render("dot", "digraph { a [shape=egg] }"),
        render("dot", "digraph { a [shape=ellipse] }")
    );
    assert_eq!(
        fallback_messages("dot", "digraph { a [shape=egg] }"),
        ["the dot diagram draws the shape 'egg' as an ellipse"]
    );
    assert_eq!(
        fallback_messages("dot", "digraph { node [shape=egg]; a }"),
        ["the dot diagram draws the shape 'egg' as an ellipse"]
    );

    assert_eq!(
        drawing("dot", "digraph { a -> b [style=invis] }"),
        drawing("dot", "digraph { a -> b [style=solid] }")
    );
    assert_eq!(
        fallback_messages("dot", "digraph { a -> b [style=invis] }"),
        ["the dot diagram draws the edge style 'invis' as solid"]
    );
    assert_eq!(
        fallback_messages("dot", "digraph { edge [style=invis]; a -> b }"),
        ["the dot diagram draws the edge style 'invis' as solid"]
    );

    assert_eq!(
        fallback_messages("dot", "digraph { a -> b [dir=sideways] }"),
        ["the dot diagram draws the edge dir 'sideways' as forward"]
    );
    assert_eq!(
        drawing("dot", "digraph { a -> b [dir=sideways] }"),
        drawing("dot", "digraph { a -> b [dir=forward] }")
    );

    assert_eq!(
        drawing("dot", "digraph { rankdir=XY; a -> b }"),
        drawing("dot", "digraph { rankdir=TB; a -> b }")
    );
    assert_eq!(
        fallback_messages("dot", "digraph { rankdir=XY; a -> b }"),
        ["the dot diagram draws the rankdir 'XY' top-down"]
    );
}

#[test]
fn dot_supported_values_do_not_warn() {
    let source = "digraph G { rankdir=LR; node [shape=box]; a [shape=circle, label=\"x\"]; a -> b [style=bold, dir=forward]; c -> d [style=dotted, dir=both]; e -> f [style=dashed, dir=back]; g -> h [style=solid, dir=none] }";
    assert!(
        fallback_messages("dot", source).is_empty(),
        "{:?}",
        fallback_messages("dot", source)
    );
    assert!(fallback_messages("dot", "graph { a -- b [style=solid, dir=none] }").is_empty());
}

#[test]
fn dot_unknown_values_warn_once_for_each_setting_and_value() {
    assert_eq!(
        fallback_messages(
            "dot",
            "digraph { a [shape=egg]; b [shape=egg]; c [shape=star]; d -> e [style=invis]; f -> g [style=invis] }"
        ),
        [
            "the dot diagram draws the shape 'egg' as an ellipse",
            "the dot diagram draws the shape 'star' as an ellipse",
            "the dot diagram draws the edge style 'invis' as solid",
        ]
    );
}

#[test]
fn dot_labels_replace_the_graph_escapes() {
    let node = render("dot", "digraph G { a [label=\"\\N in \\G\"] }");
    assert!(node.contains("a in G"), "{node}");

    let edge = render("dot", "digraph G { a -> b [label=\"\\T \\E \\H \\G\"] }");
    assert!(edge.contains("a a-&gt;b b G"), "{edge}");
    let undirected = render("dot", "graph G { a -- b [label=\"\\E\"] }");
    assert!(undirected.contains("a--b"), "{undirected}");

    let root = render("dot", "digraph G { label=\"\\G\"; a }");
    assert!(root.contains("aria-label=\"G\""), "{root}");
    let cluster = render(
        "dot",
        "digraph G { subgraph cluster_0 { label=\"\\G\"; a } }",
    );
    assert!(cluster.contains("cluster_0"), "{cluster}");

    // An unnamed graph has an empty name.
    let unnamed = render("dot", "digraph { a [label=\"x\\Gy\"] }");
    assert!(unnamed.contains("xy"), "{unnamed}");

    // An escape that has no value in the label context stays as written.
    let literal = render("dot", "digraph G { a [label=\"\\T\"] }");
    assert!(literal.contains("\\T"), "{literal}");
}

#[test]
fn dot_html_br_breaks_a_line_and_other_tags_do_not() {
    for tag in ["<brown>", "<bravo/>", "</brown>", "<b>"] {
        let svg = render("dot", &format!("digraph {{ a [label=<one{tag}two>] }}"));
        assert!(svg.contains(">onetwo<"), "{tag}: {svg}");
    }
    for tag in ["<br>", "<BR/>", "</br>", "<br align=\"center\">"] {
        let svg = render("dot", &format!("digraph {{ a [label=<one{tag}two>] }}"));
        assert!(
            svg.contains(">one</tspan>") && svg.contains(">two</tspan>"),
            "{tag}: {svg}"
        );
    }
}
