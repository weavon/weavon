mod workloads;

use std::{collections::BTreeMap, sync::OnceLock, time::Instant};
use weavon_base::Fuel;
#[cfg(all(feature = "std", unix))]
use weavon_book::FsDisk;
use weavon_book::{BookInput, BookSession, FRAME, LAYOUT, MemDisk, Progress, SOURCE};
use weavon_change_set::{Disk, Managed};
use weavon_flow::{EditClass, FlowError, Freshness, IncrementalBook, LayoutDocument};

fn now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

const BYTES: usize = 3_000_000_000;
const STEPS: usize = 4_000_000_000;
const FEATURE_STEPS: usize = 40_000_000;

type Workload = (&'static str, fn() -> BookInput);

const BOOKS: [Workload; 4] = [
    ("stock", workloads::stock),
    ("dense", workloads::dense),
    ("digits", workloads::digits),
    ("continuous", workloads::continuous),
];

fn fuel() -> Fuel {
    Fuel::new(BYTES, STEPS, 8192)
}
type Session<D> = BookSession<Managed<D>>;

/// The frame of each generation on the memory store, which was compared with a cold solve.
type Frames = BTreeMap<u64, String>;

struct Bench<'a, D: Disk> {
    s: Session<D>,
    book: &'a str,
    store: &'a str,
    frames: &'a mut Frames,
}

impl<D: Disk> Bench<'_, D> {
    fn timed(&mut self, action: &str, op: impl FnOnce(&mut Session<D>, &mut Fuel) -> Progress) {
        let s = &mut self.s;
        let before = s.snapshot().clone();
        let old = s.book().committed_solution().clone();
        let mut f = fuel();
        let start = Instant::now();
        let p = op(s, &mut f);
        let spread = s.viewport().unwrap();
        std::hint::black_box(spread.bytes);
        let full = start.elapsed().as_nanos();
        assert_eq!(p.freshness, Freshness::Exact);
        assert_eq!(p.id.generation, before.generation() + 1);
        assert_eq!(spread.generation, p.id.generation);
        assert!(s.pending().is_none());
        let after = s.snapshot();
        assert_ne!(after.bytes(SOURCE), before.bytes(SOURCE));
        assert_ne!(after.bytes(FRAME), before.bytes(FRAME));
        let solution = s.book().committed_solution();
        let digest = after.revision(FRAME).unwrap().digest.to_string();
        let start = Instant::now();
        let cold = s.book().solve_cold_reference(&mut fuel()).unwrap();
        let cold_ns = start.elapsed().as_nanos();
        assert_eq!(solution, &cold);
        if let Some(known) = self.frames.get(&p.id.generation) {
            assert_eq!(known, &digest);
        } else {
            self.frames.insert(p.id.generation, digest.clone());
        }
        let layout = std::str::from_utf8(after.bytes(LAYOUT).unwrap()).unwrap();
        let timing = LayoutDocument::from_json_verified(layout, &mut fuel())
            .unwrap()
            .timing;
        let deadline = if matches!(timing.edit_class, EditClass::LocalEdit | EditClass::Jump) {
            16_000_000
        } else {
            250_000_000
        };
        println!(
            "{},{},{action},{},{},{full},{cold_ns},{},{},{},{},{},{},{},{digest}",
            self.store,
            self.book,
            p.id.generation,
            p.layout_ns,
            old.pages.len(),
            solution.pages.len(),
            u8::from(old.target_digits != solution.target_digits),
            p.steps,
            BYTES - f.bytes_left(),
            STEPS - f.steps_left(),
            u8::from(full >= deadline),
        );
    }
}

