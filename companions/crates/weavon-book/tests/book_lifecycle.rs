mod common;
#[path = "common/frame.rs"]
mod frame;
use common::{book, clock, fuel};
use weavon_base::{Fuel, hash::Sha256};
use weavon_book::*;
use weavon_change_set::Store;
use weavon_flow::{EditClass, FlowBlock, Freshness, LayoutDocument, PageModelConfig};

fn start(input: BookInput) -> BookSession<MemStore> {
    let s = BookSession::create(MemDisk::default(), "book", input, clock, &mut fuel()).unwrap();
    check(&s);
    s
}

fn check<S: Store>(s: &BookSession<S>) {
    let cold = s.book().solve_cold_reference(&mut fuel()).unwrap();
    assert_eq!(s.book().committed_solution(), &cold);
    let read = |name| s.snapshot().bytes(name).unwrap();
    let layout =
        LayoutDocument::from_json_verified(std::str::from_utf8(read(LAYOUT)).unwrap(), &mut fuel())
            .unwrap();
    assert_eq!(layout.generation, s.generation());
    assert_eq!(layout.freshness, Freshness::Exact);
    assert_eq!(layout.frame_digest_sha256, Sha256::digest(read(FRAME)));
    assert_eq!(layout.source_digest_sha256, Sha256::digest(read(SOURCE)));
    frame::check(s, &cold);
    let reported = layout;
    let layout = s.full_layout(&mut fuel()).unwrap();
    assert_eq!(reported.page_count, cold.pages.len() as u64);
    assert_eq!(reported.book_state, layout.book_state);
    assert_eq!(reported.pages.first(), layout.pages.first());
    assert_eq!(reported.pages.last(), layout.pages.last());
    assert_eq!(layout.pages.len(), cold.pages.len());
    for (p, w) in cold.pages.iter().zip(&layout.pages) {
        assert_eq!(
            (p.page, p.line_count, p.boundary_in, p.boundary_out),
            (w.page, w.line_count, w.boundary_in, w.boundary_out)
        );
    }
    let v = s.viewport().unwrap();
    assert_eq!(v.generation, s.generation());
    assert!(!v.bytes.is_empty());
    let at = v.pages[0].page as usize - 1;
    assert_eq!(v.pages, &cold.pages[at..at + v.pages.len()]);
    s.verify(
        read(LAYOUT),
        read(CERTIFICATE),
        read(SOURCE),
        read(FRAME),
        &mut fuel(),
    )
    .unwrap();
}

#[test]
fn move_undo_redo_and_branch() {
    let mut s = start(book(3, 4));
    let base = s.snapshot().clone();
    let mut p = s.move_chapter(0, 2, Some(1), &mut fuel()).unwrap();
    assert_eq!(p.freshness, Freshness::Pending);
    for _ in 0..10000 {
        if p.freshness == Freshness::Exact {
            break;
        }
        assert_eq!(&base, s.snapshot());
        let next = s.continue_pending(1, &mut fuel()).unwrap();
        assert!(next.steps > p.steps || next.freshness == Freshness::Exact);
        p = next;
    }
    assert_eq!(p.freshness, Freshness::Exact);
    check(&s);
    let moved = s.snapshot().clone();
    assert_ne!(base.bytes(FRAME), moved.bytes(FRAME));
    assert_eq!(s.book().island_snapshots()[2].island_id, "isl_0");
    s.undo(&mut fuel()).unwrap();
    check(&s);
    assert_eq!(s.generation(), base.generation() + 2);
    for name in [SOURCE, FRAME] {
        assert_eq!(s.snapshot().bytes(name), base.bytes(name));
    }
    s.redo(&mut fuel()).unwrap();
    check(&s);
    assert_eq!(s.generation(), base.generation() + 3);
    for name in [SOURCE, FRAME] {
        assert_eq!(s.snapshot().bytes(name), moved.bytes(name));
    }
    s.undo(&mut fuel()).unwrap();
    check(&s);
    s.edit_block(0, 2, FlowBlock::plain(2, 31), None, &mut fuel())
        .unwrap();
    check(&s);
    assert_eq!(s.redo(&mut fuel()), Err(Error::NoHistory));
}

