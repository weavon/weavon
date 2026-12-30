use super::*;

const BAND: usize = 33;
const INF: u128 = u128::MAX;

#[derive(Clone, Debug, Default)]
pub(super) struct Prices {
    entries: BTreeMap<LocalTargetSig, BTreeMap<PageKey, u128>>,
}

impl Prices {
    pub(super) fn bytes(&self) -> usize {
        map_heap_bytes(&self.entries)
            + self
                .entries
                .iter()
                .map(|(k, v)| size_of_val(&k[..]) + map_heap_bytes(v))
                .sum::<usize>()
    }
}

struct Span {
    first: u64,
    blocks: usize,
    lines: u128,
    last_entry: u64,
    first_exit: u64,
    by_side: [[Option<u128>; 2]; 2],
    text_only: [u128; BAND],
}

impl Span {
    /// A target in block j lies between entry+j and exit-(blocks-j).
    /// The two extreme constraints suffice even when there are many targets.
    fn lower(&self, band: &Band<'_>, start: usize, end: usize) -> u128 {
        let page = self.first + start as u64;
        let pages = self.blocks + end - start;
        let exit = page + pages as u64;
        if page > self.last_entry || exit < self.first_exit {
            return INF;
        }
        let side = side_index(PageSide::from_page(page));
        let next = side_index(PageSide::from_page(exit));
        let base = self.by_side[side][next].unwrap_or(INF);
        let text = if start == end {
            self.text_only[start]
        } else {
            0
        };
        base.max(text).max(band.floor(page, pages, self.lines))
    }
}

struct Band<'a> {
    cfg: &'a PageModelConfig,
    cap: Vec<u128>,
}

impl Band<'_> {
    /// For integral slack s, (s-t)(s-t-1) is nonnegative. On the costlier
    /// side the same bound can charge up to 2q extra per line at t, since
    /// (s-t)(s-t+1) is also nonnegative. Here q is the quadratic weight.
    fn floor(&self, page: u64, pages: usize, lines: u128) -> u128 {
        let start = page as usize - 1;
        let n = pages as u128;
        let slack = (self.cap[start + pages] - self.cap[start]).saturating_sub(lines);
        let cfg = self.cfg;
        let r = (n + u128::from(page & 1)) / 2;
        let v = n - r;
        let t = slack / n;
        let quad = u128::from(cfg.slack_quadratic_weight);
        let lin_r = u128::from(cfg.recto_slack_linear_weight);
        let lin_v = u128::from(cfg.verso_slack_linear_weight);
        let linear = lin_r.min(lin_v);
        let expensive = if lin_r > lin_v { r } else { v };
        let premium = lin_r.abs_diff(lin_v).min(2 * quad);
        let price = ((2 * t + 1) * slack - n * t * (t + 1))
            .saturating_mul(quad)
            .saturating_add((expensive * t).saturating_mul(premium));
        let base = n * u128::from(cfg.base_page_cost)
            + r * u128::from(cfg.recto_page_cost)
            + v * u128::from(cfg.verso_page_cost);
        base.saturating_add(slack.saturating_mul(linear))
            .saturating_add(price)
    }
}

fn mandatory(
    blocks: &[FlowBlock],
    cfg: &PageModelConfig,
    digits: &BTreeMap<u32, u8>,
    page: u64,
    fuel: &mut Fuel,
) -> Result<u128, FlowError> {
    fuel.reserve(size_of::<(PageDpState, u128)>())?;
    let mut at = vec![(PageDpState::flushed(page), 0_u128)];
    let mut next: Vec<(PageDpState, u128)> = Vec::new();
    let mut scratch = BoundedVec::new();
    for i in 0..blocks.len() {
        next.clear();
        for &(state, g) in &at {
            while scratch.pop().is_some() {}
            enumerate_page_transitions_with_query(
                &TransitionQuery {
                    blocks,
                    start_block: i,
                    state,
                    config: cfg,
                    target_digits: digits,
                    enforce_target_digits: false,
                    remaining_budget: None,
                    row_min_tail: None,
                },
                &mut scratch,
                fuel,
            )?;
            for tr in scratch.iter().filter(|tr| tr.step.end_block == i + 1) {
                let cost = g.saturating_add(tr.step.page_cost);
                if let Some((_, old)) = next.iter_mut().find(|v| v.0 == tr.next_state) {
                    *old = cost.min(*old);
                } else {
                    if next.len() == 32 {
                        return Ok(0);
                    }
                    if next.len() == next.capacity() {
                        fuel.reserve(size_of::<(PageDpState, u128)>() * next.len().max(4))?;
                    }
                    next.push((tr.next_state, cost));
                }
            }
        }
        core::mem::swap(&mut at, &mut next);
    }
    Ok(at
        .into_iter()
        .filter(|(s, _)| s.boundary.is_flushed())
        .map(|(_, g)| g)
        .min()
        .unwrap_or(INF))
}

