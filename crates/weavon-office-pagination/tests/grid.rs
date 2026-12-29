#![cfg(test)]
//! A rounded line height loses the fractional part on every line.
use weavon_office_pagination::*;

#[test]
fn export_grid_preserves_sub_dot_remainders() {
    let doc = Document {
        max_pages: 2,
        section: Section {
            page: PageSetup {
                height: 500.,
                ..PageSetup::default()
            },
            ..Section::default()
        },
        blocks: (0..4)
            .map(|_| {
                Block::Paragraph(Paragraph {
                    lines: vec![Line::new(20.698)],
                    ..Paragraph::default()
                })
            })
            .collect(),
        compat: Compat::default(),
        note_separator: 0.,
    };
    let pages = paginate_on_grid(&doc, LayoutGrid::Word600Dpi).unwrap();
    let y: Vec<_> = pages[0]
        .fragments
        .iter()
        .map(|f| (f.top * 100.).round() as i64)
        .collect();
    assert_eq!(y, [0, 2064, 4140, 6204]);
}