fn run<D: Disk>(disk: D, store: &str, book: &str, input: BookInput, frames: &mut Frames) {
    let s = Session::create(disk, "bench", input, now, &mut fuel()).unwrap();
    let solution = s.book().committed_solution();
    let pages = solution.pages.len();
    assert!(pages >= 1000, "{book} {pages}");
    let cold = s.book().solve_cold_reference(&mut fuel()).unwrap();
    assert_eq!(solution, &cold);
    if store == "mem" {
        eprintln!(
            "{book} pages={pages} blocks={}",
            solution.pages[pages - 1].end_block
        );
    }
    let c = if s.book().chapter_count() == 1 { 0 } else { 3 };
    let block = |s: &Session<D>, c: usize, b: usize| s.book().chapter_blocks(c).unwrap()[b].clone();
    let mut b = Bench {
        s,
        book,
        store,
        frames,
    };
    let mut local = block(&b.s, c, 10);
    local.base_lines += 2;
    b.timed("local_edit", |s, f| {
        s.edit_block(c, 10, local, None, f).unwrap()
    });
    b.timed("undo_local", |s, f| s.undo(f).unwrap());
    b.timed("redo_local", |s, f| s.redo(f).unwrap());
    let mut note = block(&b.s, c, 8);
    note.note_lines += 2;
    b.timed("pending_local_jump", |s, f| {
        let p = s.edit_block(c, 8, note, Some(1), f).unwrap();
        assert_eq!(p.freshness, Freshness::Pending);
        s.jump_to_page(701, f).unwrap().completed.unwrap()
    });
    let first = b.s.book().island_snapshots()[c].entry_boundary.page;
    let mut typed = block(&b.s, c, 0);
    typed.base_lines += 1;
    b.timed("jump_plus_local_edit", |s, f| {
        assert!(s.pending().is_none());
        s.jump_and_edit(first, 0, typed, f).unwrap()
    });
    if book == "digits" {
        let before = b.s.book().committed_solution().clone();
        let mut longer = block(&b.s, 0, 2);
        longer.note_lines += 40;
        b.timed("border_edit", |s, f| {
            s.edit_block(0, 2, longer, None, f).unwrap()
        });
        let after = b.s.book().committed_solution();
        assert_eq!(after.pages.len(), before.pages.len() + 1);
        assert!(
            after
                .target_digits
                .iter()
                .all(|(id, n)| *n == before.target_digits[id] + 1)
        );
    }
    let mut style = *b.s.book().config();
    style.line_height_sp.0 += 4096;
    b.timed("pending_style_jump", |s, f| {
        let p = s.set_style(style, Some(1), f).unwrap();
        assert_eq!(p.freshness, Freshness::Pending);
        s.jump_to_page(701, f).unwrap().completed.unwrap()
    });
    style.recto_capacity_lines = 41;
    style.verso_capacity_lines = 41;
    b.timed("global_style", |s, f| {
        let mut p = s.set_style(style, Some(1), f).unwrap();
        while p.freshness == Freshness::Pending {
            p = s.continue_pending(2048, f).unwrap();
        }
        p
    });
    let initial = b.s.snapshot().clone();
    b.timed("move", |s, f| {
        if c == 0 {
            s.move_section(500..520, 520, f).unwrap()
        } else {
            s.move_chapter(5, 12, None, f).unwrap()
        }
    });
    let moved = b.s.snapshot().clone();
    b.timed("undo_move", |s, f| s.undo(f).unwrap());
    assert_eq!(b.s.snapshot().bytes(FRAME), initial.bytes(FRAME));
    b.timed("redo_move", |s, f| s.redo(f).unwrap());
    assert_eq!(b.s.snapshot().bytes(FRAME), moved.bytes(FRAME));
    let last = b.s.snapshot().clone();
    let recovered = Session::recover(b.s.into_store(), "bench", now, &mut fuel()).unwrap();
    assert_eq!(recovered.snapshot(), &last);
}