#[test]
fn supersession_retains_the_exact_spread_and_rejects_old_jobs() {
    let mut s = start(book(3, 5));
    let before = s.snapshot().clone();
    let old = s
        .edit_block(0, 0, FlowBlock::plain(0, 30), Some(0), &mut fuel())
        .unwrap();
    let view = s.pending_view(&mut fuel()).unwrap();
    let doc = LayoutDocument::from_json_verified(&view.layout, &mut fuel()).unwrap();
    assert_eq!((doc.generation, view.stale_generation), (2, 1));
    assert_eq!(doc.source_digest_sha256, Sha256::digest(&view.source));
    assert_eq!(doc.freshness, Freshness::Pending);
    assert_eq!(doc.optimum_certificate_digest_sha256, None);
    assert!(!view.layout.contains("cost_certificate"));
    assert_eq!(s.spread(5).unwrap().generation, 1);
    let new = s.move_chapter(2, 0, Some(0), &mut fuel()).unwrap();
    let moved = s.pending_view(&mut fuel()).unwrap();
    assert_ne!(old.id, new.id);
    assert_eq!(
        s.continue_job(old.id, 10000, &mut fuel()),
        Err(Error::Superseded)
    );
    assert_eq!(s.pending(), Some(new));
    assert_eq!(s.snapshot(), &before);
    let spread = s.jump_to_page(5, &mut fuel()).unwrap();
    assert_eq!((spread.pages[0].page, spread.pages[1].page), (4, 5));
    assert_eq!(spread.generation, 2);
    assert_eq!(s.snapshot().bytes(SOURCE).unwrap(), moved.source);
    assert_eq!(
        s.continue_job(new.id, 1, &mut fuel()),
        Err(Error::Superseded)
    );
    check(&s);
}

#[test]
fn jump_and_type_resolves_new_page_coordinates_and_undo_is_atomic() {
    let mut s = start(book(3, 8));
    let base = s.snapshot().clone();
    let style = PageModelConfig {
        recto_capacity_lines: 60,
        verso_capacity_lines: 60,
        ..Default::default()
    };
    let p = s.set_style(style, Some(1), &mut fuel()).unwrap();
    assert_eq!(p.freshness, Freshness::Pending);
    let change = FlowBlock::plain(8, 29);
    let q = s.jump_and_edit(5, 0, change.clone(), &mut fuel()).unwrap();
    assert_eq!(q.freshness, Freshness::Exact);
    assert_eq!(s.generation(), 2);
    assert_eq!(s.book().config(), &style);
    assert_eq!(s.book().chapter_blocks(1).unwrap()[0], change);
    assert_eq!(s.viewport().unwrap().pages[1].page, 5);
    check(&s);
    let combined = s.snapshot().clone();
    s.undo(&mut fuel()).unwrap();
    check(&s);
    assert_eq!(s.snapshot().bytes(SOURCE), base.bytes(SOURCE));
    s.redo(&mut fuel()).unwrap();
    check(&s);
    assert_eq!(s.snapshot().bytes(SOURCE), combined.bytes(SOURCE));
}

#[test]
fn style_advances_one_step_at_a_time() {
    let mut s = start(book(2, 3));
    let style = PageModelConfig {
        recto_capacity_lines: 60,
        verso_capacity_lines: 60,
        ..Default::default()
    };
    let mut p = s.set_style(style, Some(0), &mut fuel()).unwrap();
    for _ in 0..10000 {
        let next = s.continue_pending(1, &mut fuel()).unwrap();
        assert_eq!(p.id, next.id);
        if next.freshness == Freshness::Exact {
            break;
        }
        assert_eq!(next.steps, p.steps + 1);
        assert_eq!(s.generation(), 1);
        p = next;
    }
    assert_eq!(s.generation(), 2);
    assert_eq!(s.book().committed_solution().pages.len(), 4);
    check(&s);
}

