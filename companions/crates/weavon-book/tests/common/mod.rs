use std::{sync::OnceLock, time::Instant};
use weavon_base::Fuel;
use weavon_book::BookInput;
use weavon_flow::{ChapterInput, FlowBlock, PageModelConfig};

pub fn fuel() -> Fuel {
    Fuel::new(2_000_000_000, 4_000_000_000, 8192)
}

pub fn clock() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

pub fn book(chapters: usize, blocks: usize) -> BookInput {
    let chapters = (0..chapters)
        .map(|i| ChapterInput {
            island_id: format!("isl_{i}"),
            chapter_ref: format!("Part \"{i}\" · 語"),
            blocks: (0..blocks)
                .map(|j| FlowBlock::plain((i * blocks + j) as u64, 28))
                .collect(),
        })
        .collect();
    BookInput {
        chapters,
        style: PageModelConfig::default(),
        window_radius: 1,
    }
}
