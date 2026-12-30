use super::*;
use core::ops::Range;
use paragraph::Measures;
use shape::Measure;
use text::Story;

pub(crate) struct Window {
    pub page: usize,
    pub page_top: Sp,
    pub before: Sp,
    pub top: Range<i64>,
    pub bottom: Range<i64>,
    pub width: Sp,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Origin {
    page: usize,
    low: i64,
    high: i64,
}
impl Window {
    fn intersect(&self, origin: Origin, y: Sp, end: Sp) -> Option<Origin> {
        if origin.page != self.page {
            return None;
        }
        let low = origin
            .low
            .max(self.top.start - y.0)
            .max(self.bottom.start - (end.0 - 1));
        let until = |edge: i64, offset: i64| {
            if edge == i64::MAX {
                edge
            } else {
                edge - offset
            }
        };
        let high = origin
            .high
            .min(until(self.top.end, y.0))
            .min(until(self.bottom.end, end.0 - 1));
        (low < high).then_some(Origin {
            page: self.page,
            low,
            high,
        })
    }
}

#[derive(Clone, Copy)]
struct Metrics {
    width: Sp,
    height: Sp,
    debit: Sp,
}
impl Metrics {
    fn of(line: &Line, limit: Sp) -> Self {
        let edge = if line.logical.ends_with([
            '.', ',', ';', ':', '!', '?', '。', '、', '」', '』', '،', '؟',
        ]) {
            line.runs
                .last()
                .and_then(|r| r.glyphs.last())
                .map_or(Sp::ZERO, |g| g.x_advance_sp)
        } else {
            Sp::ZERO
        };
        Self {
            width: line.width,
            height: line.height,
            debit: edge.min(limit),
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    end: usize,
    metrics: Metrics,
    stretch: Sp,
    flagged: bool,
    last: bool,
}
/// Each probe drops its shape cache and glyph buffers before the next one.
/// Only metrics escape. Charge the largest scratch allocation and every step.
struct Scratch {
    reserved: usize,
    depth: usize,
}

impl Scratch {
    fn new(f: &mut Fuel) -> Result<Self> {
        let mut depth = 0;
        while depth < 126 && f.enter().is_ok() {
            depth += 1;
        }
        for _ in 0..depth {
            f.leave()?;
        }
        Ok(Self { reserved: 0, depth })
    }

    fn probe(
        &mut self,
        measure: &mut Measure<'_>,
        story: &Story<'_>,
        span: Range<usize>,
        m: Micro<'_>,
        limit: Sp,
        f: &mut Fuel,
    ) -> Result<Metrics> {
        let bytes = f.bytes_left() + self.reserved;
        let steps = f.steps_left();
        let mut scratch = Fuel::new(bytes, steps, self.depth);
        let mut probe = Measure::new(measure.p, measure.shaper, measure.labels);
        let result = probe
            .line(story, span, m, &mut scratch)
            .map(|l| Metrics::of(&l, limit));
        measure.stats.shaped_clusters += probe.stats.shaped_clusters;
        measure.stats.cache_hits += probe.stats.cache_hits;
        let used = bytes - scratch.bytes_left();
        f.reserve(used.saturating_sub(self.reserved))?;
        self.reserved = self.reserved.max(used);
        f.step(steps - scratch.steps_left())?;
        result
    }
}

fn graph(
    measure: &mut Measure<'_>,
    story: &Story<'_>,
    m: Micro<'_>,
    area: &Measures<'_>,
    f: &mut Fuel,
) -> Result<(Vec<Vec<Edge>>, Error)> {
    let n = story.cuts.len() - 1;
    charge(f, 24, n)?;
    let mut edges = vec![Vec::new(); n];
    let mut cache = BTreeMap::new();
    let mut scratch = Scratch::new(f)?;
    let mut failed = Error::Unbreakable;
    let mut reachable = BTreeSet::from([0]);
    let limit = measure.p.optical_limit.min(area.margin);
    let glue = flow::GlueItem::new(Sp::ZERO, area.width, Sp::ZERO)?;
    let cancel = glue.cancel_stretch(Sp::ZERO)?;
    for (start, out) in edges.iter_mut().enumerate() {
        if !reachable.contains(&start) {
            continue;
        }
        let mut stretch = Sp::ZERO;
        for end in start + 1..=n {
            f.step(1)?;
            let cut = &story.cuts[end];
            let span = story.span(start, end);
            let reusable = story.chunks.len() == 1
                && story.cuts[start].isolates.is_empty()
                && cut.isolates.is_empty()
                && !cut.hyphen;
            let text = &story.text[span];
            let metrics = if reusable && let Some(result) = cache.get(text) {
                f.step(text.len())?;
                *result
            } else {
                let result = match scratch.probe(measure, story, start..end, m, limit, f) {
                    Ok(metrics) => Some(metrics),
                    Err(Error::ClippedInk) => {
                        failed = Error::ClippedInk;
                        None
                    }
                    Err(e) => return Err(e),
                };
                if reusable {
                    f.reserve(80)?;
                    cache.insert(text, result);
                }
                result
            };
            let available = if end == n {
                Sp(area.width.0.saturating_mul(16))
            } else {
                add(stretch, glue.stretch)?
            };
            if let Some(metrics) = metrics
                && sub(metrics.width, metrics.debit)? <= area.width
            {
                f.reserve(64)?;
                out.push(Edge {
                    end,
                    metrics,
                    stretch: available,
                    flagged: cut.hyphen,
                    last: end == n,
                });
                reachable.insert(end);
            }
            if end < n {
                stretch = add(available, cancel.stretch)?;
            }
        }
    }
    Ok((edges, failed))
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    end: usize,
    origin: Origin,
    height: Sp,
    fitness: u8,
}
#[derive(Clone, Copy, Default)]
struct Path {
    state: State,
    parent: usize,
    rank: usize,
    demerits: u128,
    bleed: Sp,
    penalty: u128,
}
impl Path {
    fn cost(self) -> u128 {
        self.demerits + self.penalty
    }
    fn extend(
        self,
        edge: Edge,
        width: Sp,
        config: &flow::ParagraphOptimizeConfig,
        flagged: bool,
    ) -> Result<Option<Self>> {
        let metrics = edge.metrics;
        let bleed = sub(metrics.width, width)?.max(Sp::ZERO);
        if width.0 <= 0 || bleed > metrics.debit {
            return Ok(None);
        }
        let raw = flow::RawLineMeasure {
            natural_width: sub(metrics.width, bleed)?,
            box_width: metrics.width,
            stretch: if edge.last {
                edge.stretch
            } else {
                edge.stretch.min(width)
            },
            shrink: Sp::ZERO,
            char_count: 0,
        };
        let fit =
            flow::evaluate_line_fit(raw, width, config.micro_bounds, config.tolerance_badness)?;
        if !fit.is_feasible {
            return Ok(None);
        }
        let mut line = (u128::from(config.line_penalty) + u128::from(fit.badness)).pow(2);
        if edge.flagged {
            line += 50 * 50;
            if flagged {
                line += u128::from(config.flagged_demerit);
            }
        }
        if self.state.fitness.abs_diff(fit.fitness_class) > 1 {
            line += u128::from(config.fitness_demerit);
        }
        let demerits = self.demerits.checked_add(line).ok_or(Error::Arithmetic)?;
        let penalty = self
            .penalty
            .checked_add(bleed.0 as u128)
            .ok_or(Error::Arithmetic)?;
        demerits.checked_add(penalty).ok_or(Error::Arithmetic)?;
        Ok(Some(Self {
            state: State {
                end: edge.end,
                fitness: fit.fitness_class,
                height: add(self.state.height, metrics.height)?,
                ..self.state
            },
            demerits,
            bleed,
            penalty,
            ..self
        }))
    }
}

fn sequence(paths: &[Path], mut id: usize) -> Vec<(usize, Sp)> {
    let mut steps = Vec::new();
    while paths[id].state.end != 0 {
        let p = paths[id];
        steps.push((p.state.end, p.bleed));
        id = p.parent;
    }
    steps.reverse();
    steps
}

#[derive(Clone, Copy)]
struct Link {
    parent: usize,
    demerits: u128,
    bleed: Sp,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Turn {
    first: Sp,
    start: usize,
    page: usize,
    used: Sp,
}

/// The first and last pages may share space with other blocks. For fixed
/// outer heights only the excess of completed interior pages survives a turn.
fn page_paths(
    input: &ValidatedFit,
    paths: &mut Vec<Path>,
    links: &[Vec<Link>],
    finals: &[(i32, usize)],
    f: &mut Fuel,
) -> Result<Vec<(i32, usize)>> {
    let design = &input.design;
    let alone = input.blocks.len() == 1;
    if alone
        && input.target == 1
        && design.anchors.is_empty()
        && finals
            .iter()
            .any(|&(_, id)| paths[id].state.height <= design.capacities[0])
    {
        return Ok(Vec::new());
    }
    charge(f, 32, links.len())?;
    let mut needed = vec![false; links.len()];
    for &(_, id) in finals {
        needed[id] = true;
    }
    for id in (0..links.len()).rev() {
        if needed[id] {
            for link in &links[id] {
                needed[link.parent] = true;
            }
        }
    }
    let mut turns = vec![BTreeMap::<Turn, (Sp, usize)>::new(); links.len()];
    let starts = if alone && !input.policy.allow_blanks {
        1
    } else {
        design.capacities.len()
    };
    for (id, incoming) in links.iter().enumerate() {
        if !needed[id] {
            continue;
        }
        let mut next = BTreeMap::<Turn, (Sp, Path)>::new();
        for link in incoming {
            let prefix = paths[link.parent].state;
            if prefix.end == 0 {
                continue;
            }
            let height = sub(paths[id].state.height, prefix.height)?;
            let mut keep = |turn: Turn, excess: Sp, parent: usize| -> Result<()> {
                f.step(1)?;
                if turn.page > input.target
                    && (excess.0 > 0 || turn.used > design.capacity(turn.page)?)
                {
                    return Ok(());
                }
                let prior = paths[parent];
                let candidate = Path {
                    parent,
                    demerits: prior
                        .demerits
                        .checked_add(link.demerits)
                        .ok_or(Error::Arithmetic)?,
                    bleed: link.bleed,
                    penalty: prior
                        .penalty
                        .checked_add(link.bleed.0 as u128)
                        .ok_or(Error::Arithmetic)?,
                    ..paths[id]
                };
                candidate
                    .demerits
                    .checked_add(candidate.penalty)
                    .ok_or(Error::Arithmetic)?;
                if let Some((old_excess, old)) = next.get(&turn) {
                    if (*old_excess, old.cost()) <= (excess, candidate.cost()) {
                        return Ok(());
                    }
                } else {
                    f.reserve(320)?;
                }
                next.insert(turn, (excess, candidate));
                Ok(())
            };
            let last = |page: usize| {
                if input.policy.allow_blanks {
                    (page + 1).max(design.capacities.len())
                } else {
                    page + 1
                }
            };
            for start in 1..=starts {
                for page in start + 1..=last(start) {
                    if page <= input.target || prefix.height <= design.capacity(start)? {
                        keep(
                            Turn {
                                first: prefix.height,
                                start,
                                page,
                                used: height,
                            },
                            Sp::ZERO,
                            link.parent,
                        )?;
                    }
                }
            }
            for (&turn, &(excess, parent)) in &turns[link.parent] {
                keep(
                    Turn {
                        used: add(turn.used, height)?,
                        ..turn
                    },
                    excess,
                    parent,
                )?;
                let overflow = sub(turn.used, design.capacity(turn.page)?)?.max(Sp::ZERO);
                for page in turn.page + 1..=last(turn.page) {
                    keep(
                        Turn {
                            page,
                            used: height,
                            ..turn
                        },
                        add(excess, overflow)?,
                        parent,
                    )?;
                }
            }
        }
        for (turn, (excess, path)) in next {
            turns[id].insert(turn, (excess, paths.len()));
            paths.push(path);
        }
    }
    let mut result = Vec::new();
    for &(looseness, id) in finals {
        for &(_, alt) in turns[id].values() {
            result.push((looseness, alt));
        }
    }
    Ok(result)
}

pub(crate) fn search(
    measure: &mut Measure<'_>,
    story: &Story<'_>,
    m: Micro<'_>,
    area: &Measures<'_>,
    f: &mut Fuel,
) -> Result<Vec<Lines>> {
    let (edges, failed) = graph(measure, story, m, area, f)?;
    let profile = flow::MultilingualFitProfile::new(flow::OptimizeChooser::new(
        flow::ParagraphOptimizeConfig {
            tolerance_badness: 10_000,
            ..Default::default()
        },
    ));
    let config = &profile.chooser().paragraph;
    let mut origins = BTreeSet::from([Origin::default()]);
    for window in &area.windows {
        origins.insert(Origin {
            page: window.page,
            low: 0,
            high: i64::MAX,
        });
    }
    let later = &area.windows[area.windows.partition_point(|w| w.page == 1)..];
    let mut paths: Vec<_> = origins
        .into_iter()
        .map(|origin| Path {
            state: State {
                origin,
                fitness: 1,
                ..Default::default()
            },
            ..Default::default()
        })
        .collect();
    let mut heights = edges.iter().flatten().map(|edge| edge.metrics.height);
    let mixed = heights
        .next()
        .is_some_and(|first| heights.any(|h| h != first));
    let pagination = area.input.filter(|_| mixed);
    let mut links = vec![Vec::new(); paths.len()];
    let mut layer = 0..paths.len();
    let mut finals = BTreeMap::<Origin, Vec<(usize, usize)>>::new();
    let mut best = u128::MAX;
    let extra = measure.p.looseness.iter().copied().max().unwrap_or(0) as usize;
    for count in 1..=edges.len() {
        if layer.is_empty()
            || area.windows.is_empty() && (count.saturating_sub(extra) as u128) * 100 > best
        {
            break;
        }
        let mut next = BTreeMap::<State, (Path, Vec<Link>)>::new();
        for parent in layer {
            let path = paths[parent];
            let start = path.state.end;
            if start == edges.len() {
                continue;
            }
            let flagged = story.cuts[start].hyphen;
            for &edge in &edges[start] {
                let mut try_width = |origin: Origin, width: Sp| -> Result<()> {
                    f.step(1)?;
                    let Some(mut candidate) = path.extend(edge, width, config, flagged)? else {
                        return Ok(());
                    };
                    if width < area.width && candidate.bleed.0 > 0 {
                        return Ok(());
                    }
                    candidate.state.origin = origin;
                    candidate.parent = parent;
                    let (best, incoming) = match next.entry(candidate.state) {
                        alloc::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                        alloc::collections::btree_map::Entry::Vacant(entry) => {
                            f.reserve(256)?;
                            entry.insert((candidate, Vec::new()))
                        }
                    };
                    if pagination.is_some() {
                        f.reserve(64)?;
                        incoming.push(Link {
                            parent,
                            demerits: candidate.demerits - path.demerits,
                            bleed: candidate.bleed,
                        });
                    }
                    if (candidate.cost(), candidate.rank) < (best.cost(), best.rank) {
                        *best = candidate;
                    }
                    Ok(())
                };
                if path.state.origin.page == 0 {
                    try_width(Origin::default(), area.width)?;
                    if start != 0 && !later.is_empty() {
                        let y = path.state.height;
                        let bottom = add(y, edge.metrics.height)?;
                        for window in later.iter().filter(|w| y <= w.before) {
                            let low = sub(window.page_top, y)?.0;
                            let origin = Origin {
                                page: window.page,
                                low,
                                high: low + 1,
                            };
                            if let Some(origin) = window.intersect(origin, y, bottom) {
                                try_width(origin, window.width)?;
                            }
                        }
                        f.step(later.len())?;
                    }
                } else {
                    let bottom = add(path.state.height, edge.metrics.height)?;
                    for window in &area.windows {
                        if let Some(origin) =
                            window.intersect(path.state.origin, path.state.height, bottom)
                        {
                            try_width(origin, window.width)?;
                        }
                    }
                    f.step(area.windows.len())?;
                }
            }
        }
        let start = paths.len();
        let mut winners: Vec<_> = next.into_values().collect();
        winners.sort_unstable_by_key(|(p, _)| (p.rank, p.state.end));
        let mut prior = None;
        let mut rank = 0;
        for (mut p, incoming) in winners {
            if pagination.is_some() {
                links.push(incoming);
            }
            let key = (p.rank, p.state.end);
            if prior != Some(key) {
                rank += 1;
                prior = Some(key);
            }
            p.rank = rank;
            let id = paths.len();
            paths.push(p);
            if p.state.end == edges.len() {
                best = best.min(p.demerits);
                finals.entry(p.state.origin).or_default().push((count, id));
            }
        }
        layer = start..paths.len();
    }
    let mut selected = BTreeMap::new();
    let mut allowed = Vec::new();
    for group in finals.into_values() {
        let Some(&(ordinary, _)) = group
            .iter()
            .min_by_key(|&&(_, id)| (paths[id].demerits, paths[id].rank))
        else {
            continue;
        };
        for (count, id) in group {
            let Ok(looseness) = i32::try_from(count as i128 - ordinary as i128) else {
                continue;
            };
            if !measure.p.looseness.contains(&looseness) {
                continue;
            }
            if pagination.is_some() {
                allowed.push((looseness, id));
            }
            let p = paths[id];
            let key = (looseness, p.state.height, p.state.origin);
            if let Some(&old) = selected.get(&key) {
                let prior: Path = paths[old];
                if (prior.cost(), prior.rank) <= (p.cost(), p.rank) {
                    continue;
                }
            }
            selected.insert(key, id);
        }
    }
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    let alternatives = match pagination {
        Some(input) => page_paths(input, &mut paths, &links, &allowed, f)?,
        None => Vec::new(),
    };
    for (looseness, id) in selected
        .into_iter()
        .map(|((l, _, _), id)| (l, id))
        .chain(alternatives)
    {
        let p = paths[id];
        let steps = sequence(&paths, id);
        if !seen.insert((looseness, p.demerits, steps.clone())) {
            continue;
        }
        let mut lines = Vec::new();
        let mut start = 0;
        for (end, bleed) in steps {
            let mut line = measure.line(story, start..end, m, f)?;
            line.protrusion = bleed;
            lines.push(line);
            start = end;
        }
        let penalty = (u128::from(looseness.unsigned_abs()) * u128::from(measure.p.looseness_cost))
            .checked_add(p.penalty)
            .ok_or(Error::Arithmetic)?;
        result.push(Lines {
            lines,
            looseness,
            demerits: p.demerits,
            penalty,
        });
    }
    if result.is_empty() {
        Err(failed)
    } else {
        Ok(result)
    }
}
