//! The spaces and the padding of a line, checked against
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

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

#[test]
fn table_rows_keep_the_padding_of_pandoc() {
    let row = |cells: [&str; 3]| {
        table_row(
            cells
                .iter()
                .map(|cell| match *cell {
                    "" => table_cell(vec![]),
                    cell => table_cell(vec![Block::Plain(words(cell))]),
                })
                .collect(),
        )
    };
    let table = Block::Table(Box::new(Table {
        col_specs: ([
            Alignment::AlignCenter,
            Alignment::AlignRight,
            Alignment::AlignLeft,
        ]
        .map(|align| ColSpec {
            align,
            width: ColWidth::ColWidthDefault,
        })
        .to_vec())
        .into(),
        head: TableHead {
            rows: vec![row(["head", "b", "long"])],
            ..TableHead::default()
        },
        bodies: vec![TableBody {
            body: vec![
                row(["1", "", ""]),
                row(["", "", "2"]),
                row(["x y", "22", "é"]),
                // A soft hyphen has no width, and a combining mark has a
                // width only at the start of a line.
                row(["\u{ad} z", "\u{ad} z", "\u{ad} z"]),
                row(["\u{301}e z", "\u{301}e z", "\u{301}e z"]),
                row(["\u{200b}", "\u{ad} z", ""]),
            ],
            ..TableBody::default()
        }],
        ..Table::default()
    }));
    assert_eq!(
        write("plain", vec![table.clone()]),
        concat!(
            "   head       b long\n",
            "  ------ ------ ------\n",
            "    1           \n",
            "                2\n",
            "   x y       22 é\n",
            "    \u{ad}z         \u{ad}z \u{ad}z\n",
            "   \u{301}e z     \u{301}e z  \u{301}e z\n",
            "     \u{200b}         \u{ad}z "
        )
    );
    assert_eq!(
        write("gfm", vec![table]),
        concat!(
            "| head |    b | long |\n",
            "|:----:|-----:|:-----|\n",
            "|  1   |      |      |\n",
            "|      |      | 2    |\n",
            "| x y  |   22 | é    |\n",
            "|  \u{ad} z  |    \u{ad}z | \u{ad} z   |\n",
            "| \u{301}e z  | \u{301}e z  | \u{301}e z  |\n",
            "|   \u{200b}   |    \u{ad}z |      |"
        )
    );
}
