use crate::{
    Error, Result,
    proof::Encoding,
    rival::{Cut, Search},
};
use alloc::{format, string::String, vec, vec::Vec};
use weavon_base::{BoundedBuf, BoundedVec, Fuel, hash::Sha256};
use weavon_flow::{
    BoundaryState, CompletionBounds, FloatQueueCounts, IncrementalBook, NoteTailState,
    OptimumCandidate, PageDpState, PageModelConfig, PageStep, WireBookIncrementalState,
    WireChapterIsland, WirePageFrame, WireRational, WireStateRow, WireWidthCut,
};

pub(crate) struct Frame {
    pub bytes: Vec<u8>,
    pub offsets: Vec<usize>,
    pub pages: Vec<WirePageFrame>,
    pub state: WireBookIncrementalState,
    pub join: Join,
}

/// The chosen layout first, then the rivals that share its cut, and the least cost that every
/// layout off the chosen path is known to have.
pub(crate) struct Join {
    pub cut: u64,
    pub rows: Vec<OptimumCandidate>,
    pub least_outside: Option<WireRational>,
}

fn exit_name(b: BoundaryState, f: &mut Fuel) -> Result<String> {
    let mut exit = BoundedBuf::new();
    boundary(b, &mut exit, f)?;
    Ok(format!("end.{}", Sha256::digest(&exit)))
}

fn entry_name(s: PageDpState, f: &mut Fuel) -> Result<String> {
    if s == PageDpState::flushed(1) {
        return Ok("start.flushed.1".into());
    }
    let mut entry = BoundedBuf::new();
    boundary(s.boundary, &mut entry, f)?;
    nat(s.continuation_slots, &mut entry, f)?;
    Ok(format!(
        "page{}.{}",
        s.boundary.page,
        Sha256::digest(&entry)
    ))
}

impl Join {
    fn build(
        search: Option<Search<'_>>,
        cuts: &[Cut],
        least_outside: Option<u128>,
        ends: Vec<u64>,
        f: &mut Fuel,
    ) -> Result<Self> {
        let found = match &search {
            Some(search) => search.nearest(cuts, &ends, f)?,
            None => None,
        };
        let (total, exit) = match cuts.last() {
            Some(last) => (
                last.prefix
                    .checked_add(last.chosen.step.page_cost)
                    .ok_or(Error::Invalid)?,
                last.chosen.next_state.boundary,
            ),
            None => return Err(Error::Invalid),
        };
        let row = |at: &Cut, first: u128, rest: u128, exit, breaks, f: &mut Fuel| {
            let all = at
                .prefix
                .checked_add(first)
                .and_then(|n| n.checked_add(rest));
            Ok::<_, Error>(OptimumCandidate {
                state_in: entry_name(at.state, f)?,
                state_out: exit_name(exit, f)?,
                prefix_cost: cost(at.prefix)?,
                span_cost: cost(first)?,
                suffix_cost: cost(rest)?,
                total_cost: cost(all.ok_or(Error::Invalid)?)?,
                breaks,
            })
        };
        let mut rows = BoundedVec::new();
        let mut cut = 0;
        if let Some((at, tails)) = found {
            let shared = &ends[..at.page];
            cut = shared.last().copied().unwrap_or(0);
            let first = at.chosen.step.page_cost;
            f.reserve(size_of_val(&ends[..]))?;
            let rest = total
                .checked_sub(at.prefix)
                .and_then(|n| n.checked_sub(first))
                .ok_or(Error::Invalid)?;
            rows.push(row(&at, first, rest, exit, ends.clone(), f)?, f)?;
            for t in tails {
                let mut breaks = BoundedVec::new();
                breaks.try_reserve_exact(shared.len() + t.breaks.len(), f)?;
                for &end in shared.iter().chain(&t.breaks) {
                    breaks.push(end, f)?;
                }
                let exit = t.state.boundary;
                let rest = t.cost - t.first;
                rows.push(row(&at, t.first, rest, exit, breaks.into_vec(), f)?, f)?;
            }
        } else {
            let start = Cut {
                prefix: 0,
                state: PageDpState::flushed(1),
                ..cuts[0]
            };
            rows.push(row(&start, total, 0, exit, ends, f)?, f)?;
        }
        Ok(Self {
            cut,
            rows: rows.into_vec(),
            least_outside: match (&search, least_outside) {
                (Some(_), bound) => Some(cost(bound.map_or(total, |n| n.max(total)))?),
                (None, _) => None,
            },
        })
    }
}

fn lower(a: Option<u128>, b: Option<u128>) -> Option<u128> {
    a.into_iter().chain(b).min()
}

fn nat(n: impl Into<u128>, out: &mut BoundedBuf, f: &mut Fuel) -> Result<()> {
    let mut n = n.into();
    while n >= 128 {
        out.push((n as u8) | 128, f)?;
        n >>= 7;
    }
    out.push(n as u8, f)?;
    Ok(())
}

fn queues(q: FloatQueueCounts, out: &mut BoundedBuf, f: &mut Fuel) -> Result<()> {
    for n in [q.top, q.bottom, q.page, q.margin] {
        nat(n, out, f)?;
    }
    Ok(())
}

