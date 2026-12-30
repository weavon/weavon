use weavon_book::{BookSession, FRAME};
use weavon_change_set::Store;
use weavon_flow::{BoundaryState, FloatQueueCounts, NoteTailState, PaginationSolution};

struct Record<'a>(&'a [u8]);

impl Record<'_> {
    fn byte(&mut self) -> u8 {
        *self.0.split_off_first().unwrap()
    }

    fn nat(&mut self) -> u128 {
        let mut value = 0;
        for shift in (0..128).step_by(7) {
            let byte = self.byte();
            value |= u128::from(byte & 127) << shift;
            if byte < 128 {
                return value;
            }
        }
        panic!("oversized frame integer")
    }

    fn queues(&mut self, q: FloatQueueCounts) {
        for count in [q.top, q.bottom, q.page, q.margin] {
            assert_eq!(self.nat(), u128::from(count));
        }
    }

    fn boundary(&mut self, expected: BoundaryState) {
        assert_eq!(self.nat(), u128::from(expected.page));
        assert_eq!(self.nat(), u128::from(expected.waiting_note_lines));
        let tails = [
            NoteTailState::None,
            NoteTailState::SplitContinued,
            NoteTailState::DeferredOverflow,
        ];
        assert_eq!(tails[usize::from(self.byte())], expected.note_tail_state);
        self.queues(expected.waiting_floats);
        assert_eq!(self.byte(), u8::from(expected.verso_slack_sp.is_some()));
        if let Some(slack) = expected.verso_slack_sp {
            assert_eq!(self.0.split_off(..8).unwrap(), slack.to_le_bytes());
        }
    }
}

pub fn check<S: Store>(s: &BookSession<S>, cold: &PaginationSolution) {
    let book = s.book();
    let config = book.config();
    let bytes = s.snapshot().bytes(FRAME).unwrap();
    let mut frame = Record(bytes.strip_prefix(b"WBK\x02").unwrap());
    for length in [cold.pages.len(), cold.target_digits.len()] {
        assert_eq!(
            frame.0.split_off(..8).unwrap(),
            (length as u64).to_le_bytes()
        );
    }
    for (id, width) in &cold.target_digits {
        assert_eq!(frame.0.split_off(..4).unwrap(), id.to_le_bytes());
        assert_eq!(frame.byte(), *width);
    }
    let mut blocks = (0..book.chapter_count()).flat_map(|i| book.chapter_blocks(i).unwrap());
    let mut continuation = 0;
    for p in &cold.pages {
        assert_eq!(frame.nat(), continuation);
        let height = config.page_height_sp_for_page(p.page).unwrap().0;
        for dimension in [config.page_width_sp.0, height, config.line_height_sp.0] {
            assert_eq!(frame.nat(), dimension as u128);
        }
        assert_eq!(frame.nat(), p.start_block as u128);
        assert_eq!(frame.nat(), p.end_block as u128);
        assert_eq!(frame.nat(), u128::from(p.line_count));
        assert_eq!(frame.nat(), u128::from(p.slack_lines));
        assert_eq!(frame.nat(), p.page_cost);
        let page = frame.nat();
        if page == 0 {
            frame.boundary(p.boundary_in);
            frame.boundary(p.boundary_out);
        } else {
            assert_eq!(page, u128::from(p.page));
            assert_eq!(p.boundary_in, BoundaryState::flushed(p.page));
            assert_eq!(p.boundary_out, BoundaryState::flushed(p.page + 1));
        }
        continuation = 0;
        for _ in p.start_block..p.end_block {
            let b = blocks.next().unwrap();
            assert_eq!(frame.nat(), u128::from(b.id));
            let lines = frame.nat();
            assert_eq!(
                lines >> 1,
                u128::from(b.effective_lines(&cold.target_digits))
            );
            if lines & 1 == 1 {
                assert_eq!(frame.nat(), u128::from(b.note_lines));
                assert_eq!(frame.nat(), u128::from(b.continuation_lines_on_next));
                frame.queues(b.floats);
            } else {
                assert_eq!(
                    (b.note_lines, b.continuation_lines_on_next, b.floats),
                    (0, 0, FloatQueueCounts::ZERO)
                );
            }
            continuation = u128::from(b.continuation_lines_on_next);
        }
        if book
            .island_snapshots()
            .iter()
            .any(|island| island.exit_boundary.page == p.page + 1)
        {
            continuation = 0;
        }
    }
    assert!(blocks.next().is_none());
    assert!(frame.0.is_empty());
}
