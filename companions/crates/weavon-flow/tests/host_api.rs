use weavon_flow::{
    ChapterInput, FlowBlock, FlowError, Freshness, IncrementalBook, PageDpState, PageModelConfig,
};

mod fixtures;
use fixtures::{book, chapters, fuel};

type TestResult = Result<(), FlowError>;

#[test]
fn a_pending_book_has_no_copy_and_no_bounds() -> TestResult {
    let mut book = book(3, 6, 1)?;
    let report = book.apply_local_edit(1, 0, FlowBlock::plain(6, 20), Some(0), &mut fuel())?;
    assert_eq!(report.freshness, Freshness::Pending);
    assert!(book.clone_metered(&mut fuel()).is_err());
    assert!(book.completion_bounds(&mut fuel()).is_err());
    book.continue_recompute(None, &mut fuel())?;
    assert!(book.clone_metered(&mut fuel()).is_ok());
    assert!(book.completion_bounds(&mut fuel()).is_ok());
    Ok(())
}

#[test]
fn cleared_history_leaves_the_layout_and_later_edits_undoable() -> TestResult {
    let mut book = book(2, 8, 0)?;
    book.apply_local_edit(0, 1, FlowBlock::plain(1, 22), None, &mut fuel())?;
    let edited = book.committed_solution().clone();
    book.clear_undo_history();
    assert!(book.undo(None, &mut fuel()).is_err());
    assert_eq!(book.committed_solution(), &edited);
    book.apply_local_edit(1, 1, FlowBlock::plain(9, 22), None, &mut fuel())?;
    book.undo(None, &mut fuel())?;
    assert_eq!(book.committed_solution(), &edited);
    Ok(())
}

#[test]
fn a_reported_build_is_the_plain_build() -> TestResult {
    let input = chapters(3, 7, 1);
    let config = PageModelConfig::default();
    let plain = IncrementalBook::new(input.clone(), config, 1, &mut fuel())?;
    let (book, report) = IncrementalBook::new_with_report(input, config, 1, &mut fuel())?;
    assert_eq!(book.committed_solution(), plain.committed_solution());
    assert_eq!(report.freshness, Freshness::Exact);
    assert_eq!(
        report.page_count,
        plain.committed_solution().pages.len() as u64
    );
    assert!(report.steps_executed > 0);
    Ok(())
}

#[test]
fn completion_bounds_never_exceed_the_committed_path_and_ignore_edit_history() -> TestResult {
    let mut edited = book(4, 9, 1)?;
    for lines in [20, 11, 17] {
        edited.apply_local_edit(2, 1, FlowBlock::plain(19, lines), None, &mut fuel())?;
    }
    let input = (0..edited.chapter_count())
        .map(|c| ChapterInput {
            island_id: format!("isl_{c}"),
            chapter_ref: format!("Part {c}"),
            blocks: edited.chapter_blocks(c).unwrap_or_default().to_vec(),
        })
        .collect();
    let cold = IncrementalBook::new(input, *edited.config(), 1, &mut fuel())?;
    let bounds = [
        edited.completion_bounds(&mut fuel())?,
        cold.completion_bounds(&mut fuel())?,
    ];
    assert_eq!(bounds[0].other_widths(), bounds[1].other_widths());
    let solution = edited.committed_solution();
    let mut left = solution.total_cost;
    let (mut chapter, mut base) = (0, 0);
    for p in &solution.pages {
        if p.page == edited.island_snapshots()[chapter].exit_boundary.page {
            chapter += 1;
            base = p.start_block;
        }
        let state = PageDpState {
            boundary: p.boundary_in,
            continuation_slots: 0,
        };
        let block = p.start_block - base;
        let after = [
            bounds[0].after(chapter, block, &state)?,
            bounds[1].after(chapter, block, &state)?,
        ];
        assert_eq!(after[0], after[1]);
        assert!(after[0].is_some_and(|bound| bound <= left), "{after:?}");
        left -= p.page_cost;
    }
    assert!(bounds[0].after(9, 0, &PageDpState::flushed(1)).is_err());
    assert!(bounds[0].after(0, 10, &PageDpState::flushed(1)).is_err());
    Ok(())
}