impl IncrementalBook {
    /// A forced text page consumes exactly one block. For each possible number of
    /// intervening queue pages, combine independent chapter prices in both
    /// directions. Ignoring a spread across the cut can only lower its price.
    /// At the first excluded span t is at most the minimum page capacity.
    /// Every extra page adds at least (2t+1) * min_cap - t(t+1) before weights.
    /// Without this proof the full search keeps all spans.
    pub(super) fn narrow_widths(
        &self,
        ranked: &mut [RankedAssignment],
        assignments: &[BTreeMap<u32, u8>],
        upper: Option<u128>,
        prices: &mut [Prices],
        fuel: &mut Fuel,
    ) -> Result<(), FlowError> {
        let cfg = &self.config;
        let Some(upper) = upper else { return Ok(()) };
        if !cfg.is_digit_sensitive() || !cfg.charge_last_page_slack || !cfg.require_final_flush {
            return Ok(());
        }
        let max_cap = cfg.recto_capacity_lines.max(cfg.verso_capacity_lines);
        let min_cap = cfg
            .recto_capacity_lines
            .min(cfg.verso_capacity_lines)
            .saturating_sub(
                *cfg.page_number_extra_slots_by_digits
                    .iter()
                    .max()
                    .unwrap_or(&0),
            );
        let mut count = 0_usize;
        let mut used = 0_u128;
        for ch in &self.chapters {
            let blocks = &ch.input.blocks;
            fuel.step(blocks.len())?;
            if blocks
                .windows(2)
                .any(|w| w[0].base_lines.saturating_add(w[1].base_lines) <= max_cap)
            {
                return Ok(());
            }
            for b in blocks {
                if b.continuation_lines_on_next > 0 {
                    return Ok(());
                }
                count += 1;
                let mut lines = b.base_lines;
                for r in &b.cross_refs {
                    lines =
                        lines.saturating_add(*r.extra_lines_by_digits.iter().max().unwrap_or(&0));
                }
                let floats = u128::from(b.floats.top) + u128::from(b.floats.bottom);
                used = used.saturating_add(
                    u128::from(lines)
                        + u128::from(b.note_lines)
                        + floats * u128::from(cfg.float_lines_per_item),
                );
            }
        }
        if count > u32::MAX as usize - BAND {
            return Ok(());
        }
        let excluded = count + BAND;
        fuel.step(excluded)?;
        fuel.reserve((excluded + 1) * size_of::<u128>())?;
        let mut cap = Vec::with_capacity(excluded + 1);
        cap.push(0);
        for p in 1..=excluded {
            cap.push(cap[p - 1] + u128::from(cfg.capacity_lines_for_page(p as u64)));
        }
        let band = Band { cfg, cap };
        let slack = band.cap[excluded].saturating_sub(used);
        if slack / (excluded as u128) > u128::from(min_cap)
            || band.floor(1, excluded, used) <= upper
        {
            return Ok(());
        }
        let len = self.chapters.len();
        for (lb, idx, bounds) in ranked {
            let assignment = &assignments[*idx];
            let mut first = 1;
            let mut total = 0_u128;
            fuel.reserve(len * size_of::<Span>() + (len + 1) * size_of::<[u128; BAND]>())?;
            let mut spans = Vec::with_capacity(len);
            for (i, ch) in self.chapters.iter().enumerate() {
                let blocks = &ch.input.blocks;
                let n = blocks.len();
                let mut lines = 0_u128;
                let mut last_entry = u64::MAX;
                let mut first_exit = 0;
                fuel.step(n)?;
                for (j, b) in blocks.iter().enumerate() {
                    let floats = u128::from(b.floats.top) + u128::from(b.floats.bottom);
                    lines = lines.saturating_add(
                        u128::from(b.effective_lines(assignment))
                            + u128::from(b.note_lines)
                            + floats * u128::from(cfg.float_lines_per_item),
                    );
                    if let Some(id) = b.target_id {
                        let width = assignment[&id];
                        let max = pow10_u64(width).map_or(u64::MAX, |v| v - 1);
                        let min = pow10_u64(width - 1).unwrap_or(u64::MAX);
                        last_entry = last_entry.min(max.saturating_sub(j as u64));
                        first_exit = first_exit.max(min.saturating_add((n - j) as u64));
                    }
                }
                total = total.saturating_add(lines);
                fuel.reserve(2 * ch.relevant_targets.len() * size_of::<(u32, u8)>())?;
                let key = (
                    true,
                    i == 0 && ch.has_targets,
                    ch.local_signature(assignment),
                );
                let by_side = ch
                    .side_bounds
                    .get(&key)
                    .ok_or_else(missing_bound)?
                    .entry_exits;
                spans.push(Span {
                    first,
                    blocks: n,
                    lines,
                    last_entry,
                    first_exit,
                    by_side,
                    text_only: [0; BAND],
                });
                first += n as u64;
            }
            let limit = (0..BAND)
                .find(|&d| {
                    let n = count + d;
                    let slack = band.cap[n].saturating_sub(total);
                    slack / (n as u128) <= u128::from(min_cap) && band.floor(1, n, total) > upper
                })
                .unwrap_or(BAND);
            let mut suffix = vec![[INF; BAND]; len + 1];
            suffix[len] = [0; BAND];
            for (i, span) in spans.iter_mut().enumerate().rev() {
                let ch = &self.chapters[i];
                let blocks = &ch.input.blocks;
                let entries = if i == 0 { limit.min(1) } else { limit };
                fuel.step(entries * limit * 2)?;
                if span.blocks <= 64
                    && blocks.iter().map(|b| u64::from(b.note_lines)).sum::<u64>() <= 8
                {
                    let widths = ch.local_signature(assignment);
                    if !prices[i].entries.contains_key(&widths) {
                        reserve_map_entry::<LocalTargetSig, BTreeMap<PageKey, u128>>(fuel)?;
                    }
                    let cached = prices[i].entries.entry(widths).or_default();
                    for d in 0..entries {
                        let page = span.first + d as u64;
                        let digits = digits_base10(page);
                        let key = if digits <= 6
                            && digits == digits_base10(page + span.blocks as u64 - 1)
                        {
                            PageKey::Class {
                                side: PageSide::from_page(page),
                                digits,
                            }
                        } else {
                            PageKey::Exact { page }
                        };
                        span.text_only[d] = match cached.entry(key) {
                            BTreeEntry::Occupied(e) => *e.get(),
                            BTreeEntry::Vacant(e) => {
                                reserve_map_entry::<PageKey, u128>(fuel)?;
                                *e.insert(mandatory(blocks, cfg, assignment, page, fuel)?)
                            }
                        };
                    }
                }
                for d in 0..entries {
                    suffix[i][d] = (d..limit)
                        .map(|k| span.lower(&band, d, k).saturating_add(suffix[i + 1][k]))
                        .min()
                        .unwrap_or(INF);
                }
            }
            let mut prefix = [INF; BAND];
            prefix[0] = 0;
            for (i, span) in spans.iter().enumerate() {
                let mut next = [None; 2];
                let mut following = [INF; BAND];
                for (d, &cost) in prefix.iter().take(limit).enumerate() {
                    if cost.saturating_add(suffix[i][d]) > upper {
                        continue;
                    }
                    let side = side_index(PageSide::from_page(span.first + d as u64));
                    next[side] = opt_min(next[side], Some(suffix[i][d]));
                    for (k, value) in following.iter_mut().enumerate().take(limit).skip(d) {
                        *value = (*value).min(cost.saturating_add(span.lower(&band, d, k)));
                    }
                }
                prefix = following;
                for (v, tight) in bounds[i].iter_mut().zip(next) {
                    *v = v.zip(tight).map(|(a, b)| a.max(b));
                }
            }
            *lb = bounds[0][0];
        }
        Ok(())
    }
}
