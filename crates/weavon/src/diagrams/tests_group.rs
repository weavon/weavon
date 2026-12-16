//! Tests of edges that name a subgraph.

use super::tests::{assert_svg, render};

#[test]
fn an_edge_to_a_subgraph_links_the_group() {
    let svg = render(
        "mermaid",
        "flowchart TD\n\
         Hub[Hub]\n\
         subgraph A [First group]\n\
           A1 --> A2\n\
         end\n\
         subgraph B [Second group]\n\
           B1\n\
         end\n\
         Hub --> A\n\
         Hub --> B\n\
         A2 --> Hub\n",
    );
    assert_svg(&svg);
    for title in ["First group", "Second group"] {
        assert!(svg.contains(title), "{title}: {svg}");
    }
    // The subgraph ids make no nodes of their own.
    assert!(!svg.contains(">A<"), "{svg}");
    assert!(!svg.contains(">B<"), "{svg}");
}

#[test]
fn a_subgraph_id_wins_over_a_node_id() {
    let svg = render(
        "mermaid",
        "flowchart TD\n  X[Before]\n  subgraph X [Named group]\n    A\n  end\n  X --> C\n",
    );
    assert_svg(&svg);
    assert!(svg.contains("Named group"), "{svg}");
    assert!(!svg.contains("Before"), "{svg}");
}

#[test]
fn a_subgraph_is_named_before_it_is_declared() {
    let svg = render(
        "mermaid",
        "flowchart TD\n  A --> Later\n  subgraph Later [Declared after]\n    B\n  end\n",
    );
    assert_svg(&svg);
    assert!(svg.contains("Declared after"), "{svg}");
    assert!(!svg.contains(">Later<"), "{svg}");
}