#[test]
fn continuous_island_note_edits_cross_every_digit_border() {
    for border in [10usize, 100, 1000] {
        let mut input = book(1, border - 1);
        input.style.page_number_extra_slots_by_digits = [0, 1, 2, 3, 3, 3];
        let mut s = start(input);
        let mut b = FlowBlock::plain((border - 2) as u64, 28);
        b.note_lines = 21;
        let p = s
            .edit_block(0, border - 2, b, Some(1), &mut fuel())
            .unwrap();
        assert_eq!(p.freshness, Freshness::Pending);
        s.jump_to_page(border as u64, &mut fuel()).unwrap();
        assert_eq!(s.book().island_snapshots().len(), 1);
        assert_eq!(
            s.book().width_cuts().last().unwrap().cut_page,
            border as u64
        );
        assert_eq!(s.book().committed_solution().pages.len(), border);
        check(&s);
        s.undo(&mut fuel()).unwrap();
        assert!(
            s.book()
                .width_cuts()
                .iter()
                .all(|cut| cut.cut_page < border as u64)
        );
        check(&s);
        s.redo(&mut fuel()).unwrap();
        check(&s);
    }
}

#[test]
fn invalid_input_and_fuel_do_not_advance_the_pointer() {
    let mut s = start(book(2, 6));
    let before = s.snapshot().clone();
    assert!(
        s.edit_block(1, 2, FlowBlock::plain(8, 50), None, &mut fuel())
            .is_err()
    );
    assert!(
        s.edit_block(0, 1, FlowBlock::plain(1, 31), None, &mut Fuel::new(0, 0, 1))
            .is_err()
    );
    assert!(
        s.set_style(
            PageModelConfig {
                line_height_sp: weavon_flow::Sp(0),
                ..Default::default()
            },
            None,
            &mut fuel()
        )
        .is_err()
    );
    assert!(s.move_chapter(2, 0, None, &mut fuel()).is_err());
    assert!(s.jump_to_page(0, &mut fuel()).is_err());
    assert!(
        s.jump_and_edit(1, usize::MAX, FlowBlock::plain(1, 30), &mut fuel())
            .is_err()
    );
    assert_eq!(s.undo(&mut fuel()), Err(Error::NoHistory));
    assert_eq!(s.snapshot(), &before);
    check(&s);
}

#[test]
fn continuous_section_moves_preserve_references_in_both_directions() {
    let mut input = book(1, 10);
    input.chapters[0].blocks[0]
        .cross_refs
        .push(weavon_flow::CrossRefSpec {
            target_id: 7,
            extra_lines_by_digits: [0, 2, 3, 4, 5, 6],
        });
    input.chapters[0].blocks[5].target_id = Some(7);
    let mut s = start(input);
    let source = s.snapshot().clone();
    s.move_section(4..6, 8, &mut fuel()).unwrap();
    check(&s);
    assert_eq!(s.book().committed_solution().target_digits[&7], 2);
    assert_eq!(s.book().chapter_blocks(0).unwrap()[9].id, 5);
    let moved = s.snapshot().clone();
    let mut s = BookSession::recover(s.into_store(), "book", clock, &mut fuel()).unwrap();
    s.undo(&mut fuel()).unwrap();
    check(&s);
    assert_eq!(s.snapshot().bytes(SOURCE), source.bytes(SOURCE));
    s.redo(&mut fuel()).unwrap();
    check(&s);
    assert_eq!(s.snapshot().bytes(SOURCE), moved.bytes(SOURCE));
}

#[test]
fn interrupted_resume_cannot_publish_incomplete_pages() {
    let mut s = start(book(3, 10));
    let before = s.snapshot().clone();
    let p = s
        .edit_block(1, 4, FlowBlock::plain(14, 32), Some(0), &mut fuel())
        .unwrap();
    assert_eq!(p.freshness, Freshness::Pending);
    assert!(
        s.continue_job(p.id, 1000, &mut Fuel::new(0, 1, 32))
            .is_err()
    );
    assert_eq!(s.snapshot(), &before);
    let restored = BookSession::recover(s.into_store(), "book", clock, &mut fuel()).unwrap();
    assert_eq!(restored.snapshot(), &before);
    assert_eq!(restored.pending(), None);
    check(&restored);
}

