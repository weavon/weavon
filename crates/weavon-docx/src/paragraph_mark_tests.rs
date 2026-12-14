//! Tracked paragraph marks that the chosen changes remove: a deleted mark with
//! `--track-changes=accept` and an inserted mark with `reject`. Each expected
//! shape is the output of Pandoc for the same body. An empty list paragraph,
//! which such a mark can leave, gives an empty item.

use weavon_ast::{Block, Inline};
use weavon_core::shared::stringify;
use weavon_core::{CompatMode, Context, ReaderOptions, TrackChanges};

use crate::reader_tests::{Parts, docx};

const STYLES: &str = concat!(
    r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/></w:style>"#,
);
const NUMBERING: &str = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="*"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>"#;
const TABLE: &str = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>T</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;

fn para(kind: &str, mark: &str, runs: &str) -> String {
    let style = match kind {
        "h" => r#"<w:pStyle w:val="Heading2"/>"#,
        "l" => r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
        _ => "",
    };
    let mark = if mark.is_empty() {
        String::new()
    } else {
        format!(r#"<w:rPr><w:{mark} w:id="9" w:author="Ann"/></w:rPr>"#)
    };
    format!("<w:p><w:pPr>{style}{mark}</w:pPr>{runs}</w:p>")
}

fn text(value: &str) -> String {
    format!(r#"<w:r><w:t xml:space="preserve">{value}</w:t></w:r>"#)
}

fn inserted(value: &str) -> String {
    format!(r#"<w:ins w:id="8" w:author="Ann">{}</w:ins>"#, text(value))
}

fn shape(blocks: &[Block]) -> String {
    let one = |block: &Block| match block {
        Block::Header(h) => format!("H{}#{}[{}]", h.0, h.1.id, text_keeping_spaces(&h.2)),
        Block::Para(inlines) | Block::Plain(inlines) => {
            format!("P[{}]", text_keeping_spaces(inlines))
        }
        Block::BulletList(items) => {
            let items: Vec<String> = items.iter().map(|item| shape(item)).collect();
            format!("UL({})", items.join("|"))
        }
        Block::Table(table) => {
            let cells: Vec<String> = table
                .bodies
                .iter()
                .flat_map(|body| &body.body)
                .flat_map(|row| &row.cells)
                .map(|cell| shape(&cell.content))
                .collect();
            format!("Table({})", cells.join(","))
        }
        other => format!("{other:?}"),
    };
    blocks.iter().map(one).collect::<Vec<_>>().join(" ")
}

fn text_keeping_spaces(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Space => " ".to_owned(),
            Inline::Note(blocks) => format!("N({})", shape(blocks)),
            other => stringify(std::slice::from_ref(other)).into_string(),
        })
        .collect()
}

fn read(body: &[String], track_changes: TrackChanges, mode: CompatMode) -> String {
    shape(&read_blocks(body, track_changes, mode))
}

fn read_blocks(body: &[String], track_changes: TrackChanges, mode: CompatMode) -> Vec<Block> {
    read_with_footnotes(body, "", track_changes, mode)
}

fn read_with_footnotes(
    body: &[String],
    footnotes: &str,
    track_changes: TrackChanges,
    mode: CompatMode,
) -> Vec<Block> {
    let parts = Parts {
        styles: STYLES,
        numbering: NUMBERING,
        footnotes,
        ..Parts::default()
    };
    let mut options = ReaderOptions::default();
    options.track_changes = track_changes;
    let doc = crate::oracle_dump::read_docx(
        &docx(&body.concat(), &parts),
        &options,
        &mut Context::pure().with_compat(mode),
    )
    .unwrap();
    doc.blocks
}

#[test]
fn compat_moves_the_text_of_a_removed_mark_to_the_next_paragraph_that_is_not_a_heading() {
    let (a, b, c) = (text("A"), text("B"), text("C"));
    let accept = TrackChanges::AcceptChanges;
    let reject = TrackChanges::RejectChanges;
    let cases = [
        (
            accept,
            vec![para("p", "del", &a), para("p", "", &b)],
            "P[A B]",
        ),
        (
            accept,
            vec![para("p", "del", &a), para("h", "", &b)],
            "H2#b[B]",
        ),
        (
            accept,
            vec![para("p", "del", &a), para("h", "", &b), para("p", "", &c)],
            "H2#b[B] P[A C]",
        ),
        (
            accept,
            vec![
                para("p", "del", &a),
                para("h", "del", &b),
                para("p", "", &c),
            ],
            "H2#b[B] P[A C]",
        ),
        (
            accept,
            vec![para("h", "del", &a), para("p", "", &b)],
            "H2#a[A] P[B]",
        ),
        (
            accept,
            vec![
                para("p", "del", &a),
                para("p", "del", &b),
                para("p", "", &c),
            ],
            "P[A B C]",
        ),
        (
            accept,
            vec![para("p", "", &a), para("p", "del", &b)],
            "P[A]",
        ),
        (
            accept,
            vec![para("p", "del", &a), para("l", "", &b)],
            "UL(P[A B])",
        ),
        (
            accept,
            vec![para("l", "", &a), para("l", "del", &b), para("p", "", &c)],
            "UL(P[A]|) P[B C]",
        ),
        (
            accept,
            vec![para("l", "del", &a), para("l", "", &b)],
            "UL(|P[A B])",
        ),
        (
            accept,
            vec![para("p", "del", &a), TABLE.to_owned(), para("p", "", &b)],
            "Table(P[A T]) P[B]",
        ),
        (
            accept,
            vec![para("p", "del", &a), para("p", "", "")],
            "P[A ]",
        ),
        (
            reject,
            vec![para("p", "ins", &a), para("p", "", &b)],
            "P[A B]",
        ),
        (
            reject,
            vec![para("p", "ins", &inserted("A")), para("p", "", &b)],
            "P[B]",
        ),
        (
            reject,
            vec![para("h", "ins", &inserted("A")), para("p", "", &b)],
            "H2#section[] P[B]",
        ),
        (
            reject,
            vec![para("h", "ins", &inserted("A")), para("l", "", &b)],
            "H2#section[] UL(P[B])",
        ),
        (
            reject,
            vec![para("p", "ins", &a), para("h", "", &b)],
            "H2#b[B]",
        ),
        (
            reject,
            vec![para("l", "", &a), para("l", "ins", &inserted("B"))],
            "UL(P[A]|)",
        ),
    ];
    let mut failures = Vec::new();
    for (index, (track_changes, body, want)) in cases.iter().enumerate() {
        let got = read(body, *track_changes, CompatMode::Pandoc3_14);
        if got != *want {
            failures.push(format!("case {index}: want {want}, got {got}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

fn reference(id: usize) -> String {
    format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#)
}

#[test]
fn compat_keeps_the_text_of_a_removed_mark_in_its_note() {
    let (a, b, c) = (text("A"), text("B"), text("C"));
    let (n, n1, n2) = (text("N"), text("N1"), text("N2"));
    let a_note = || {
        [
            para("p", "", &format!("{a}{}", reference(1))),
            para("p", "", &b),
        ]
    };
    let moved_body = || {
        vec![
            para("p", "del", &a),
            para("p", "", &format!("{b}{}", reference(1))),
            para("p", "", &c),
        ]
    };
    let accept = TrackChanges::AcceptChanges;
    let cases = [
        (
            accept,
            a_note().to_vec(),
            vec![vec![para("p", "del", &n)]],
            "P[AN(P[N])] P[B]",
        ),
        (
            TrackChanges::RejectChanges,
            a_note().to_vec(),
            vec![vec![para("p", "ins", &n)]],
            "P[AN(P[N])] P[B]",
        ),
        (
            accept,
            a_note().to_vec(),
            vec![vec![para("p", "del", &n1), para("p", "", &n2)]],
            "P[AN(P[N1 N2])] P[B]",
        ),
        (
            accept,
            a_note().to_vec(),
            vec![vec![para("p", "", &n1), para("p", "del", &n2)]],
            "P[AN(P[N1] P[N2])] P[B]",
        ),
        (
            accept,
            a_note().to_vec(),
            vec![vec![para("p", "del", &n), para("h", "", &text("H"))]],
            "P[AN(H2#h[H] P[N])] P[B]",
        ),
        (
            accept,
            moved_body(),
            vec![vec![para("p", "", &n1), para("p", "", &n2)]],
            "P[A BN(P[N1] P[N2])] P[C]",
        ),
        (
            accept,
            moved_body(),
            vec![vec![para("p", "del", &n)]],
            "P[A BN(P[N])] P[C]",
        ),
        (
            accept,
            vec![
                para("p", "", &format!("{a}{}", reference(1))),
                para("p", "", &format!("{b}{}", reference(2))),
                para("p", "", &c),
            ],
            vec![vec![para("p", "del", &n1)], vec![para("p", "", &n2)]],
            "P[AN(P[N1])] P[BN(P[N2])] P[C]",
        ),
    ];
    let mut failures = Vec::new();
    for (index, (track_changes, body, notes, want)) in cases.iter().enumerate() {
        let footnotes: String = notes
            .iter()
            .enumerate()
            .map(|(id, paras)| {
                format!(
                    r#"<w:footnote w:id="{}">{}</w:footnote>"#,
                    id + 1,
                    paras.concat()
                )
            })
            .collect();
        let blocks = read_with_footnotes(body, &footnotes, *track_changes, CompatMode::Pandoc3_14);
        let got = shape(&blocks);
        if got != *want {
            failures.push(format!("case {index}: want {want}, got {got}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn native_mode_keeps_the_text_of_a_removed_mark_before_a_heading() {
    let body = [para("p", "del", &text("A")), para("h", "", &text("B"))];
    assert_eq!(
        read(&body, TrackChanges::AcceptChanges, CompatMode::Native),
        "P[A] H2#b[B]"
    );
}

#[test]
fn an_empty_list_paragraph_gives_an_empty_item() {
    let (a, b) = (text("A"), text("B"));
    let cases = [
        (
            vec![para("l", "", &a), para("l", "", ""), para("p", "", &b)],
            "UL(P[A]|) P[B]",
        ),
        (vec![para("l", "", ""), para("l", "", &a)], "UL(|P[A])"),
        (
            vec![para("l", "", &a), para("l", "", &text(" "))],
            "UL(P[A]|)",
        ),
    ];
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        for (body, want) in &cases {
            assert_eq!(
                read(body, TrackChanges::AcceptChanges, mode),
                *want,
                "{mode:?}"
            );
        }
    }
}

fn mark_spans(blocks: &[Block]) -> Vec<Vec<String>> {
    let classes = |inlines: &[Inline]| {
        inlines
            .iter()
            .filter_map(|inline| match inline {
                Inline::Span(span) => Some(span.0.classes.join(" ")),
                _ => None,
            })
            .filter(|class| class.starts_with("paragraph-"))
            .collect()
    };
    blocks
        .iter()
        .map(|block| match block {
            Block::Header(h) => classes(&h.2),
            Block::Para(inlines) | Block::Plain(inlines) => classes(inlines),
            _ => Vec::new(),
        })
        .collect()
}

#[test]
fn compat_gives_no_paragraph_mark_span_on_a_heading() {
    for (mark, class) in [
        ("ins", "paragraph-insertion"),
        ("del", "paragraph-deletion"),
    ] {
        let body = [para("h", mark, &text("A")), para("p", mark, &text("B"))];
        let blocks = read_blocks(&body, TrackChanges::AllChanges, CompatMode::Pandoc3_14);
        assert_eq!(
            mark_spans(&blocks),
            [vec![], vec![class.to_owned()]],
            "{mark}"
        );
    }
}
