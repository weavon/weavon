use super::*;

#[test]
fn default_neo_palette_colors_nodes_actors_and_clusters() {
    let class = render("mermaid", "classDiagram\n  class A\n  class B\n");
    assert_svg(&class);
    for color in ["#FDF4FF", "#E879F9", "#F0FDFA", "#2DD4BF"] {
        assert!(
            class.contains(&format!("fill=\"{color}\""))
                || class.contains(&format!("stroke=\"{color}\"")),
            "{color}: {class}"
        );
    }

    let er = render("mermaid", "erDiagram\n  A ||--o{ B : on\n");
    assert_svg(&er);
    assert!(
        er.contains("fill=\"#FDF4FF\"") && er.contains("stroke=\"#E879F9\""),
        "{er}"
    );
    assert!(
        er.contains("fill=\"#F0FDFA\"") && er.contains("stroke=\"#2DD4BF\""),
        "{er}"
    );

    let sequence = render(
        "mermaid",
        "sequenceDiagram\n  participant A\n  participant B\n  A->>B: hi\n",
    );
    assert_svg(&sequence);
    assert!(
        sequence.contains("fill=\"#FDF4FF\"") && sequence.contains("stroke=\"#E879F9\""),
        "{sequence}"
    );
    assert!(
        sequence.contains("fill=\"#F0FDFA\"") && sequence.contains("stroke=\"#2DD4BF\""),
        "{sequence}"
    );

    let state = render(
        "mermaid",
        "stateDiagram-v2\n  state A {\n    [*] --> x\n  }\n  state B {\n    [*] --> y\n  }\n",
    );
    assert_svg(&state);
    assert!(
        state.contains("fill=\"#FDF4FF\"") && state.contains("stroke=\"#E879F9\""),
        "{state}"
    );
    assert!(
        state.contains("fill=\"#F0FDFA\"") && state.contains("stroke=\"#2DD4BF\""),
        "{state}"
    );

    let flow = render(
        "mermaid",
        "flowchart TD\n  subgraph G [Group]\n    a --> b\n  end\n",
    );
    assert_svg(&flow);
    assert!(
        flow.contains("fill=\"#FDF4FF\"") && flow.contains("stroke=\"#E879F9\""),
        "{flow}"
    );

    let classic = render(
        "mermaid",
        "%%{init: {\"theme\": \"default\"}}%%\nclassDiagram\n  class A\n",
    );
    assert_svg(&classic);
    assert!(!classic.contains("#FDF4FF"), "{classic}");
    assert!(classic.contains("fill=\"#ffffff\""), "{classic}");
}