#[test]
fn layout_reports_book_ends_and_pins_every_interior_page() {
    let s =
        BookSession::create(MemDisk::default(), "book", book(3, 10), clock, &mut fuel()).unwrap();
    let read = |id| s.snapshot().bytes(id).unwrap();
    let layout =
        LayoutDocument::from_json_verified(std::str::from_utf8(read(LAYOUT)).unwrap(), &mut fuel())
            .unwrap();
    assert_eq!(
        layout.pages.iter().map(|p| p.page).collect::<Vec<_>>(),
        [1, 30]
    );
    let mut frame = read(FRAME).to_vec();
    let middle = frame.len() / 2;
    frame[middle] ^= 1;
    assert!(
        s.verify(
            read(LAYOUT),
            read(CERTIFICATE),
            read(SOURCE),
            &frame,
            &mut fuel()
        )
        .is_err()
    );
}

#[test]
fn recovery_keeps_block_ids_across_gaps_and_overflow() {
    let mut input = book(2, 6);
    let blocks = &mut input.chapters[0].blocks;
    for (b, id) in blocks
        .iter_mut()
        .zip([u64::MAX - 1, u64::MAX, 0, 1, 17, 18])
    {
        b.id = id;
    }
    blocks[1].floats.margin = 1;
    blocks[3].note_lines = 4;
    blocks[5].break_after_penalty = 18;
    blocks[5].continuation_lines_on_next = 2;
    let original = input.clone();
    let s = start(input);
    let s = BookSession::recover(s.into_store(), "book", clock, &mut fuel()).unwrap();
    for (i, chapter) in original.chapters.iter().enumerate() {
        assert_eq!(s.book().chapter_blocks(i), Some(chapter.blocks.as_slice()));
    }
    check(&s);
}

#[test]
fn an_undo_step_reports_the_class_and_the_deadline_of_its_edit() {
    let mut s = start(book(3, 4));
    let style = PageModelConfig {
        recto_capacity_lines: 48,
        ..Default::default()
    };
    s.edit_block(0, 0, FlowBlock::plain(0, 30), None, &mut fuel())
        .unwrap();
    s.set_style(style, None, &mut fuel()).unwrap();
    s.move_chapter(0, 2, None, &mut fuel()).unwrap();
    let class = |s: &BookSession<MemStore>| {
        let layout = std::str::from_utf8(s.snapshot().bytes(LAYOUT).unwrap()).unwrap();
        let timing = LayoutDocument::from_json_verified(layout, &mut fuel())
            .unwrap()
            .timing;
        (timing.edit_class, timing.deadline_ms)
    };
    let mut expected = [
        (EditClass::ChapterMove, Some(250.0)),
        (EditClass::GlobalStyle, Some(250.0)),
        (EditClass::LocalEdit, Some(16.0)),
    ];
    for wanted in expected {
        s.undo(&mut fuel()).unwrap();
        assert_eq!(class(&s), wanted);
    }
    expected.reverse();
    for wanted in expected {
        s.redo(&mut fuel()).unwrap();
        assert_eq!(class(&s), wanted);
    }
}

#[test]
fn a_section_move_counts_solver_steps() {
    let mut s = start(book(1, 10));
    let p = s.move_section(4..6, 8, &mut fuel()).unwrap();
    let chapter = weavon_flow::ChapterInput {
        island_id: "isl_0".into(),
        chapter_ref: "0".into(),
        blocks: s.book().chapter_blocks(0).unwrap().to_vec(),
    };
    let (_, report) = weavon_flow::IncrementalBook::new_with_report(
        vec![chapter],
        *s.book().config(),
        1,
        &mut fuel(),
    )
    .unwrap();
    assert_eq!(p.steps, report.steps_executed);
}

#[test]
fn failed_edits_do_not_use_up_tickets() {
    let mut s = start(book(2, 6));
    let mut starved = Fuel::new(0, 0, 1);
    for _ in 0..3 {
        assert!(s.undo(&mut fuel()).is_err());
        assert!(s.move_chapter(5, 0, None, &mut fuel()).is_err());
        let tall = FlowBlock::plain(1, 500);
        assert!(s.edit_block(0, 1, tall.clone(), None, &mut fuel()).is_err());
        assert!(s.edit_block(9, 0, tall, None, &mut fuel()).is_err());
        assert!(s.set_style(*s.book().config(), None, &mut starved).is_err());
        assert!(s.move_section(0..1, 1, &mut fuel()).is_err());
    }
    let p = s
        .edit_block(0, 1, FlowBlock::plain(1, 30), None, &mut fuel())
        .unwrap();
    assert_eq!((p.id.generation, p.id.ticket), (2, 2));
}
