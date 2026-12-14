use std::fs::OpenOptions;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};

use weavon_pages::{Color, PageArena, PageItem, TextRenderMode};

use crate::common::{TempSpill, line, point, realistic_page, rect};

#[test]
fn an_arena_with_no_spill_store_refuses_a_page_that_does_not_fit() {
    let first = realistic_page(0);
    let mut arena = PageArena::new(first.estimated_bytes() + 1);
    assert_eq!(arena.push(first.clone()).unwrap(), 0);
    let error = arena.push(realistic_page(1)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::OutOfMemory);
    assert_eq!(arena.len(), 1);
    assert_eq!(arena.summaries().len(), 1);
    assert_eq!(arena.get(0).unwrap(), first);
    assert_eq!(arena.spilled_pages(), 0);
}

#[test]
fn a_page_larger_than_the_budget_goes_to_the_spill_store_and_stays_there() {
    let mut arena = PageArena::with_spill(64, Cursor::new(Vec::new()));
    let page = realistic_page(9);
    assert_eq!(arena.push(page.clone()).unwrap(), 0);
    assert_eq!((arena.cached_bytes(), arena.spilled_pages()), (0, 1));
    assert_eq!(arena.get(0).unwrap(), page);
    assert_eq!(arena.cached_bytes(), 0);
    assert_eq!(arena.iter().map(Result::unwrap).collect::<Vec<_>>(), [page]);
}

#[test]
fn a_page_read_back_from_the_spill_store_is_not_written_again() {
    let pages: Vec<_> = (0..6).map(realistic_page).collect();
    let budget = pages
        .iter()
        .map(|page| page.estimated_bytes())
        .max()
        .unwrap()
        * 2;
    let mut arena = PageArena::with_spill(budget, Cursor::new(Vec::new()));
    for page in &pages {
        arena.push(page.clone()).unwrap();
    }
    let spilled = arena.spilled_pages();
    assert!(spilled > 0 && spilled < pages.len(), "{spilled}");
    for round in 0..3 {
        for (index, page) in pages.iter().enumerate() {
            assert_eq!(&arena.get(index).unwrap(), page, "round {round}");
            assert!(arena.cached_bytes() <= budget);
        }
    }
    assert_eq!(arena.spilled_pages(), pages.len());
}

#[test]
fn an_index_with_no_page_is_not_found() {
    let mut arena = PageArena::new(1024);
    assert_eq!(arena.get(0).unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(arena.summary(0), None);
    assert!(arena.is_empty());
}

#[test]
fn a_damaged_spill_file_gives_invalid_data_and_no_panic() {
    let spill = TempSpill::create("damaged");
    let path = spill.path();
    let mut arena = PageArena::with_spill(0, spill);
    let page = realistic_page(3);
    arena.push(page.clone()).unwrap();
    assert_eq!(arena.get(0).unwrap(), page);

    let mut file = OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(6)).unwrap();
    file.write_all(&0u32.to_le_bytes()).unwrap();
    assert_eq!(arena.get(0).unwrap_err().kind(), io::ErrorKind::InvalidData);
    assert_eq!(
        arena.iter().next().map(|page| page.unwrap_err().kind()),
        Some(io::ErrorKind::InvalidData)
    );

    file.set_len(10).unwrap();
    assert_eq!(
        arena.get(0).unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
}

struct FullDisk;

impl Read for FullDisk {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
}

impl Write for FullDisk {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::StorageFull, "no space"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for FullDisk {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Ok(0)
    }
}

#[test]
fn a_failed_spill_write_leaves_the_arena_as_it_was() {
    let first = realistic_page(0);
    let mut arena = PageArena::with_spill(first.estimated_bytes(), FullDisk);
    arena.push(first.clone()).unwrap();
    let cached = arena.cached_bytes();
    let error = arena.push(realistic_page(1)).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert_eq!((arena.len(), arena.summaries().len()), (1, 1));
    assert_eq!(arena.cached_bytes(), cached);
    assert_eq!(arena.spilled_pages(), 0);
    assert_eq!(arena.get(0).unwrap(), first);
}

struct LimitedDisk {
    disk: Cursor<Vec<u8>>,
    capacity: u64,
}

impl Read for LimitedDisk {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.disk.read(buf)
    }
}

impl Write for LimitedDisk {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.disk.position() + buf.len() as u64 > self.capacity {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "no space"));
        }
        self.disk.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for LimitedDisk {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.disk.seek(pos)
    }
}

#[test]
fn a_spilled_page_stays_readable_when_the_store_is_full() {
    let pages: Vec<_> = (0..3).map(realistic_page).collect();
    let budget = pages
        .iter()
        .map(|page| page.estimated_bytes())
        .max()
        .unwrap();
    let disk = LimitedDisk {
        disk: Cursor::new(Vec::new()),
        capacity: pages[0].encode().unwrap().len() as u64,
    };
    let mut arena = PageArena::with_spill(budget, disk);
    arena.push(pages[0].clone()).unwrap();
    arena.push(pages[1].clone()).unwrap();
    assert_eq!(arena.spilled_pages(), 1);
    let error = arena.push(pages[2].clone()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);

    let cached = arena.cached_bytes();
    assert_eq!(arena.get(0).unwrap(), pages[0]);
    assert_eq!(arena.cached_bytes(), cached);
    assert_eq!(arena.get(1).unwrap(), pages[1]);
    assert_eq!(arena.get(0).unwrap(), pages[0]);
}

#[test]
fn the_summary_counts_the_items_and_the_hidden_text() {
    let mut page = realistic_page(7);
    let mut transparent = line("Serif", 30.0, "white", point(400.0, 500.0));
    transparent.color = Color::Transparent;
    let mut clipped = line("Serif", 30.0, "gone", point(400.0, 540.0));
    clipped.clipped_out = true;
    let mut clip_only = line("Serif", 30.0, "clip", point(400.0, 580.0));
    clip_only.render_mode = TextRenderMode::Clip;
    page.items
        .extend([transparent, clipped, clip_only].map(PageItem::GlyphRun));

    let summary = page.summary();
    let runs: Vec<_> = page
        .items
        .iter()
        .filter_map(|item| match item {
            PageItem::GlyphRun(run) => Some(run),
            _ => None,
        })
        .collect();
    assert_eq!(summary.page_number, page.number);
    assert_eq!(summary.display_size, page.boxes.display_size());
    assert_eq!(summary.run_count as usize, runs.len());
    assert_eq!(
        summary.glyph_count as usize,
        runs.iter().map(|run| run.glyphs.len()).sum::<usize>()
    );
    assert_eq!(summary.invisible_run_count, 4);
    assert_eq!((summary.path_count, summary.image_count), (2, 0));
    assert_eq!(summary.annotation_count, 1);
    assert_eq!(summary.font_sizes.first(), Some(&(10, 29)));
    assert_eq!(summary.font_sizes.last(), Some(&(300, 13)));
    let ink = summary.ink_bbox.unwrap();
    assert!(ink.contains_rect(page.items[0].bbox()));
    assert!(!ink.contains_point(point(10.0, 10.0)));
    assert!(!ink.contains_point(point(400.0, 500.0)));
    assert_eq!(ink, rect(54.0, 58.5, ink.x1(), ink.y1()));
}
