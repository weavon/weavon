use super::*;

#[test]
fn d2_container_direction_is_not_a_node() {
    let svg = render("d2", "outer: {\n  direction: right\n  a -> b\n}\n");
    assert_svg(&svg);
    assert!(svg.contains(">outer<"), "{svg}");
    assert!(!svg.contains(">direction<"), "{svg}");
    assert!(!svg.contains(">right<"), "{svg}");
    assert!(fallback_messages("d2", "outer: {\n  direction: right\n  a -> b\n}\n").is_empty());
}

#[test]
fn d2_unknown_values_warn_and_keep_the_fallback() {
    let unknown_shape = "a.shape: star\na\n";
    assert_eq!(render("d2", unknown_shape), render("d2", "a\n"));
    assert_eq!(
        fallback_messages("d2", unknown_shape),
        ["the d2 diagram draws the shape 'star' as a box"]
    );

    let unknown_direction = "direction: diagonal\na -> b\n";
    assert_eq!(drawing("d2", unknown_direction), drawing("d2", "a -> b\n"));
    assert_ne!(
        drawing("d2", unknown_direction),
        drawing("d2", "direction: up\na -> b\n")
    );
    assert_eq!(
        fallback_messages("d2", unknown_direction),
        ["the d2 diagram draws the direction 'diagonal' top-down"]
    );

    // A container direction is validated even though the drawing uses one
    // direction for the whole diagram.
    assert_eq!(
        fallback_messages("d2", "outer: {\n  direction: sideways\n  a -> b\n}\n"),
        ["the d2 diagram draws the direction 'sideways' top-down"]
    );
}

#[test]
fn d2_known_values_and_repeated_unknown_values() {
    for source in [
        "direction: down\na -> b\n",
        "direction: right\na -> b\n",
        "direction: left\na -> b\n",
        "direction: up\na -> b\n",
        "a.shape: circle\n",
        "a.shape: stored_data\n",
    ] {
        assert!(
            fallback_messages("d2", source).is_empty(),
            "{source:?}: {:?}",
            fallback_messages("d2", source)
        );
    }
    assert_eq!(
        fallback_messages("d2", "a.shape: star\nb.shape: star\nc.shape: star\n"),
        ["the d2 diagram draws the shape 'star' as a box"]
    );
}
