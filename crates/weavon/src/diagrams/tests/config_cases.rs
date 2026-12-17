use super::*;

#[test]
fn mermaid_config_sets_sequence_options() {
    let plain = render("mermaid", "sequenceDiagram\n A->>B: hi\n");
    let mirrored = render(
        "mermaid",
        "---\nconfig:\n  sequence:\n    mirrorActors: false\n---\nsequenceDiagram\n A->>B: hi\n",
    );
    assert_svg(&mirrored);
    assert_eq!(plain.matches(">A<").count(), 2, "{plain}");
    assert_eq!(mirrored.matches(">A<").count(), 1, "{mirrored}");

    let numbered = render(
        "mermaid",
        "%%{init: {\"sequence\": {\"showSequenceNumbers\": true}}}%%\nsequenceDiagram\n A->>B: hi\n",
    );
    assert_svg(&numbered);
    assert!(numbered.contains(">1. hi<"), "{numbered}");
}

#[test]
fn mermaid_theme_names_select_the_palette() {
    let plain = render("mermaid", "flowchart TD\n A --> B\n");
    let dark = render(
        "mermaid",
        "%%{init: {\"theme\": \"dark\"}}%%\nflowchart TD\n A --> B\n",
    );
    assert_svg(&dark);
    assert!(dark.contains("#1f2020"), "{dark}");
    assert!(!plain.contains("#1f2020"), "{plain}");

    // The front matter form works too.
    let forest = render(
        "mermaid",
        "---\nconfig:\n  theme: forest\n---\nflowchart TD\n A --> B\n",
    );
    assert_svg(&forest);
    assert!(forest.contains("#cde498"), "{forest}");

    // The Gantt roles follow the theme.
    let gantt = render(
        "mermaid",
        "%%{init: {\"theme\": \"dark\"}}%%\ngantt\n dateFormat YYYY-MM-DD\n section S\n A : 2024-01-01, 3d\n",
    );
    assert_svg(&gantt);
    assert!(gantt.contains("#b4ac76"), "{gantt}");

    // An unknown name keeps the default theme.
    let bogus = render(
        "mermaid",
        "%%{init: {\"theme\": \"bogus\"}}%%\nflowchart TD\n A --> B\n",
    );
    assert_svg(&bogus);
    assert!(!bogus.contains("#1f2020"), "{bogus}");
}
