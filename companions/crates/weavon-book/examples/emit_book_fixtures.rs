#[path = "../tests/common/mod.rs"]
mod common;
use common::{book, clock, fuel};
use std::{env, fs, path::Path};
use weavon_book::*;
use weavon_flow::{FlowBlock, Freshness, LayoutDocument, PageModelConfig};

fn emit(root: &Path, name: &str, s: &BookSession<MemStore>) {
    let read = |id| s.snapshot().bytes(id).unwrap();
    let l = read(LAYOUT);
    let c = read(CERTIFICATE);
    s.verify(l, c, read(SOURCE), read(FRAME), &mut fuel())
        .unwrap();
    assert_eq!(
        s.book().committed_solution(),
        &s.book().solve_cold_reference(&mut fuel()).unwrap()
    );
    fs::write(root.join(format!("{name}.layout.json")), l).unwrap();
    fs::write(root.join(format!("{name}.certificate.json")), c).unwrap();
}

fn start(input: BookInput) -> BookSession<MemStore> {
    BookSession::create(MemDisk::default(), "fixtures", input, clock, &mut fuel()).unwrap()
}

fn main() {
    let out = env::args_os().nth(1).expect("supply the output directory");
    let root = Path::new(&out);
    fs::create_dir_all(root).unwrap();
    let mut s = start(book(3, 5));
    emit(root, "multi-chapter", &s);
    s.move_chapter(0, 2, None, &mut fuel()).unwrap();
    emit(root, "after-move", &s);
    s.undo(&mut fuel()).unwrap();
    emit(root, "after-undo", &s);
    s.redo(&mut fuel()).unwrap();
    emit(root, "after-redo", &s);
    s.set_style(
        PageModelConfig {
            recto_capacity_lines: 58,
            ..Default::default()
        },
        Some(1),
        &mut fuel(),
    )
    .unwrap();
    let pending = s.pending_view(&mut fuel()).unwrap();
    let doc = LayoutDocument::from_json_verified(&pending.layout, &mut fuel()).unwrap();
    assert_eq!(doc.freshness, Freshness::Pending);
    assert!(doc.optimum_certificate_digest_sha256.is_none());
    fs::write(root.join("pending.layout.json"), pending.layout).unwrap();
    let mut mixed = book(3, 12);
    mixed.style.verso_slack_balance_weight = 1;
    for (i, b) in mixed
        .chapters
        .iter_mut()
        .flat_map(|c| &mut c.blocks)
        .enumerate()
    {
        b.base_lines = 7 + i as u32 % 6;
        b.note_lines = if i % 7 == 3 { 9 } else { 0 };
        b.floats.bottom = u64::from(i % 11 == 5);
        b.floats.page = u64::from(i == 14);
        b.continuation_lines_on_next = if i == 27 { 2 } else { 0 };
    }
    emit(root, "mixed", &start(mixed));
    let mut continuous = start(book(1, 999));
    emit(root, "continuous", &continuous);
    let mut note = FlowBlock::plain(998, 28);
    note.note_lines = 21;
    continuous
        .edit_block(0, 998, note, None, &mut fuel())
        .unwrap();
    assert_eq!(continuous.book().committed_solution().pages.len(), 1000);
    emit(root, "digit-border", &continuous);
}
