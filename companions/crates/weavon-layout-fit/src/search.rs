use super::*;
use alloc::rc::Rc;
use objects::{Variant, obstacles};
use shape::Measure;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub block: usize,
    pub row: usize,
    pub repeated: bool,
    pub bounds: BboxSp,
    pub unit: Unit,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub number: usize,
    pub capacity: Sp,
    pub used: Sp,
    pub placements: Vec<Placement>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub page_count: usize,
    pub total_cost: u128,
    pub breaks: Vec<usize>,
    pub choices: Vec<Choice>,
    pub setting: Setting,
    pub looseness: Vec<i32>,
    pub tuple: usize,
}
impl Point {
    fn cmp_path(&self, other: &Self) -> core::cmp::Ordering {
        self.total_cost
            .cmp(&other.total_cost)
            .then_with(|| self.breaks.cmp(&other.breaks))
            .then_with(|| self.choices.cmp(&other.choices))
            .then_with(|| self.setting.cmp(&other.setting))
            .then_with(|| self.tuple.cmp(&other.tuple))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bound {
    pub increase_sp: i64,
    pub ends: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainRow {
    pub choices: Vec<Choice>,
    pub setting: Setting,
    pub variants: Vec<usize>,
    pub wording: u128,
    pub micro: u128,
    pub layout: u128,
    pub minimum_pages: Option<usize>,
    pub relaxation: Option<Bound>,
    pub layers: Vec<BTreeMap<usize, Bound>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TooFullWitness {
    pub minimum_achievable_pages: usize,
    pub capacities: Vec<Sp>,
    pub available_budget: i128,
    pub minimum_required_bound: i128,
    pub required_reduction_sp: i64,
    pub partition: Vec<usize>,
    pub minimizing_tuple: usize,
    pub cases: Vec<(String, i128)>,
    pub table_digest: Digest32,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub design: Design,
    pub pages: Vec<Page>,
    pub selected: Point,
    pub frontier: Vec<Point>,
    pub rows: Vec<DomainRow>,
    pub bytes: Vec<u8>,
    pub stats: Stats,
    pub(crate) inventory: Rc<Inventory>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Trial {
    pub choices: Vec<Choice>,
    pub setting: Setting,
    pub variants: Vec<usize>,
    pub wording: u128,
    pub micro: u128,
    pub layout: u128,
    pub stack: Vec<Digest32>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inventory {
    pub(crate) input: ValidatedFit,
    pub(crate) domain: Domain,
    pub(crate) design: Design,
    pub(crate) trials: Vec<Trial>,
    pub(crate) catalog: BTreeMap<Digest32, Variant>,
    pub(crate) stats: Stats,
    pub(crate) deltas: Vec<i64>,
}
impl Inventory {
    pub(crate) fn page_limit(&self, items: usize) -> Result<usize> {
        let extra = if self.input.policy.allow_blanks {
            self.design
                .capacities
                .len()
                .saturating_sub(1)
                .max(self.last_anchor())
        } else {
            self.design.anchors.len()
        };
        let limit = items.checked_add(extra).ok_or(Error::Arithmetic)?;
        Ok(if self.input.policy.allow_blanks {
            limit.max(self.input.target)
        } else {
            limit
        })
    }
    fn last_anchor(&self) -> usize {
        self.design
            .anchors
            .iter()
            .map(|a| a.page)
            .max()
            .unwrap_or(0)
    }
    pub(crate) fn relaxation(&self, done: &Bound) -> Result<Bound> {
        let mut bound = done.clone();
        let start = self.input.target;
        for anchor in self.design.anchors.iter().filter(|a| a.page > start) {
            let top = self.design.margins(anchor.page).top;
            let bottom = anchor.bounds.bottom().ok_or(Error::Arithmetic)?;
            let end = anchor.page - 1;
            let mut distance = i128::from(sub(bottom, top)?.0.max(1));
            for cap in self.design.capacities.iter().take(end).skip(start) {
                distance += i128::from(cap.0);
            }
            let repeated = end.saturating_sub(start.max(self.design.capacities.len()));
            distance += repeated as i128 * i128::from(self.design.capacity(anchor.page)?.0);
            bound.increase_sp = bound
                .increase_sp
                .max(i64::try_from(distance).map_err(|_| Error::Arithmetic)?);
        }
        Ok(bound)
    }
    pub fn tuples(&self) -> usize {
        self.trials.len()
    }
}
fn sum_cost(a: u128, b: u128) -> Result<u128> {
    a.checked_add(b).ok_or(Error::Arithmetic)
}

pub fn measure_domain(
    input: &ValidatedFit,
    domain: &Domain,
    shaper: &mut dyn Shaper,
    labels: &mut dyn LabelMeasurer,
    f: &mut Fuel,
) -> Result<Inventory> {
    let before = f.steps_left();
    let slots = input.validate(domain, f)?;
    let p = &input.policy;
    require(shaper.font_metrics_digest() == p.font_digest, "font pin")?;
    let design = if p.mirror_spreads {
        let d = input.design.reflected()?;
        if d.reflected()? != input.design {
            return Err(Error::Mismatch);
        }
        d
    } else {
        input.design.clone()
    };
    let mut measure = Measure::new(p, shaper, labels);
    let neutral = Domain::default();
    let base = Micro {
        at: Setting {
            hz_scale: 10000,
            tracking: 0,
            leading: 10000,
        },
        domain: &neutral,
    };
    let mut deltas = Vec::new();
    let mut primary = BTreeMap::new();
    for c in &input.candidates {
        let w = measure.shape(&c.text, c.language, p.em, base, f)?.width;
        let first = primary.entry(&c.choice.slot).or_insert(w);
        deltas.push(sub(w, *first)?.0);
    }
    let mut trials = Vec::new();
    let mut catalog = BTreeMap::new();
    let mut failure = Error::Unbreakable;
    let mut legal = false;
    let sizes: Vec<_> = slots.iter().map(|(_, g)| g.len()).collect();
    product(&sizes, f, |indices, f| {
        let a: Assignment = slots
            .iter()
            .zip(indices)
            .map(|((s, g), &i)| (*s, g[i]))
            .collect();
        let choices: Vec<_> = a.values().map(|c| c.choice.clone()).collect();
        let wording = a
            .values()
            .try_fold(0, |v, c| sum_cost(v, c.penalty.into()))?;
        for hz_scale in domain.hz_scale.values() {
            for tracking in domain.tracking.values() {
                for leading in domain.leading.values() {
                    f.step(1)?;
                    let setting = Setting {
                        hz_scale,
                        tracking,
                        leading,
                    };
                    let m = Micro {
                        at: setting,
                        domain,
                    };
                    let micro = m.cost(p.micro_weight)?;
                    let mut blocks = Vec::new();
                    for b in &input.blocks {
                        match measure.variants(b, &a, m, &design, input, f) {
                            Ok(v) => {
                                let mut ids = Vec::new();
                                let mut seen = BTreeSet::new();
                                for variant in v {
                                    let digest = encode::subtree(&variant, f)?;
                                    if seen.insert(digest) {
                                        ids.push(digest);
                                    }
                                    catalog.entry(digest).or_insert(variant);
                                }
                                blocks.push(ids);
                            }
                            Err(
                                e
                                @ (Error::Unbreakable | Error::ClippedInk | Error::LabelCollision),
                            ) => {
                                failure = e;
                                blocks.clear();
                                break;
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    let sizes: Vec<_> = blocks.iter().map(Vec::len).collect();
                    product(&sizes, f, |ids, f| {
                        charge(f, 160, 1)?;
                        charge(f, 48, choices.len())?;
                        let stack: Vec<_> = blocks.iter().zip(ids).map(|(b, &i)| b[i]).collect();
                        let layout = stack
                            .iter()
                            .try_fold(0, |v, b| sum_cost(v, catalog[b].cost))?;
                        legal |= !stack.is_empty();
                        trials.push(Trial {
                            choices: choices.clone(),
                            setting,
                            variants: ids.to_vec(),
                            wording,
                            micro,
                            layout,
                            stack,
                        });
                        Ok(())
                    })?;
                }
            }
        }
        Ok(())
    })?;
    if !legal {
        return Err(failure);
    }
    f.reserve(input.source.len())?;
    measure.stats.tuples = trials.len();
    measure.stats.fuel_steps = before - f.steps_left();
    Ok(Inventory {
        input: input.clone(),
        domain: domain.clone(),
        design,
        trials,
        catalog,
        stats: measure.stats,
        deltas,
    })
}

#[derive(Clone, Copy)]
struct Item<'a> {
    block: usize,
    row: usize,
    variant: &'a Variant,
}
impl<'a> Item<'a> {
    fn unit(self) -> &'a Unit {
        &self.variant.units[self.row]
    }
}
fn items<'a>(inv: &'a Inventory, t: &Trial) -> Vec<Item<'a>> {
    t.stack
        .iter()
        .enumerate()
        .flat_map(|(block, id)| {
            let v = &inv.catalog[id];
            (0..v.units.len()).map(move |row| Item {
                block,
                row,
                variant: v,
            })
        })
        .collect()
}

struct Band {
    page: usize,
    top: Sp,
    left: Sp,
    right: Sp,
    width: Sp,
    rtl: bool,
    obstacles: Vec<BboxSp>,
}
impl Band {
    fn new(design: &Design, page: usize) -> Result<Self> {
        let margins = design.margins(page);
        Ok(Self {
            page,
            top: margins.top,
            left: margins.left,
            right: sub(design.spread.page_width, margins.right)?,
            width: design.spread.page_width,
            rtl: design.spread.direction == TextDirection::Rtl,
            obstacles: obstacles(design, page),
        })
    }
    fn place(&self, unit: &Unit, used: Sp, f: &mut Fuel) -> Result<BboxSp> {
        let bleed = match &unit.content {
            Content::Text(line) => line.protrusion,
            _ => Sp::ZERO,
        };
        let mut y = add(self.top, used)?;
        let (left, right) = if self.rtl {
            (sub(self.left, bleed)?, self.right)
        } else {
            (self.left, add(self.right, bleed)?)
        };
        if left.0 < 0 || right > self.width || unit.width > sub(right, left)? {
            return Err(Error::Unbreakable);
        }
        loop {
            let bottom = add(y, unit.height)?;
            let mut bands =
                flow::available_wrap_intervals(y, bottom, left, right, &self.obstacles, f)?;
            if self.rtl {
                bands.reverse();
            }
            for interval in bands {
                if interval.width().is_some_and(|w| w >= unit.width) {
                    let mut b = BboxSp::new(interval.start_x, y, unit.width, unit.height)?;
                    if self.rtl {
                        let origin = flow::mirror_bbox(
                            BboxSp::new(
                                interval.start_x,
                                y,
                                interval.width().ok_or(Error::Arithmetic)?,
                                unit.height,
                            )?,
                            self.width,
                        )?;
                        b.x = origin.x;
                        b = flow::mirror_bbox(b, self.width)?;
                    }
                    if bleed.0 == 0
                        || (!self.rtl && b.right() == Some(right))
                        || (self.rtl && b.x == left)
                    {
                        return Ok(b);
                    }
                }
            }
            y = self
                .obstacles
                .iter()
                .filter_map(|b| b.bottom())
                .filter(|&end| end > y)
                .min()
                .ok_or(Error::Unbreakable)?;
        }
    }
    fn segment(
        &self,
        items: &[Item<'_>],
        start: usize,
        stop: usize,
        f: &mut Fuel,
        mut place: impl FnMut(Item<'_>, &Unit, BboxSp, bool) -> Result<()>,
        mut end: impl FnMut(usize, Sp) -> Result<()>,
    ) -> Result<Sp> {
        let mut y = Sp::ZERO;
        if start == stop {
            return Ok(y);
        }
        let first = items[start];
        let headers = if first.row >= first.variant.headers {
            first.variant.headers
        } else {
            0
        };
        for &header in &items[start - first.row..start - first.row + headers] {
            let b = self.place(header.unit(), y, f)?;
            y = sub(b.bottom().ok_or(Error::Arithmetic)?, self.top)?;
            place(header, header.unit(), b, true)?;
        }
        let mut index = start;
        while index < stop {
            let item = items[index];
            if let Some((count, whole)) = item.variant.whole_rows.get(&item.row)
                && *count <= stop - index
            {
                let whole_box = self.place(whole, y, f)?;
                let bottom = sub(whole_box.bottom().ok_or(Error::Arithmetic)?, self.top)?;
                let mut split = y;
                for (k, part) in items[index..index + count].iter().enumerate() {
                    let b = self.place(part.unit(), split, f)?;
                    split = sub(b.bottom().ok_or(Error::Arithmetic)?, self.top)?;
                    if k + 1 < *count {
                        end(index + k + 1, split)?;
                    }
                }
                if bottom <= split {
                    place(item, whole, whole_box, false)?;
                    y = bottom;
                } else {
                    for &part in &items[index..index + count] {
                        let b = self.place(part.unit(), y, f)?;
                        y = sub(b.bottom().ok_or(Error::Arithmetic)?, self.top)?;
                        place(part, part.unit(), b, false)?;
                    }
                }
                index += count;
            } else {
                let b = self.place(item.unit(), y, f)?;
                y = sub(b.bottom().ok_or(Error::Arithmetic)?, self.top)?;
                place(item, item.unit(), b, false)?;
                index += 1;
            }
            if item.row >= item.variant.headers {
                end(index, y)?;
            }
        }
        Ok(y)
    }
}

fn flow_bound(
    stack: &[Item<'_>],
    design: &Design,
    target: usize,
    f: &mut Fuel,
) -> Result<Option<(usize, i64)>> {
    let cap = design.capacity(1)?;
    if !design.anchors.is_empty()
        || design.capacities.iter().any(|v| *v != cap)
        || stack.iter().any(|i| {
            i.variant.headers != 0 || !i.variant.whole_rows.is_empty() || i.unit().height > cap
        })
    {
        return Ok(None);
    }
    let mut pages = 1usize;
    let mut remaining = cap;
    for item in stack {
        let h = item.unit().height;
        if h > remaining {
            pages += 1;
            remaining = cap;
        }
        remaining = sub(remaining, h)?;
    }
    let blocks = stack
        .iter()
        .enumerate()
        .map(|(i, item)| flow::FitBlock {
            id: i as u64,
            base_advance_sp: Sp(1),
            char_count: 1,
            base_line_height_sp: item.unit().height,
            space_after_sp: Sp::ZERO,
            slot_id: None,
            base_stream: None,
        })
        .collect();
    let problem = flow::FitProblem {
        target_page_count: target as u64,
        page_width_sp: design.width()?,
        page_height_sp: cap,
        em_width_sp: Sp(1),
        script_direction: design.spread.direction,
        mirror_spreads: design.spread.direction == TextDirection::Rtl,
        cjk_kinsoku_mode: KinsokuMode::None,
        micro_bounds: Default::default(),
        micro_penalty_weight: 0,
        blocks,
        candidates: Vec::new(),
    };
    let n = stack.len().saturating_add(1);
    let bytes = 1024usize
        .saturating_add(384usize.saturating_mul(n))
        .saturating_add(24usize.saturating_mul(n).saturating_mul(pages))
        .saturating_add(target.saturating_mul(8));
    let solved = portable(f, bytes, |f| Ok(flow::solve_fit_frontier(&problem, f)?))?;
    let count = solved.frontier.first().ok_or(Error::Mismatch)?.page_count as usize;
    let increase = match solved.resolution {
        flow::FitResolution::Feasible { .. } => 0,
        flow::FitResolution::TooFull { witness, .. } => witness.required_reduction_sp,
    };
    Ok(Some((count, increase)))
}

fn successors(
    inv: &Inventory,
    stack: &[Item<'_>],
    page: usize,
    from: &BTreeMap<usize, Bound>,
    stats: &mut Stats,
    f: &mut Fuel,
    mut accept: impl FnMut(usize, i64, &[usize]) -> Result<()>,
) -> Result<()> {
    let design = &inv.design;
    let cap = design.capacity(page)?;
    let band = Band::new(design, page)?;
    for (&start, bound) in from {
        let mut edge = |end, used: Sp| -> Result<()> {
            stats.transitions += 1;
            let excess = sub(used, cap)?.0.max(0);
            let increase_sp = bound
                .increase_sp
                .checked_add(excess)
                .ok_or(Error::Arithmetic)?;
            stats.bound_evaluations += 1;
            accept(end, increase_sp, &bound.ends)
        };
        if inv.input.policy.allow_blanks || start == stack.len() && !band.obstacles.is_empty() {
            edge(start, Sp::ZERO)?;
        }
        band.segment(stack, start, stack.len(), f, |_, _, _, _| Ok(()), edge)?;
    }
    f.step(1)?;
    Ok(())
}
impl From<&Trial> for DomainRow {
    fn from(t: &Trial) -> Self {
        Self {
            choices: t.choices.clone(),
            setting: t.setting,
            variants: t.variants.clone(),
            wording: t.wording,
            micro: t.micro,
            layout: t.layout,
            minimum_pages: None,
            relaxation: None,
            layers: Vec::new(),
        }
    }
}
fn row(t: &Trial, inv: &Inventory, stats: &mut Stats, f: &mut Fuel) -> Result<DomainRow> {
    let mut row = DomainRow::from(t);
    if t.stack.is_empty() {
        return Ok(row);
    }
    let stack = items(inv, t);
    let target = inv.input.target;
    let n = stack.len();
    let mut previous = BTreeMap::from([(
        0,
        Bound {
            increase_sp: 0,
            ends: vec![],
        },
    )]);
    stats.bound_evaluations += 1;
    let bound = flow_bound(&stack, &inv.design, target, f)?;
    let max = inv.page_limit(n)?;
    let last_anchor = inv.last_anchor();
    for page in 1..=max {
        let mut next = BTreeMap::<usize, Bound>::new();
        successors(
            inv,
            &stack,
            page,
            &previous,
            stats,
            f,
            |end, increase_sp, prefix| {
                if let Some(old) = next.get(&end)
                    && (increase_sp > old.increase_sp
                        || increase_sp == old.increase_sp && prefix >= &old.ends[..page - 1])
                {
                    return Ok(());
                }
                let mut ends = prefix.to_vec();
                ends.push(end);
                next.insert(end, Bound { increase_sp, ends });
                Ok(())
            },
        )?;
        if next.is_empty() {
            break;
        }
        stats.max_frontier_width = stats.max_frontier_width.max(next.len());
        charge(f, 32, next.len())?;
        charge(f, 8, page.checked_mul(next.len()).ok_or(Error::Arithmetic)?)?;
        if let Some(done) = next.get(&n) {
            if done.increase_sp == 0 && page >= last_anchor {
                row.minimum_pages.get_or_insert(page);
            }
            if page == target {
                row.relaxation = Some(inv.relaxation(done)?);
            }
        }
        row.layers.push(previous);
        previous = next;
        if page >= target && row.minimum_pages.is_some() {
            break;
        }
    }
    row.layers.push(previous);
    if let Some((pages, excess)) = bound
        && (row.minimum_pages != Some(pages)
            || row
                .relaxation
                .as_ref()
                .is_some_and(|r| r.increase_sp != excess))
    {
        return Err(Error::Mismatch);
    }
    Ok(row)
}
fn replay_row(t: &Trial, inv: &Inventory, row: &DomainRow, f: &mut Fuel) -> Result<()> {
    if t.choices != row.choices
        || t.setting != row.setting
        || t.variants != row.variants
        || t.wording != row.wording
        || t.micro != row.micro
        || t.layout != row.layout
    {
        return Err(Error::Mismatch);
    }
    if t.stack.is_empty() {
        return if row.layers.is_empty() && row.minimum_pages.is_none() && row.relaxation.is_none() {
            Ok(())
        } else {
            Err(Error::Mismatch)
        };
    }
    let stack = items(inv, t);
    let n = stack.len();
    let target = inv.input.target;
    let last_anchor = inv.last_anchor();
    let max = inv.page_limit(n)?;
    if row.layers.first()
        != Some(&BTreeMap::from([(
            0,
            Bound {
                increase_sp: 0,
                ends: vec![],
            },
        )]))
    {
        return Err(Error::Mismatch);
    }
    let mut first = None;
    for (i, pair) in row.layers.windows(2).enumerate() {
        let page = i + 1;
        if page > max || page > target && first.is_some() {
            return Err(Error::Mismatch);
        }
        let mut attained = BTreeSet::new();
        successors(
            inv,
            &stack,
            page,
            &pair[0],
            &mut Stats::default(),
            f,
            |end, increase_sp, prefix| {
                let mut ends = prefix.to_vec();
                ends.push(end);
                let b = Bound { increase_sp, ends };
                let submitted = pair[1].get(&end).ok_or(Error::Mismatch)?;
                if &b < submitted {
                    return Err(Error::Mismatch);
                }
                if &b == submitted {
                    attained.insert(end);
                }
                Ok(())
            },
        )?;
        if attained.len() != pair[1].len() || pair[1].is_empty() {
            return Err(Error::Mismatch);
        }
        if page >= last_anchor && pair[1].get(&n).is_some_and(|b| b.increase_sp == 0) {
            first.get_or_insert(page);
        }
    }
    let end = row.layers.len() - 1;
    if end < max && (end < target || first.is_none()) {
        successors(
            inv,
            &stack,
            end + 1,
            &row.layers[end],
            &mut Stats::default(),
            f,
            |_, _, _| Err(Error::Mismatch),
        )?;
    }
    if first != row.minimum_pages
        || row
            .layers
            .get(target)
            .and_then(|v| v.get(&n))
            .map(|done| inv.relaxation(done))
            .transpose()?
            != row.relaxation
    {
        return Err(Error::Mismatch);
    }
    Ok(())
}
pub(crate) struct Solution {
    pub selected: Point,
    pub candidates: Vec<Point>,
    pub frontier: Vec<Point>,
    pub witness: Option<TooFullWitness>,
}
impl Inventory {
    pub(crate) fn search(&self, f: &mut Fuel) -> Result<(Vec<DomainRow>, Stats)> {
        let mut stats = self.stats;
        let rows = self
            .trials
            .iter()
            .map(|t| row(t, self, &mut stats, f))
            .collect::<Result<_>>()?;
        Ok((rows, stats))
    }
    pub(crate) fn replay(&self, rows: &[DomainRow], f: &mut Fuel) -> Result<()> {
        if rows.len() != self.trials.len() {
            return Err(Error::Mismatch);
        }
        for (t, r) in self.trials.iter().zip(rows) {
            replay_row(t, self, r, f)?;
        }
        Ok(())
    }
    pub(crate) fn resolve(
        &self,
        rows: &[DomainRow],
        table_digest: Digest32,
        f: &mut Fuel,
    ) -> Result<Solution> {
        let target = self.input.target;
        let minimum = rows
            .iter()
            .filter_map(|r| r.minimum_pages)
            .min()
            .ok_or(Error::Overset)?;
        let realized = minimum.max(target);
        let mut frontier = BTreeMap::<usize, Point>::new();
        let mut candidates = Vec::new();
        for (i, (r, t)) in rows.iter().zip(&self.trials).enumerate() {
            f.step(1)?;
            let Some(pages) = r.minimum_pages else {
                continue;
            };
            let n = t
                .stack
                .iter()
                .map(|id| self.catalog[id].units.len())
                .sum::<usize>();
            let cost = sum_cost(sum_cost(t.wording, t.micro)?, t.layout)?;
            let point = |page_count: usize, b: &Bound| Point {
                page_count,
                total_cost: cost,
                breaks: b.ends.clone(),
                choices: r.choices.clone(),
                setting: r.setting,
                looseness: t
                    .stack
                    .iter()
                    .flat_map(|id| self.catalog[id].looseness.iter().copied())
                    .collect(),
                tuple: i,
            };
            let best = point(pages, &r.layers[pages][&n]);
            if frontier
                .get(&pages)
                .is_none_or(|old| best.cmp_path(old).is_lt())
            {
                frontier.insert(pages, best);
            }
            if pages <= realized
                && let Some(done) = r.layers.get(realized).and_then(|v| v.get(&n))
                && done.increase_sp == 0
            {
                candidates.push(point(realized, done));
            }
        }
        let mut lowest = None;
        let frontier = frontier
            .into_values()
            .filter(|p| {
                if lowest.is_none_or(|c| p.total_cost < c) {
                    lowest = Some(p.total_cost);
                    true
                } else {
                    false
                }
            })
            .collect();
        candidates.sort_by(Point::cmp_path);
        let selected = candidates.first().cloned().ok_or(Error::SurplusTarget)?;
        let witness = if minimum > target {
            let capacities = (1..=target)
                .map(|i| self.design.capacity(i))
                .collect::<Result<Vec<_>>>()?;
            let budget = capacities.iter().map(|v| i128::from(v.0)).sum::<i128>();
            let mut cases = BTreeMap::new();
            let mut best: Option<(usize, &Bound)> = None;
            for (i, row) in rows.iter().enumerate() {
                let Some(b) = &row.relaxation else { continue };
                if b.increase_sp <= 0 {
                    return Err(Error::IncompleteDomain);
                }
                if best.is_none_or(|(_, old)| b < old) {
                    best = Some((i, b));
                }
                for c in &row.choices {
                    let h = budget
                        .checked_add(i128::from(b.increase_sp))
                        .ok_or(Error::Arithmetic)?;
                    let v = cases.entry(c.key()).or_insert(h);
                    *v = (*v).min(h);
                }
            }
            let (i, b) = best.ok_or(Error::IncompleteDomain)?;
            if cases.len() != self.input.candidates.len() {
                return Err(Error::IncompleteDomain);
            }
            let required = budget
                .checked_add(i128::from(b.increase_sp))
                .ok_or(Error::Arithmetic)?;
            if cases.is_empty() {
                cases.insert(String::from("default"), required);
            }
            Some(TooFullWitness {
                minimum_achievable_pages: minimum,
                capacities,
                available_budget: budget,
                minimum_required_bound: required,
                required_reduction_sp: b.increase_sp,
                partition: b.ends.clone(),
                minimizing_tuple: i,
                cases: cases.into_iter().collect(),
                table_digest,
            })
        } else {
            None
        };
        Ok(Solution {
            selected,
            candidates,
            frontier,
            witness,
        })
    }
    pub(crate) fn paint(&self, point: &Point, f: &mut Fuel) -> Result<Vec<Page>> {
        let mut pages = Vec::new();
        let stack = items(self, &self.trials[point.tuple]);
        let mut start = 0;
        for (i, &end) in point.breaks.iter().enumerate() {
            let band = Band::new(&self.design, i + 1)?;
            let capacity = self.design.capacity(band.page)?;
            let mut placements = Vec::new();
            let used = band.segment(
                &stack,
                start,
                end,
                f,
                |item, unit, bounds, repeated| {
                    placements.push(Placement {
                        block: item.block,
                        row: item.row,
                        repeated,
                        bounds,
                        unit: unit.clone(),
                    });
                    Ok(())
                },
                |_, _| Ok(()),
            )?;
            if used > capacity
                || placements.is_empty()
                    && band.obstacles.is_empty()
                    && !self.input.policy.allow_blanks
            {
                return Err(Error::Mismatch);
            }
            pages.push(Page {
                number: band.page,
                capacity,
                used,
                placements,
            });
            start = end;
        }
        Ok(pages)
    }
}
