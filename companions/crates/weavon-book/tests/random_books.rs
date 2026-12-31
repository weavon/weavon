mod common;
use common::{book, clock, fuel};
use std::collections::{BTreeMap, BTreeSet};
use weavon_base::{
    BoundedVec,
    json::{JsonKind, JsonRef, JsonValue},
};
use weavon_book::*;
use weavon_flow::{
    CrossRefSpec, FlowBlock, PageDpState, PageModelConfig,
    optimize::{EnumeratedPageStep, enumerate_page_transitions_into},
};

struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    fn block(&mut self, id: u64, targets: u32) -> FlowBlock {
        let mut b = FlowBlock::plain(id, 8 + self.below(16) as u32);
        if self.one_in(6) {
            b.note_lines = 1 + self.below(14) as u32;
        }
        if self.one_in(8) {
            b.floats.top = 1;
        }
        if self.one_in(12) {
            b.floats.bottom = 1;
        }
        if self.one_in(14) {
            b.floats.page = 1;
        }
        if self.one_in(9) {
            b.continuation_lines_on_next = 1 + self.below(3) as u32;
        }
        if self.one_in(5) {
            b.break_after_penalty = self.below(90);
        }
        if targets > 0 && self.one_in(7) {
            b.cross_refs.push(CrossRefSpec {
                target_id: 1 + self.below(u64::from(targets)) as u32,
                extra_lines_by_digits: [0, 1, 2, 3, 3, 3],
            });
        }
        b
    }
    fn style(&mut self) -> PageModelConfig {
        PageModelConfig {
            recto_capacity_lines: 38 + self.below(8) as u32,
            verso_capacity_lines: 38 + self.below(8) as u32,
            page_number_extra_slots_by_digits: if self.one_in(2) {
                [0, 1, 2, 3, 3, 3]
            } else {
                [0; 6]
            },
            verso_slack_balance_weight: self.below(3),
            charge_last_page_slack: self.one_in(2),
            ..Default::default()
        }
    }
    fn book(&mut self) -> (BookInput, u32) {
        let targets = self.below(3) as u32;
        let count = 3 + self.below(5);
        let mut input = book(count as usize, 0);
        for (i, chapter) in input.chapters.iter_mut().enumerate() {
            chapter.blocks = (0..4 + self.below(5))
                .map(|j| self.block(i as u64 * 100 + j, targets))
                .collect();
        }
        for id in 1..=targets {
            let c = self.below(count) as usize;
            input.chapters[c].blocks[id as usize].target_id = Some(id);
        }
        input.style = self.style();
        (input, targets)
    }
}

type Digits = BTreeMap<u32, u8>;

/// An exact solver that shares only the page transitions with the solver under test.
struct Exact<'a> {
    s: &'a BookSession<MemStore>,
    digits: Digits,
    best: BTreeMap<(usize, usize, PageDpState), Option<u128>>,
}

