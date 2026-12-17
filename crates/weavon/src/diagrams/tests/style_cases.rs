use super::*;

#[test]
fn style_statements_color_the_nodes_and_edges() {
    let svg = render(
        "mermaid",
        "flowchart LR\n  a --> b\n  classDef hot fill:#ff0000,stroke:blue,stroke-width:3,stroke-dasharray:4 2,color:white,font-weight:bold,font-style:italic,font-size:16,opacity:0.5\n  class a hot\n  linkStyle 0 stroke:orange,stroke-width:2,opacity:0.4\n",
    );
    assert_svg(&svg);
    for expected in [
        "fill=\"#ff0000\"",
        "stroke=\"blue\"",
        "stroke-width=\"3\"",
        "stroke-dasharray=\"4 2\"",
        "fill=\"white\"",
        "font-weight=\"bold\"",
        "font-style=\"italic\"",
        "font-size=\"16\"",
        "opacity=\"0.5\"",
        "stroke=\"orange\"",
        "stroke-width=\"2\"",
        "opacity=\"0.4\"",
    ] {
        assert!(svg.contains(expected), "{expected}: {svg}");
    }

    // A value outside the allow list is not written.
    let svg = render(
        "mermaid",
        "flowchart LR\n  a --> b\n  style a fill:url(javascript:alert(1))\n",
    );
    assert_svg(&svg);
    assert!(!svg.contains("javascript"), "{svg}");
}
