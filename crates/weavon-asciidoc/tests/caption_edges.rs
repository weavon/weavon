//! Spaces and breaks at the edges of a caption and of a line of a line block.
//! Each compat result is the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
//! Native mode writes a caption as one title line, because Asciidoctor reads
//! a line after the title as a paragraph and `. x` as a list item.

mod support;

use support::{DIALECTS, check, from_native_block, write};
use weavon_ast::{Block, Cell, ColSpec, Inline, Pandoc, Row, Table, TableBody};
use weavon_core::WrapOption;

const IMAGE: &str = "image::a.png[alt]\n";
const TABLE: &str = "[cols=\"\",]\n|===\n|b\n|===\n";

fn figure(caption: &str) -> Pandoc {
    from_native_block(&format!(
        r#"Figure ("",[],[]) (Caption Nothing [{caption}]) [Plain [Image ("",[],[]) [Str "alt"] ("a.png","")]]"#
    ))
}

/// A table of one cell `b` with the caption of `figure(caption)`.
fn table(caption: &str) -> Pandoc {
    let mut doc = figure(caption);
    let Some(Block::Figure(figure)) = doc.blocks.pop() else {
        unreachable!("figure returns one figure");
    };
    let (_, caption, _) = *figure;
    let cell = Cell {
        content: vec![Block::Plain(vec![Inline::Str("b".into())])],
        ..Cell::default()
    };
    doc.blocks.push(Block::Table(Box::new(Table {
        caption,
        col_specs: vec![ColSpec::default()].into(),
        bodies: vec![TableBody {
            body: vec![Row {
                cells: vec![cell],
                ..Row::default()
            }],
            ..TableBody::default()
        }],
        ..Table::default()
    })));
    doc
}

fn check_modes(doc: &Pandoc, compat: &str, native: &str) {
    for format in DIALECTS {
        for (is_native, expected) in [(false, compat), (true, native)] {
            assert_eq!(
                write(doc, format, WrapOption::WrapAuto, is_native),
                expected,
                "{format}, native: {is_native}"
            );
        }
    }
}

#[test]
fn caption_edges() {
    // The caption, then the figure title and the table title in compat mode,
    // then the title in native mode.
    for (caption, figure_title, table_title, native_title) in [
        (r#"Plain [Space,Str "x"]"#, ". x\n", ". x\n", ".x\n"),
        (r#"Plain [SoftBreak,Str "x"]"#, ". x\n", ". x\n", ".x\n"),
        (
            r#"Plain [LineBreak,Str "x"]"#,
            ". +\nx\n",
            ". +\nx\n",
            ".x\n",
        ),
        (r#"Plain [Str "x",Space]"#, ".x \n", ".x\n", ".x\n"),
        (r#"Plain [Str "x",SoftBreak]"#, ".x \n", ".x\n", ".x\n"),
        (r#"Plain [Str "x",LineBreak]"#, ".x +\n", ".x +\n", ".x\n"),
        (
            r#"Plain [Space,Space,Str "x",Space,Space]"#,
            ".  x  \n",
            ". x\n",
            ".x\n",
        ),
        (
            r#"Plain [Space,LineBreak,Space,Str "y"]"#,
            ".  +\n y\n",
            ".  +\ny\n",
            ".y\n",
        ),
        (
            r#"Plain [Str "x"],Plain [Str "y"]"#,
            ".x +\ny\n",
            ".x +\ny\n",
            ".x y\n",
        ),
        (
            r#"Plain [Str "x",Space],Plain [Space,Str "y"]"#,
            ".x +\ny\n",
            ".x +\ny\n",
            ".x y\n",
        ),
        (
            r#"Plain [Str "x",LineBreak],Plain [Str "y"]"#,
            ".x +\n +\ny\n",
            ".x +\n +\ny\n",
            ".x y\n",
        ),
        (r#"Plain [Str "x"],Plain []"#, ".x +\n", ".x +\n", ".x\n"),
        (r#"Plain []"#, ".\n", "", ""),
    ] {
        check_modes(
            &figure(caption),
            &format!("{figure_title}{IMAGE}"),
            &format!("{native_title}{IMAGE}"),
        );
        check_modes(
            &table(caption),
            &format!("{table_title}{TABLE}"),
            &format!("{native_title}{TABLE}"),
        );
    }
}

#[test]
fn a_long_table_caption_wraps_in_compat_mode() {
    let caption =
        r#"Plain [Str "aaaa",Space,Str "bbbb",Space,Str "cccc",Space,Str "dddd",Space,Str "eeee"]"#;
    check_modes(
        &table(caption),
        &format!(".aaaa bbbb cccc dddd\neeee\n{TABLE}"),
        &format!(".aaaa bbbb cccc dddd eeee\n{TABLE}"),
    );
}

#[test]
fn a_hard_break_ends_a_line_of_a_line_block() {
    for (lines, expected) in [
        (r#"[Str "x",LineBreak],[Str "b"]"#, "x +\nb"),
        (r#"[Str "a"],[Str "x",LineBreak]"#, "a\nx +"),
        (r#"[Str "x",LineBreak],[],[Str "b"]"#, "x +\n\nb"),
        (r#"[Str "x",LineBreak,LineBreak],[Str "b"]"#, "x +\n +\nb"),
        (r#"[Str "x",LineBreak,Space],[Str "b"]"#, "x +\n \nb"),
    ] {
        check(
            &from_native_block(&format!("LineBlock [{lines}]")),
            WrapOption::WrapAuto,
            &format!("[verse]\n--\n{expected}\n--\n"),
        );
    }
    // Native mode keeps the hard break inside the marks, where it ends the
    // line. Asciidoctor prints the ` +` of `_x +_` as text.
    check_modes(
        &from_native_block(r#"LineBlock [[Emph [Str "x",LineBreak]],[Str "b"]]"#),
        "[verse]\n--\n_x +_\nb\n--\n",
        "[verse]\n--\n__x +\n__\nb\n--\n",
    );
}
