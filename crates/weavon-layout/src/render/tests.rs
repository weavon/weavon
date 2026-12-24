use crate::{
    Doc, blankline, cr, hang, hcat, lblock, link, literal, nest, rblock, space, steps, vfill,
};

/// Lays out `shape` with 1,000 to 8,000 parts. Twice the parts must give at
/// most 2.1 times the items that the layout reads or moves.
fn assert_render_is_linear(name: &str, shape: fn(usize) -> Doc) {
    let counts = [1_000, 2_000, 4_000, 8_000].map(|parts| {
        let doc = shape(parts);
        steps::of(|| assert!(!doc.render_ansi(Some(72)).is_empty()))
    });
    for pair in counts.windows(2) {
        assert!(
            pair[1] * 10 <= pair[0] * 21,
            "{name}: twice the parts gives {:.2} times the steps, {counts:?}",
            pair[1] as f64 / pair[0] as f64
        );
    }
}

fn list_item() -> Doc {
    let body = literal("Open the valve.");
    hang(2, rblock(1, literal("•")) + space(), body) + blankline()
}

fn table_row() -> Doc {
    lblock(8, literal("Pump")) + vfill(" ") + lblock(8, literal("P-100")) + cr()
}

#[test]
fn lists_render_in_linear_steps() {
    assert_render_is_linear("list items", |parts| hcat((0..parts).map(|_| list_item())));
}

#[test]
fn tables_render_in_linear_steps() {
    assert_render_is_linear("table rows", |parts| hcat((0..parts).map(|_| table_row())));
}

#[test]
fn nested_lists_and_tables_render_in_linear_steps() {
    assert_render_is_linear("lists and tables in an indent", |parts| {
        nest(2, hcat((0..parts).map(|_| list_item() + table_row())))
    });
}

#[test]
fn links_in_a_link_render_in_linear_steps() {
    assert_render_is_linear("links in a link", |parts| {
        link(
            "outer",
            hcat((0..parts).map(|_| link("inner", literal("a")) + space())),
        )
    });
}
