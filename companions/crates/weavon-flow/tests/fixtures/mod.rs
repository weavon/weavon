use weavon_base::Fuel;
use weavon_flow::{
    ChapterInput, CrossRefSpec, FlowBlock, FlowError, IncrementalBook, PageModelConfig,
};

pub const BYTES: usize = 1_000_000_000;

pub fn fuel() -> Fuel {
    Fuel::new(BYTES, 2_000_000_000, 8192)
}

pub fn chapters(count: u64, blocks: u64, references: usize) -> Vec<ChapterInput> {
    (0..count)
        .map(|c| ChapterInput {
            island_id: format!("isl_{c}"),
            chapter_ref: format!("Part {c}"),
            blocks: (0..blocks)
                .map(|b| {
                    let mut block = FlowBlock::plain(c * blocks + b, 9 + ((c + b) % 7) as u32);
                    block.note_lines = if b % 4 == 1 { 5 } else { 0 };
                    block.floats.top = u64::from(b % 5 == 2);
                    block.cross_refs = vec![
                        CrossRefSpec {
                            target_id: 1,
                            extra_lines_by_digits: [0; 6],
                        };
                        if b == 3 { references } else { 0 }
                    ];
                    if (c, b) == (count - 1, 0) {
                        block.target_id = Some(1);
                    }
                    block
                })
                .collect(),
        })
        .collect()
}

pub fn book(count: u64, blocks: u64, references: usize) -> Result<IncrementalBook, FlowError> {
    let input = chapters(count, blocks, references);
    IncrementalBook::new(input, PageModelConfig::default(), 1, &mut fuel())
}