impl Exact<'_> {
    fn edges(&self, c: usize, block: usize, state: PageDpState) -> Vec<EnumeratedPageStep> {
        let mut out = BoundedVec::new();
        enumerate_page_transitions_into(
            self.s.book().chapter_blocks(c).unwrap(),
            block,
            state,
            self.s.book().config(),
            &self.digits,
            &mut out,
            &mut fuel(),
        )
        .unwrap();
        out.into_vec()
    }

    fn best(&mut self, c: usize, block: usize, state: PageDpState) -> Option<u128> {
        let book = self.s.book();
        let ended = block == book.chapter_blocks(c).unwrap().len() && state.boundary.is_flushed();
        if ended {
            return if c + 1 == book.chapter_count() {
                (state.continuation_slots == 0).then_some(0)
            } else {
                self.best(c + 1, 0, state)
            };
        }
        if let Some(&known) = self.best.get(&(c, block, state)) {
            return known;
        }
        let mut best = None;
        for e in self.edges(c, block, state) {
            if let Some(rest) = self.best(c, e.step.end_block, e.next_state) {
                best = least(best, Some(rest + e.step.page_cost));
            }
        }
        self.best.insert((c, block, state), best);
        best
    }

    /// The cheapest layout that is not the published one, under the published widths.
    fn second(&mut self) -> Option<u128> {
        let book = self.s.book();
        let mut state = PageDpState::flushed(1);
        let (mut c, mut base, mut sum, mut second) = (0, 0, 0, None);
        for p in &book.committed_solution().pages {
            while p.page == book.island_snapshots()[c].exit_boundary.page {
                base += book.chapter_blocks(c).unwrap().len();
                c += 1;
            }
            let mut next = None;
            for e in self.edges(c, p.start_block - base, state) {
                let mut step = e.step;
                step.start_block += base;
                step.end_block += base;
                if step == *p {
                    next = Some(e.next_state);
                } else if let Some(rest) = self.best(c, e.step.end_block, e.next_state) {
                    second = least(second, Some(sum + e.step.page_cost + rest));
                }
            }
            sum += p.page_cost;
            state = next.unwrap();
        }
        second
    }

    /// Every cost at which a legal layout has exactly these page breaks.
    fn costs(&self, breaks: &[u64]) -> BTreeSet<u128> {
        let book = self.s.book();
        let mut at = BTreeSet::from([(0, 0, PageDpState::flushed(1), 0_u128)]);
        let mut base = vec![0];
        for c in 0..book.chapter_count() {
            base.push(base[c] + book.chapter_blocks(c).unwrap().len());
        }
        for (i, end) in breaks.iter().enumerate() {
            let end = (end - (i as u64 + 1)) as usize;
            let mut next = BTreeSet::new();
            for (c, block, state, sum) in at {
                let done = base[c] + block == base[c + 1] && state.boundary.is_flushed();
                if done && c + 1 == book.chapter_count() {
                    continue;
                }
                let (c, block) = if done { (c + 1, 0) } else { (c, block) };
                for e in self.edges(c, block, state) {
                    if base[c] + e.step.end_block == end {
                        let sum = sum + e.step.page_cost;
                        next.insert((c, e.step.end_block, e.next_state, sum));
                    }
                }
            }
            at = next;
        }
        at.into_iter()
            .filter(|(_, _, s, _)| s.boundary.is_flushed() && s.continuation_slots == 0)
            .map(|(_, _, _, sum)| sum)
            .collect()
    }
}

fn least(a: Option<u128>, b: Option<u128>) -> Option<u128> {
    a.into_iter().chain(b).min()
}

fn integer(v: JsonRef<'_>, key: &str) -> u128 {
    let v = v.get(key).unwrap();
    let JsonKind::String(num) = v.get("num").unwrap().kind() else {
        panic!("{key}");
    };
    assert_eq!(v.get("den").unwrap().kind(), JsonKind::String("1"));
    num.parse().unwrap()
}

fn breaks(row: JsonRef<'_>) -> Vec<u64> {
    let v = row.get("breaks").unwrap();
    let JsonKind::Array(len) = v.kind() else {
        panic!("breaks");
    };
    (0..len)
        .map(|i| match v.element(i).unwrap().kind() {
            JsonKind::Number(n) => n.parse().unwrap(),
            _ => panic!("break"),
        })
        .collect()
}

/// Returns the optimum, the cost of each rival, and the bound. A book here has under 100 pages.
fn check_certificate(s: &BookSession<MemStore>) -> (u128, Vec<u128>, u128) {
    let digits = s.book().committed_solution().target_digits.clone();
    let mut exact = Exact {
        s,
        digits: digits.clone(),
        best: BTreeMap::new(),
    };
    let total = s.book().committed_solution().total_cost;
    assert_eq!(exact.best(0, 0, PageDpState::flushed(1)), Some(total));
    let mut second = exact.second();
    let raw =
        JsonValue::parse_bytes(s.snapshot().bytes(CERTIFICATE).unwrap(), &mut fuel()).unwrap();
    let evidence = raw.root().get("evidence").unwrap();
    let rows = evidence.get("candidates").unwrap();
    let JsonKind::Array(len) = rows.kind() else {
        panic!("candidates");
    };
    let mut costs = Vec::new();
    for i in 0..len {
        let row = rows.element(i).unwrap();
        let cost = integer(row, "total_cost");
        assert!(exact.costs(&breaks(row)).contains(&cost), "row {i}");
        assert!(i == 0 || cost >= second.unwrap(), "row {i}");
        assert_eq!(i == 0, breaks(row) == breaks(rows.element(0).unwrap()));
        costs.push(cost);
    }
    let ids: Vec<_> = digits.keys().copied().collect();
    for code in 0..1_usize << ids.len() {
        let other: Digits = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, (code >> i & 1) as u8 + 1))
            .collect();
        if other != digits {
            let mut exact = Exact {
                s,
                digits: other,
                best: BTreeMap::new(),
            };
            second = least(second, exact.best(0, 0, PageDpState::flushed(1)));
        }
    }
    let bound = integer(evidence, "least_outside_window");
    assert!(bound >= total);
    assert!(
        second.is_none_or(|second| bound <= second),
        "{bound} {second:?}"
    );
    assert_eq!(costs.remove(0), total);
    (total, costs, bound)
}

