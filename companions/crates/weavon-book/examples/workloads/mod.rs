use weavon_book::BookInput;
use weavon_flow::{ChapterInput, CrossRefSpec, FlowBlock, PageModelConfig};

fn style() -> PageModelConfig {
    PageModelConfig {
        base_page_cost: 80,
        verso_page_cost: 14,
        slack_quadratic_weight: 2,
        recto_slack_linear_weight: 1,
        verso_slack_linear_weight: 3,
        max_note_lines_per_page: 18,
        split_note_penalty: 20,
        deferred_note_penalty: 50,
        single_line_note_penalty: 35,
        float_defer_penalty: 25,
        verso_slack_balance_weight: 1,
        ..Default::default()
    }
}

fn chapter(prefix: &str, title: &str, i: usize, blocks: Vec<FlowBlock>) -> ChapterInput {
    ChapterInput {
        island_id: format!("isl_{prefix}{:02}", i + 1),
        chapter_ref: format!("{title} {}", i + 1),
        blocks,
    }
}

fn reference(b: &mut FlowBlock, target_id: u32, extra_lines_by_digits: [u32; 6]) {
    b.cross_refs.push(CrossRefSpec {
        target_id,
        extra_lines_by_digits,
    });
}

/// Add the block features that ordinary chapters mix.
fn mix(b: &mut FlowBlock, j: usize) {
    if j % 47 == 26 {
        b.floats.bottom = 1;
    }
    if j % 6 == 3 {
        b.break_after_penalty = 60;
    }
}

fn base_stock() -> BookInput {
    let mut seed = 0xB00C_1000_u64;
    let mut random = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 16) as u32
    };
    let chapters = (0..32)
        .map(|i| {
            let mut blocks = Vec::new();
            for j in 0..172 {
                let mut b = FlowBlock::plain((i * 1000 + j) as u64, 5 + random() % 5);
                if j % 55 == 20 {
                    b.note_lines = 8 + random() % 14;
                }
                if j % 60 == 35 {
                    b.floats.top = 1;
                    b.floats.margin = 1;
                }
                mix(&mut b, j);
                match (i, j) {
                    (0, 48) => b.target_id = Some(1),
                    (3, 30) => b.target_id = Some(2),
                    (31, 120) => b.target_id = Some(3),
                    _ => {}
                }
                if j % 60 == 5 {
                    reference(&mut b, ((i + j) % 3) as u32 + 1, [0, 0, 1, 1, 2, 2]);
                }
                blocks.push(b);
            }
            chapter("ch", "Chapter", i, blocks)
        })
        .collect();
    BookInput {
        chapters,
        style: style(),
        window_radius: 2,
    }
}

/// Notes and floats on most pages. The page balance and the bottom floats are left out, because
/// Flow needs seconds for them here. The `features` run of the benchmark measures that.
pub fn dense() -> BookInput {
    let chapters = base_stock()
        .chapters
        .iter()
        .flat_map(|c| c.blocks.chunks(86))
        .take(57)
        .enumerate()
        .map(|(i, group)| {
            let mut blocks = group.to_vec();
            for (j, b) in blocks.iter_mut().enumerate() {
                b.target_id = None;
                b.cross_refs.clear();
                b.floats.bottom = 0;
                if j % 18 == 5 {
                    b.note_lines = 12;
                }
                if j % 17 == 12 {
                    b.floats.top = 1;
                    b.floats.margin = 1;
                }
            }
            if let Some(id) = [0, 5, 56].iter().position(|&c| c == i) {
                blocks[35].target_id = Some(id as u32 + 1);
            }
            for j in [4, 62] {
                reference(&mut blocks[j], ((i + j) % 3) as u32 + 1, [0, 0, 1, 1, 2, 2]);
            }
            chapter("d", "Dense Chapter", i, blocks)
        })
        .collect();
    BookInput {
        chapters,
        style: PageModelConfig {
            verso_slack_balance_weight: 0,
            ..style()
        },
        window_radius: 2,
    }
}

pub fn digits() -> BookInput {
    let mut style = style();
    style.page_number_extra_slots_by_digits = [0, 1, 2, 3, 3, 3];
    let chapters = (0..50)
        .map(|i| {
            let mut blocks: Vec<_> = (0..20)
                .map(|j| {
                    let mut b = FlowBlock::plain((i * 100 + j) as u64, 26);
                    b.floats.margin = 1;
                    if j % 3 == 1 {
                        b.floats.top = 1;
                    }
                    if j == 5 || j == 13 {
                        b.note_lines = 3;
                    }
                    b
                })
                .collect();
            if let Some(id) = [0, 4, 49].iter().position(|&c| c == i) {
                blocks[if i == 0 { 8 } else { 18 }].target_id = Some(id as u32 + 1);
            }
            for j in [1, 10] {
                reference(&mut blocks[j], ((i + j) % 3) as u32 + 1, [0, 1, 2, 3, 3, 3]);
            }
            chapter("w", "Width Chapter", i, blocks)
        })
        .collect();
    BookInput {
        chapters,
        style,
        window_radius: 2,
    }
}

/// Short chapters with the two features that widen the search of a whole chapter. A page float
/// waits for a page of its own, and a continuation takes lines from the page after its block.
fn with_plates(mut input: BookInput, count: usize) -> BookInput {
    let step = input.chapters.len() / count;
    for i in (0..count).rev() {
        let blocks = (0..18)
            .map(|j| {
                let id = 50_000 + i * 100 + j;
                let mut b = FlowBlock::plain(id as u64, 5 + (id * 7 % 5) as u32);
                mix(&mut b, j);
                if j == 7 && i % 2 == 0 {
                    b.floats.page = 1;
                }
                if j == 11 {
                    b.continuation_lines_on_next = 2;
                }
                b
            })
            .collect();
        let plates = chapter("p", "Plates", i, blocks);
        input
            .chapters
            .insert((i * step + 1).min(input.chapters.len()), plates);
    }
    input
}

/// One island with four to nine blocks on a page, so every page end is a real choice.
pub fn continuous() -> BookInput {
    let blocks = (0..5800)
        .map(|i| {
            let mut b = FlowBlock::plain(i as u64, 5 + (i * 7 % 5) as u32);
            mix(&mut b, i);
            b
        })
        .collect();
    BookInput {
        chapters: vec![chapter("c", "Continuous", 0, blocks)],
        style: style(),
        window_radius: 2,
    }
}

pub fn stock() -> BookInput {
    with_plates(base_stock(), 2)
}