/// Create each book without the features that widen the search of Flow, then with one of them on
/// a single block, then as the trace uses it. No store and no session takes part.
fn features() {
    type Change = fn(&mut BookInput);
    let changes: [(&str, Change); 6] = [
        ("plain", |_| {}),
        ("balance", |i| i.style.verso_slack_balance_weight = 1),
        ("bottom_float", |i| {
            i.chapters[0].blocks[12].floats.bottom = 1
        }),
        ("page_float", |i| i.chapters[0].blocks[6].floats.page = 1),
        ("continuation", |i| {
            i.chapters[0].blocks[3].continuation_lines_on_next = 2;
        }),
        ("as_traced", |_| {}),
    ];
    println!("book,feature,ms,flow_steps,charged_steps,finished");
    for (book, input) in BOOKS {
        for (name, change) in changes {
            let mut input = input();
            if name != "as_traced" {
                input.style.verso_slack_balance_weight = 0;
                for b in input.chapters.iter_mut().flat_map(|c| &mut c.blocks) {
                    b.floats.bottom = 0;
                    b.floats.page = 0;
                    b.continuation_lines_on_next = 0;
                }
                change(&mut input);
            }
            let mut f = Fuel::new(BYTES, FEATURE_STEPS, 8192);
            let start = Instant::now();
            let made = IncrementalBook::new_with_report(input.chapters, input.style, 2, &mut f);
            let ms = start.elapsed().as_millis();
            let charged = FEATURE_STEPS - f.steps_left();
            let steps = match &made {
                Ok((_, report)) => report.steps_executed.to_string(),
                Err(FlowError::Budget(_)) => String::new(),
                Err(e) => panic!("{book} {name} {e:?}"),
            };
            println!("{book},{name},{ms},{steps},{charged},{}", made.is_ok());
        }
    }
}

fn capacities() {
    println!("lines,pages,solve_ns,edit_ns,steps");
    for lines in [40, 43] {
        let mut input = workloads::stock();
        input.style.recto_capacity_lines = lines;
        input.style.verso_capacity_lines = lines;
        let start = Instant::now();
        let (mut book, report) = IncrementalBook::new_with_report(
            input.chapters,
            input.style,
            input.window_radius,
            &mut fuel(),
        )
        .unwrap();
        let solve = start.elapsed().as_nanos();
        assert!(report.page_count >= 1000);
        assert!(report.steps_executed < 100_000, "{report:?}");
        assert_eq!(
            book.committed_solution(),
            &book.solve_cold_reference(&mut fuel()).unwrap()
        );
        let mut changed = book.chapter_blocks(3).unwrap()[10].clone();
        changed.base_lines += 2;
        let start = Instant::now();
        book.apply_local_edit(3, 10, changed, None, &mut fuel())
            .unwrap();
        let edit = start.elapsed().as_nanos();
        assert_eq!(
            book.committed_solution(),
            &book.solve_cold_reference(&mut fuel()).unwrap()
        );
        println!(
            "{lines},{},{solve},{edit},{}",
            report.page_count, report.steps_executed
        );
    }
}

#[test]
fn stock_plate_chapters_stay_bounded_at_both_capacities() {
    capacities();
}

fn main() {
    let wanted: Vec<_> = std::env::args().skip(1).collect();
    if wanted == ["capacities"] {
        return capacities();
    }
    if wanted == ["features"] {
        return features();
    }
    println!(
        "store,book,action,generation,layout_ns,full_ns,cold_ns,pages_before,pages_after,widths_changed,flow_steps,charged_bytes,charged_steps,miss,frame"
    );
    let mut commits = 0;
    for (book, input) in BOOKS {
        if !wanted.is_empty() && !wanted.iter().any(|w| w == book) {
            continue;
        }
        let mut frames = Frames::new();
        run(MemDisk::default(), "mem", book, input(), &mut frames);
        commits += frames.len();
        #[cfg(all(feature = "std", unix))]
        {
            let root = std::env::temp_dir().join(format!("bench-{book}-{}", std::process::id()));
            std::fs::create_dir(&root).unwrap();
            run(
                FsDisk::new(&root).unwrap(),
                "fs",
                book,
                input(),
                &mut frames,
            );
            std::fs::remove_dir_all(root).unwrap();
            commits += frames.len();
        }
    }
    eprintln!("{commits} timed commits, 0 cold mismatches");
}
