//! The spaces and the padding of a line, checked against
//! <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use super::*;

fn words(line: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    for word in line.split_inclusive(' ') {
        let shown = word.trim_end();
        if !shown.is_empty() {
            inlines.push(text(shown));
        }
        if word.len() > shown.len() {
            inlines.push(Inline::Space);
        }
    }
    inlines
}

#[test]
fn a_line_does_not_start_with_a_marker_at_the_end_of_inner_inlines() {
    let mut line =
        words("one two three four five six seven eight nine ten eleven twelve thirteen four");
    line.push(Inline::Strong(words(" a -")));
    line.push(Inline::SmallCaps(words(" > ")));
    line.push(text("y"));
    assert_eq!(
        write("plain", vec![Block::Para(line)]),
        "one two three four five six seven eight nine ten eleven twelve thirteen\nfour a - > y"
    );

    let mut line = words("x x");
    line.push(Inline::Strong(words("a  -")));
    line.push(Inline::SmallCaps(words(" > ")));
    line.push(text("y"));
    assert_eq!(write("plain", vec![Block::Para(line)]), "x xa - > y");
}

#[test]
fn an_exclamation_mark_before_a_link_has_a_backslash() {
    let mut line = words("one two!");
    line.push(Inline::link(
        Attr::default(),
        vec![text("l")],
        Target::new("u", ""),
    ));
    let blocks = vec![Block::Para(line)];
    assert_eq!(write("plain", blocks.clone()), "one two\\!l");
    assert_eq!(write("markua", blocks), "one two\\![l](u)");
}