fn boundary(b: BoundaryState, out: &mut BoundedBuf, f: &mut Fuel) -> Result<()> {
    nat(b.page, out, f)?;
    nat(b.waiting_note_lines, out, f)?;
    out.push(
        match b.note_tail_state {
            NoteTailState::None => 0,
            NoteTailState::SplitContinued => 1,
            NoteTailState::DeferredOverflow => 2,
        },
        f,
    )?;
    queues(b.waiting_floats, out, f)?;
    out.push(u8::from(b.verso_slack_sp.is_some()), f)?;
    if let Some(slack) = b.verso_slack_sp {
        out.extend_from_slice(&slack.to_le_bytes(), f)?;
    }
    Ok(())
}

fn cost(n: u128) -> Result<WireRational> {
    Ok(WireRational::from_int(
        i128::try_from(n).map_err(|_| Error::Invalid)?,
    ))
}

pub(crate) fn page_frame(config: &PageModelConfig, p: &PageStep) -> Result<WirePageFrame> {
    Ok(WirePageFrame {
        page: p.page,
        width_sp: config.page_width_sp.0,
        height_sp: config.page_height_sp_for_page(p.page)?.0,
        line_count: p.line_count,
        overflow_boxes: 0,
        boundary_in: p.boundary_in,
        boundary_out: p.boundary_out,
    })
}

impl Encoding {
    fn write_page(
        self,
        p: &PageStep,
        frame: &WirePageFrame,
        line_height: i64,
        out: &mut BoundedBuf,
        f: &mut Fuel,
    ) -> Result<()> {
        for dimension in [frame.width_sp, frame.height_sp, line_height] {
            match self {
                Self::V1 => out.extend_from_slice(&dimension.to_le_bytes(), f)?,
                Self::V2 => nat(dimension as u64, out, f)?,
            }
        }
        nat(p.start_block as u64, out, f)?;
        nat(p.end_block as u64, out, f)?;
        nat(p.line_count, out, f)?;
        nat(p.slack_lines, out, f)?;
        match self {
            Self::V1 => out.extend_from_slice(&p.page_cost.to_le_bytes(), f)?,
            Self::V2 => {
                nat(p.page_cost, out, f)?;
                if p.boundary_in == BoundaryState::flushed(p.page)
                    && p.boundary_out == BoundaryState::flushed(p.page + 1)
                {
                    return nat(p.page, out, f);
                }
                out.push(0, f)?;
            }
        }
        boundary(p.boundary_in, out, f)?;
        boundary(p.boundary_out, out, f)
    }
}