fn certificates(seeds: std::ops::Range<u64>) {
    let (mut checked, mut rivals) = (0, 0);
    for seed in seeds {
        let (input, _) = Random::new(seed).book();
        let created = BookSession::create(MemDisk::default(), "random", input, clock, &mut fuel());
        if let Ok(s) = created {
            checked += 1;
            rivals += check_certificate(&s).1.len();
        }
    }
    assert!(checked >= 5, "{checked}");
    assert!(rivals >= checked, "{rivals} of {checked}");
}

#[test]
fn certificates_bound_every_other_layout_of_small_books() {
    certificates(100..106);
}

#[test]
fn certificates_bound_every_other_layout_of_more_small_books() {
    certificates(120..126);
}

#[test]
fn a_certificate_separates_the_optimum_from_a_page_break_after_every_block() {
    let mut input = book(1, 2);
    for b in &mut input.chapters[0].blocks {
        b.base_lines = 20;
    }
    let s = BookSession::create(MemDisk::default(), "two", input, clock, &mut fuel()).unwrap();
    assert_eq!(check_certificate(&s), (116, vec![4072], 4072));
}

fn sessions(seeds: &[u64]) {
    for &seed in seeds {
        let mut r = Random::new(seed);
        let (input, targets) = r.book();
        let count = input.chapters.len();
        let mut s =
            BookSession::create(MemDisk::default(), "random", input, clock, &mut fuel()).unwrap();
        for _ in 0..12 {
            let c = r.below(count as u64) as usize;
            let n = s.book().chapter_blocks(c).unwrap().len();
            let b = r.below(n as u64) as usize;
            let before = s.snapshot().clone();
            let result = match r.below(6) {
                0 => s.move_chapter(c, (c + 1) % count, None, &mut fuel()),
                1 => s.set_style(r.style(), None, &mut fuel()),
                2 => s.undo(&mut fuel()),
                _ => {
                    let old = &s.book().chapter_blocks(c).unwrap()[b];
                    let (id, target) = (old.id, old.target_id);
                    let mut value = r.block(id, targets);
                    value.target_id = target;
                    s.edit_block(c, b, value, None, &mut fuel())
                }
            };
            let last = s.snapshot().clone();
            assert_eq!(result.is_err(), last == before, "seed {seed} {result:?}");
            s = BookSession::recover(s.into_store(), "random", clock, &mut fuel())
                .unwrap_or_else(|e| panic!("seed {seed} generation {} {e:?}", last.generation()));
            assert_eq!(s.snapshot(), &last);
        }
    }
}

#[test]
fn every_published_generation_reopens_from_its_own_bytes() {
    sessions(&[1, 2, 4, 6, 7, 8, 9]);
}

#[test]
fn more_published_generations_reopen_from_their_own_bytes() {
    sessions(&[10, 12, 15, 16, 17, 19]);
}

#[test]
fn suffix_bound_reaches_the_second_best_cost() {
    let (input, _) = Random::new(109).book();
    let s = BookSession::create(MemDisk::default(), "margin", input, clock, &mut fuel()).unwrap();
    assert_eq!(check_certificate(&s), (9945, vec![10153, 11655], 9947));
}
