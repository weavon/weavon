use weavon_base::Fuel;
use weavon_flow::{FlowBlock, FlowError};

mod fixtures;
use fixtures::{BYTES, book, fuel};

#[path = "../../../tests/heap.rs"]
mod heap;
#[test]
fn a_metered_clone_covers_peak_heap_and_rejects_short_grants() -> Result<(), FlowError> {
    for (count, blocks, references) in [(1, 5, 0), (3, 12, 1), (5, 14, 40), (2, 24, 400)] {
        let mut book = book(count, blocks, references)?;
        for lines in 10..16 {
            let value = FlowBlock::plain(0, lines);
            book.apply_local_edit(0, 0, value, None, &mut fuel())?;
        }
        let mut f = fuel();
        let (copy, allocated) = heap::measure(|| book.clone_metered(&mut f));
        let copy = copy?;
        let charged = BYTES - f.bytes_left();
        assert!(allocated <= charged, "{allocated} > {charged}");
        assert!(charged <= allocated * 4, "{charged} for {allocated}");
        assert_eq!(copy.committed_solution(), book.committed_solution());
        assert!(matches!(
            book.clone_metered(&mut Fuel::new(charged - 1, BYTES, 8)),
            Err(FlowError::Budget(_))
        ));
    }
    Ok(())
}