impl Frame {
    pub fn paint(
        book: &IncrementalBook,
        generation: u64,
        encoding: Encoding,
        f: &mut Fuel,
    ) -> Result<Self> {
        let solution = book.committed_solution();
        let mut out = BoundedBuf::new();
        let magic = match encoding {
            Encoding::V1 => b"WBK\x01",
            Encoding::V2 => b"WBK\x02",
        };
        out.extend_from_slice(magic, f)?;
        out.extend_from_slice(&(solution.pages.len() as u64).to_le_bytes(), f)?;
        out.extend_from_slice(&(solution.target_digits.len() as u64).to_le_bytes(), f)?;
        for (target, digits) in &solution.target_digits {
            out.extend_from_slice(&target.to_le_bytes(), f)?;
            out.push(*digits, f)?;
        }
        let mut pages = BoundedVec::new();
        let mut offsets = BoundedVec::new();
        let mut ends = BoundedVec::new();
        pages.try_reserve_exact(solution.pages.len(), f)?;
        ends.try_reserve_exact(solution.pages.len(), f)?;
        offsets.try_reserve_exact(solution.pages.len().saturating_add(1), f)?;
        let mut blocks =
            (0..book.chapter_count()).flat_map(|c| book.chapter_blocks(c).into_iter().flatten());
        let mut next = 0;
        let mut sum = 0_u128;
        let mut scratch = BoundedVec::new();
        let mut state = PageDpState::flushed(1);
        let mut chapter = 0;
        let mut base = 0;
        let config = book.config();
        let bounds = match encoding {
            Encoding::V1 => None,
            Encoding::V2 => Some(book.completion_bounds(f)?),
        };
        let mut outside = bounds.as_ref().and_then(CompletionBounds::other_widths);
        let mut cuts = BoundedVec::new();
        for (i, p) in solution.pages.iter().enumerate() {
            if p.start_block != next
                || p.end_block < next
                || solution.break_ends.get(i) != Some(&p.end_block)
            {
                return Err(Error::Invalid);
            }
            if p.page == book.island_snapshots()[chapter].exit_boundary.page {
                base = next;
                chapter += 1;
            }
            let local = book.chapter_blocks(chapter).ok_or(Error::Invalid)?;
            while scratch.pop().is_some() {}
            weavon_flow::optimize::enumerate_page_transitions_into(
                local,
                next - base,
                state,
                config,
                &solution.target_digits,
                &mut scratch,
                f,
            )?;
            let at = scratch
                .iter()
                .position(|e| {
                    let mut step = e.step;
                    step.start_block += base;
                    step.end_block += base;
                    step == *p
                })
                .ok_or(Error::Invalid)?;
            let edge = scratch[at];
            if let Some(bounds) = &bounds
                && outside.is_none_or(|value| value > solution.total_cost)
            {
                for (_, e) in scratch.iter().enumerate().filter(|(i, _)| *i != at) {
                    let rest = bounds.after(chapter, e.step.end_block, &e.next_state)?;
                    let left = sum.checked_add(e.step.page_cost);
                    outside = lower(outside, rest.zip(left).and_then(|(a, b)| a.checked_add(b)));
                }
            }
            if chapter + 1 == book.chapter_count() && solution.pages.len() - i <= crate::rival::CUTS
            {
                cuts.push(
                    Cut {
                        prefix: sum,
                        page: i,
                        block: next - base,
                        state,
                        chosen: edge,
                    },
                    f,
                )?;
            }
            offsets.push(out.len(), f)?;
            nat(state.continuation_slots, &mut out, f)?;
            state = edge.next_state;
            let frame = page_frame(config, p)?;
            encoding.write_page(p, &frame, config.line_height_sp.0, &mut out, f)?;
            for _ in next..p.end_block {
                let b = blocks.next().ok_or(Error::Invalid)?;
                nat(b.id, &mut out, f)?;
                let lines = b.effective_lines(&solution.target_digits);
                if encoding == Encoding::V2 {
                    let extra = b.note_lines != 0
                        || b.continuation_lines_on_next != 0
                        || !b.floats.is_empty();
                    nat((u64::from(lines) << 1) | u64::from(extra), &mut out, f)?;
                    if !extra {
                        continue;
                    }
                } else {
                    nat(lines, &mut out, f)?;
                }
                nat(b.note_lines, &mut out, f)?;
                nat(b.continuation_lines_on_next, &mut out, f)?;
                queues(b.floats, &mut out, f)?;
            }
            next = p.end_block;
            sum = sum.checked_add(edge.step.page_cost).ok_or(Error::Invalid)?;
            ends.push((next as u64).checked_add(p.page).ok_or(Error::Invalid)?, f)?;
            pages.push(frame, f)?;
        }
        if state != solution.exit_state
            || sum != solution.total_cost
            || blocks.next().is_some()
            || ends.len() != solution.break_ends.len()
            || !solution.exit_state.boundary.is_flushed()
            || solution.exit_state.continuation_slots != 0
        {
            return Err(Error::Invalid);
        }
        offsets.push(out.len(), f)?;
        f.step(out.len())?;
        let mut islands = BoundedVec::new();
        for (i, ch) in book.island_snapshots().iter().enumerate() {
            let r = &ch.state_row;
            let start = usize::try_from(ch.entry_boundary.page - 1).map_err(|_| Error::Invalid)?;
            let end = usize::try_from(ch.exit_boundary.page - 1).map_err(|_| Error::Invalid)?;
            let ties = ends.get(start..end).ok_or(Error::Invalid)?;
            f.reserve(
                size_of_val(ties)
                    + size_of::<WireStateRow>()
                    + ch.island_id.len()
                    + ch.chapter_ref.len()
                    + 128,
            )?;
            islands.push(
                WireChapterIsland {
                    island_id: ch.island_id.clone(),
                    chapter_ref: ch.chapter_ref.clone(),
                    forced_break_before: i > 0,
                    page_key: ch.page_key,
                    entry_boundary: ch.entry_boundary,
                    exit_boundary: ch.exit_boundary,
                    state_rows: vec![WireStateRow {
                        row_id: format!("srow_c{i}_g{generation}"),
                        cut_id: r.cut_id.clone(),
                        window_min_sp: r.window_min_sp,
                        window_max_sp: r.window_max_sp,
                        least_outside_sp: match encoding {
                            Encoding::V1 if r.least_outside_cost.is_some() => r.least_outside_sp,
                            _ => r.window_max_sp,
                        },
                        best_cost: cost(r.best_cost)?,
                        tie_break_offsets: ties.to_vec(),
                    }],
                },
                f,
            )?;
        }
        let mut width_cuts = BoundedVec::new();
        for cut in book.width_cuts() {
            f.reserve(cut.cut_id.len())?;
            width_cuts.push(
                WireWidthCut {
                    cut_id: cut.cut_id.clone(),
                    cut_page: cut.cut_page,
                    digit_count_before: cut.digit_count_before,
                    digit_count_after: cut.digit_count_after,
                    affected_measure_sp: cut.affected_measure_sp.0,
                    reversible_on_undo: cut.reversible_on_undo,
                },
                f,
            )?;
        }
        let state = WireBookIncrementalState {
            islands: islands.into_vec(),
            width_cuts: width_cuts.into_vec(),
            cold_parity_digest_sha256: None,
        };
        let search = bounds.as_ref().map(|bounds| Search { book, bounds, base });
        let join = Join::build(search, &cuts, outside, ends.into_vec(), f)?;
        Ok(Self {
            bytes: out.into_vec(),
            offsets: offsets.into_vec(),
            pages: pages.into_vec(),
            state,
            join,
        })
    }
}
