use super::*;
mod context;
mod kern;
mod math;
mod position;
mod substitution;
use context::Rule;
type Rows = Vec<(usize, u16)>;

pub(super) fn optional_table<T>(
    tag: Tag,
    result: Result<T>,
    dropped: &mut Dropped,
) -> Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Error::Invalid | Error::Unsupported(_) | Error::BadGlyph(_)) => {
            dropped.insert((tag, u16::MAX, u16::MAX));
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn coverage(t: Data<'_>, map: &Gids) -> Result<Rows> {
    let n = t.n(2)?;
    let mut rows = Vec::new();

    match t.u(0)? {
        1 => {
            for i in 0..n {
                let g = t.u(4 + 2 * i)?;
                if map.contains_key(&g) {
                    t.work(1, 32)?;
                    rows.push((i, g))
                }
            }
        }
        2 => {
            for i in 0..n {
                let p = 4 + i * 6;
                let a = t.u(p)?;
                let b = t.u(p + 2)?;
                if a > b {
                    return Err(Error::Invalid);
                }
                let ix = t.n(p + 4)?;
                for (&g, _) in map.range(a..=b) {
                    t.work(1, 32)?;
                    rows.push((ix + usize::from(g - a), g))
                }
            }
        }
        _ => return Err(Error::Invalid),
    }
    rows.sort_by_key(|&(_, g)| g);
    rows.dedup_by_key(|r| r.1);
    Ok(rows)
}
fn cov(gids: &[u16]) -> Result<Vec<u8>> {
    let mut b = words(&[1, small(gids.len())?]);
    for &g in gids {
        push(&mut b, g)
    }
    Ok(b)
}
fn class_def(t: Data<'_>, offset: usize) -> Result<Data<'_>> {
    Ok(t.opt(offset)?.unwrap_or(Data(&[0, 2, 0, 0], t.1)))
}
fn class(t: Data<'_>, g: u16) -> Result<u16> {
    match t.u(0)? {
        1 => {
            let a = t.u(2)?;
            if g >= a && g - a < t.u(4)? {
                t.u(6 + 2 * usize::from(g - a))
            } else {
                Ok(0)
            }
        }
        2 => {
            let mut lo = 0;
            let mut hi = t.n(2)?;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = 4 + 6 * mid;
                if g < t.u(p)? {
                    hi = mid
                } else if g > t.u(p + 2)? {
                    lo = mid + 1
                } else {
                    return t.u(p + 4);
                }
            }
            Ok(0)
        }
        _ => Err(Error::Invalid),
    }
}
fn classes(iter: impl IntoIterator<Item = (u16, u16)>) -> Result<Vec<u8>> {
    let mut ranges = Vec::<(u16, u16, u16)>::new();
    for (g, c) in iter {
        if c == 0 {
            continue;
        }
        if let Some((_, last, k)) = ranges.last_mut()
            && *k == c
            && last.checked_add(1) == Some(g)
        {
            *last = g;
            continue;
        }
        ranges.push((g, g, c))
    }
    if let (Some(&(first, _, _)), Some(&(_, last, _))) = (ranges.first(), ranges.last()) {
        let count = usize::from(last - first) + 1;
        if count < 65536 && 6 + 2 * count < 4 + 6 * ranges.len() {
            let mut b = words(&[1, first, small(count)?]);
            b.resize(6 + 2 * count, 0);
            for (start, end, c) in ranges {
                for g in start..=end {
                    put(&mut b, 6 + 2 * usize::from(g - first), c)?;
                }
            }
            return Ok(b);
        }
    }
    let mut b = words(&[2, small(ranges.len())?]);
    for (a, z, k) in ranges {
        push(&mut b, a);
        push(&mut b, z);
        push(&mut b, k)
    }
    Ok(b)
}
fn translated(map: &Gids, g: u16) -> Result<u16> {
    map.get(&g).copied().ok_or(Error::BadGlyph(g))
}
fn mapped(t: Data<'_>, map: &Gids) -> Result<Vec<u16>> {
    coverage(t, map)?
        .iter()
        .map(|&(_, g)| translated(map, g))
        .collect()
}
fn counted(t: Data<'_>, p: usize) -> Result<Vec<u16>> {
    t.words(p + 2, t.n(p)?)
}
fn item(t: Data<'_>, p: usize, i: usize) -> Result<Data<'_>> {
    if i >= t.n(p)? {
        return Err(Error::Invalid);
    }
    t.sub(p + 2 + i * 2)
}
struct Plan<'a> {
    features: Vec<(Tag, Vec<u16>)>,
    scripts: Vec<(Tag, Data<'a>)>,
    lookups: Data<'a>,
    roots: Set<u16>,
    pos: bool,
    count: u16,
    dropped: RefCell<Set<(u16, u16)>>,
}
fn tagged(t: Data<'_>) -> Result<Vec<(Tag, Data<'_>)>> {
    let n = t.n(0)?;
    t.work(n, 64)?;
    (0..n)
        .map(|i| Ok((t.tag(2 + 6 * i)?, t.sub(6 + 6 * i)?)))
        .collect()
}
fn tagged_bytes(prefix: Vec<u8>, entries: &[(Tag, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut b = prefix;
    push(&mut b, small(entries.len())?);
    let start = b.len();
    for (tag, _) in entries {
        b.extend(tag);
        push(&mut b, 0)
    }
    for (i, (_, v)) in entries.iter().enumerate() {
        link(&mut b, start + 6 * i + 4, v)?
    }
    Ok(b)
}
impl<'a> Plan<'a> {
    fn parse(
        t: Data<'a>,
        pos: bool,
        req: &SubsetRequest,
        inst: &Instance<'_>,
        count: u16,
    ) -> Result<Self> {
        let list = |p| -> Result<_> { Ok(t.opt(p)?.unwrap_or(Data(&[0, 0], t.1))) };
        let s = list(4)?;
        let f = list(6)?;
        let lookups = list(8)?;
        let scripts = tagged(s)?;
        let mut selected = Set::new();
        for (_, script) in &scripts {
            let mut langs = (0..script.n(2)?)
                .map(|i| script.sub(8 + i * 6))
                .collect::<Result<Vec<_>>>()?;
            if let Some(d) = script.opt(0)? {
                langs.push(d)
            }
            for d in langs {
                if d.u(2)? != 65535 {
                    selected.insert(d.u(2)?);
                }
                selected.extend(counted(d, 4)?)
            }
        }
        let mut entries = tagged(f)?;
        if t.long(0)? == 0x10001 && t.w(10)? != 0 {
            let vars = t.wide(10)?;
            let count = vars.long(4)? as usize;
            if count > vars.0.len() / 8 {
                return Err(Error::Invalid);
            }
            for i in 0..count {
                let cond = vars.wide(8 + 8 * i)?;
                let mut ok = true;
                for j in 0..cond.n(0)? {
                    let c = cond.wide(2 + 4 * j)?;
                    if c.u(0)? != 1 {
                        return Err(Error::Unsupported(*b"GSUB"));
                    }
                    let x = inst.axis(c.n(2)?)?;
                    ok &= x >= c.i(4)? && x <= c.i(6)?
                }
                if ok {
                    let changes = vars.wide(12 + i * 8)?;
                    for j in 0..changes.n(4)? {
                        entries
                            .get_mut(changes.n(6 + j * 6)?)
                            .ok_or(Error::Invalid)?
                            .1 = changes.wide(8 + j * 6)?
                    }
                    break;
                }
            }
        }
        let lookup_count = lookups.n(0)?;
        let mut roots = Set::new();
        let mut features = Vec::new();
        for (i, (tag, ft)) in entries.into_iter().enumerate() {
            let ids = if selected.contains(&(i as u16))
                && req.features.as_ref().is_none_or(|set| set.contains(&tag))
            {
                counted(ft, 2)?
            } else {
                Vec::new()
            };
            let ids: Vec<_> = ids
                .into_iter()
                .filter(|&id| (id as usize) < lookup_count)
                .collect();
            roots.extend(ids.iter().copied());
            features.push((tag, ids))
        }
        Ok(Self {
            features,
            scripts,
            lookups,
            roots,
            pos,
            count,
            dropped: RefCell::default(),
        })
    }
    fn lookup(&self, index: u16) -> Result<Data<'a>> {
        item(self.lookups, 0, index as usize)
    }
    fn optional<T>(&self, id: u16, slot: u16, result: Result<T>) -> Result<Option<T>> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(Error::Invalid | Error::Unsupported(_) | Error::BadGlyph(_)) => {
                self.lookups.work(1, 64)?;
                self.dropped.borrow_mut().insert((id, slot));
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
    fn subtables(&self, id: u16) -> Result<Vec<(u16, u16, Data<'a>)>> {
        let Some((t, ty, n)) = self.optional(
            id,
            0,
            self.lookup(id).and_then(|t| Ok((t, t.u(0)?, t.u(4)?))),
        )?
        else {
            return Ok(vec![]);
        };
        let ext = if self.pos { 9 } else { 7 };
        t.work(n as usize, 32)?;
        let mut result = Vec::new();
        for slot in 0..n {
            if self.dropped.borrow().contains(&(id, slot)) {
                continue;
            }
            let read = || {
                let sub = t.sub(6 + 2 * slot as usize)?;
                if ty == ext {
                    if sub.u(0)? != 1 || sub.u(2)? == ext || sub.w(4)? == 0 {
                        return Err(Error::Invalid);
                    }
                    Ok((slot, sub.u(2)?, sub.wide(4)?))
                } else {
                    Ok((slot, ty, sub))
                }
            };
            if let Some(entry) = self.optional(id, slot, read())? {
                result.push(entry)
            }
        }
        Ok(result)
    }
    fn contextual(&self, ty: u16) -> bool {
        if self.pos {
            ty == 7 || ty == 8
        } else {
            ty == 5 || ty == 6
        }
    }
    fn changes(
        &self,
        ty: u16,
        t: Data<'_>,
        map: &Gids,
        targets: Option<&Set<u16>>,
    ) -> Result<Vec<substitution::Change>> {
        let mut changes = Vec::new();
        substitution::visit(ty, t, map, targets, Some(&mut changes))?;
        for change in &changes {
            t.work(change.output.len(), 48)?;
            if change.output.iter().any(|&g| g >= self.count) {
                return Err(Error::Invalid);
            }
        }
        Ok(changes)
    }
    fn advance(&self, id: u16, map: &Gids, run: &mut Vec<Set<u16>>, at: usize) -> Result<()> {
        enum Step {
            Call(u16, usize),
            Leave((u16, usize, usize)),
        }
        let mut pending = vec![Step::Call(id, at)];
        let mut active = Set::new();
        while let Some(step) = pending.pop() {
            let (id, at) = match step {
                Step::Call(id, at) if at < run.len() => (id, at),
                Step::Call(..) => continue,
                Step::Leave(key) => {
                    active.remove(&key);
                    continue;
                }
            };
            self.lookups.work(1, 128)?;
            let key = (id, at, run[at].len());
            if !active.insert(key) {
                continue;
            }
            pending.push(Step::Leave(key));
            let start = pending.len();
            self.lookups.work(run[at].len(), 48)?;
            let sources = run[at].clone();
            for (slot, ty, t) in self.subtables(id)? {
                if self.contextual(ty) {
                    let Some(rules) =
                        self.optional(id, slot, context::read(t, ty == 6, map, Some(&sources)))?
                    else {
                        continue;
                    };
                    for rule in rules {
                        t.work(rule.calls.len(), 64)?;
                        for (seq, target) in rule.calls {
                            pending.push(Step::Call(target, at + seq as usize));
                        }
                    }
                } else if let Some(changes) =
                    self.optional(id, slot, self.changes(ty, t, map, Some(&sources)))?
                {
                    for change in changes {
                        Self::apply(t, run, at, change)?;
                    }
                }
            }
            pending[start..].reverse();
        }
        Ok(())
    }
    fn apply(
        t: Data<'_>,
        run: &mut Vec<Set<u16>>,
        at: usize,
        change: substitution::Change,
    ) -> Result<()> {
        let consumed = change.input.len();
        let outputs = change.output;
        let limit = run.len();
        if consumed != outputs.len() {
            let tail = at + consumed;
            let next = at + outputs.len();
            let new_len = next.saturating_add(limit.saturating_sub(tail)).min(65536);
            if new_len > limit {
                t.work(new_len - limit, 48)?;
                run.resize_with(new_len, Set::new);
            }
            if next > tail {
                for i in (tail..limit).rev() {
                    Self::shift(t, run, i, next + (i - tail))?;
                }
            } else {
                for i in tail..limit {
                    Self::shift(t, run, i, next + (i - tail))?;
                }
            }
        }
        t.work(outputs.len(), 48)?;
        for (dest, g) in run[at..].iter_mut().zip(outputs) {
            dest.insert(g);
        }
        Ok(())
    }
    fn shift(t: Data<'_>, run: &mut [Set<u16>], from: usize, to: usize) -> Result<()> {
        if to < run.len() {
            t.work(run[from].len() + 1, 96)?;
            let moved = run[from].clone();
            run[to].extend(moved);
        }
        Ok(())
    }
    fn reachable(&self, map: &Gids) -> Result<Access> {
        let mut access = Access::default();
        let mut todo = self.roots.clone();
        while let Some(id) = todo.pop_first() {
            let mut rules = Vec::new();
            for (slot, ty, t) in self.subtables(id)? {
                if !self.contextual(ty) {
                    continue;
                }
                let first = access
                    .targets
                    .get(&id)
                    .filter(|_| !self.roots.contains(&id));
                if let Some(read) = self.optional(
                    id,
                    slot,
                    context::read(t, ty == if self.pos { 8 } else { 6 }, map, first),
                )? {
                    rules.extend(read);
                }
            }
            for rule in &mut rules {
                self.lookups.work(rule.calls.len() + rule.input.len(), 96)?;
                let mut run = Vec::new();
                for group in &rule.input {
                    self.lookups.work(group.len(), 48)?;
                    run.push(group.iter().copied().collect::<Set<_>>());
                }
                let calls = core::mem::take(&mut rule.calls);
                for (i, &(seq, target)) in calls.iter().enumerate() {
                    let Some(sources) = run.get(seq as usize) else {
                        continue;
                    };
                    if sources.is_empty() {
                        continue;
                    }
                    rule.calls.push((seq, target));
                    let active = access.targets.entry(target).or_default();
                    self.lookups.work(sources.len(), 48)?;
                    let before = active.len();
                    active.extend(sources.iter().copied());
                    if active.len() != before && !self.roots.contains(&target) {
                        todo.insert(target);
                    }
                    if !self.pos && i + 1 < calls.len() {
                        self.advance(target, map, &mut run, seq as usize)?;
                    }
                }
            }
            access.rules.insert(id, rules);
        }
        Ok(access)
    }
    fn closure(
        &self,
        map: &Gids,
        keep: &mut Set<u16>,
        text: &mut Map<u16, Vec<char>>,
    ) -> Result<()> {
        let a = self.reachable(map)?;
        let mut proposed = Map::new();
        for &id in a.rules.keys() {
            for (slot, ty, t) in self.subtables(id)? {
                if self.contextual(ty) {
                    continue;
                }
                let targets = a.targets.get(&id).filter(|_| !self.roots.contains(&id));
                let Some(changes) = self.optional(id, slot, self.changes(ty, t, map, targets))?
                else {
                    continue;
                };
                for change in changes {
                    change.infer(t, text, &mut proposed)?;
                    keep.extend(change.output);
                }
            }
        }
        text.extend(proposed);
        Ok(())
    }
    fn encode(
        &self,
        map: &Gids,
        inst: &Instance<'_>,
        filters: &position::Filters,
    ) -> Result<Vec<u8>> {
        let access = self.reachable(map)?;
        let mut compiled = Map::new();
        let mut live = Set::new();
        for (&id, rules) in &access.rules {
            let mut parts = Vec::new();
            let mut kind = 0;
            for (slot, ty, t) in self.subtables(id)? {
                if kind != 0 && ty != kind {
                    self.optional::<()>(id, slot, Err(Error::Invalid))?;
                    continue;
                }
                kind = ty;
                if self.contextual(ty) {
                    continue;
                }
                if self.pos && ty == 2 {
                    if let Some(subs) = self.optional(id, slot, position::pairs(t, map, inst))? {
                        parts.extend(subs);
                    }
                    continue;
                }
                let result = if self.pos {
                    position::encode(ty, t, map, inst)
                } else {
                    substitution::visit(
                        ty,
                        t,
                        map,
                        access
                            .targets
                            .get(&id)
                            .filter(|_| !self.roots.contains(&id)),
                        None,
                    )
                };
                if let Some(Some(bytes)) = self.optional(id, slot, result)? {
                    parts.push(bytes)
                }
            }
            if !parts.is_empty() || rules.iter().any(|r| r.calls.is_empty()) {
                live.insert(id);
            }
            compiled.insert(id, (kind, parts));
        }
        loop {
            let before = live.len();
            for (&id, rules) in &access.rules {
                for r in rules {
                    self.lookups.work(r.calls.len() + 1, 0)?;
                    if r.calls.iter().any(|p| live.contains(&p.1)) {
                        live.insert(id);
                        break;
                    }
                }
            }
            if before == live.len() {
                break;
            }
        }
        let indices: Gids = live
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i as u16))
            .collect();
        let mut headers = Vec::new();
        let mut bodies = Vec::new();
        for &id in &live {
            let t = self.lookup(id)?;
            let (kind, mut parts) = compiled.remove(&id).ok_or(Error::Invalid)?;
            for rule in access.rules.get(&id).ok_or(Error::Invalid)? {
                parts.push(rule.encode(map, &indices)?);
            }
            let (flags, filter) = filters.flags(t)?;
            let mut h = words(&[if self.pos { 9 } else { 7 }, flags, small(parts.len())?]);
            h.resize(6 + 2 * parts.len(), 0);
            if let Some(set) = filter {
                push(&mut h, set)
            }
            for (i, v) in parts.into_iter().enumerate() {
                let offset = small(h.len())?;
                put(&mut h, 6 + i * 2, offset)?;
                h.extend(words(&[1, kind]));
                long(&mut h, 0);
                bodies.push((headers.len(), offset as usize, v));
            }
            headers.push(h)
        }
        let mut list = array(vec![], &headers)?;
        let mut offsets = Vec::new();
        let mut p = 2 + 2 * headers.len();
        for h in &headers {
            offsets.push(p);
            p += h.len()
        }
        for (i, k, v) in bodies {
            let a = offsets[i] + k;
            let len = list.len() - a;
            put32(&mut list, a + 4, len as u32)?;
            list.extend(v)
        }
        let mut features = Vec::new();
        let mut ftmap = Map::new();
        for (i, (tag, lookups)) in self.features.iter().enumerate() {
            let ids: Vec<_> = lookups
                .iter()
                .filter_map(|x| indices.get(x).copied())
                .collect();
            let blocks_legacy_kern = self.pos && *tag == *b"kern" && !lookups.is_empty();
            if ids.is_empty() && !blocks_legacy_kern {
                continue;
            }
            ftmap.insert(i as u16, small(features.len())?);
            let mut b = words(&[0, small(ids.len())?]);
            b.extend(words(&ids));
            features.push((*tag, b))
        }
        let lang = |d: Data<'_>| -> Result<Vec<u8>> {
            let req = ftmap.get(&d.u(2)?).copied().unwrap_or(65535);
            let ids: Vec<_> = counted(d, 4)?
                .iter()
                .filter_map(|x| ftmap.get(x).copied())
                .collect();
            let mut b = words(&[0, req, small(ids.len())?]);
            b.extend(words(&ids));
            Ok(b)
        };
        let mut scripts = Vec::new();
        for &(tag, s) in &self.scripts {
            let default = s.opt(0)?.map(lang).transpose()?;
            let mut langs = Vec::new();
            for j in 0..s.n(2)? {
                langs.push((s.tag(4 + j * 6)?, lang(s.sub(8 + j * 6)?)?));
            }
            let mut sc = tagged_bytes(vec![0, 0], &langs)?;
            if let Some(b) = default {
                link(&mut sc, 0, &b)?
            }
            scripts.push((tag, sc))
        }
        let mut out = words(&[1, 0, 0, 0, 0]);
        link(&mut out, 4, &tagged_bytes(vec![], &scripts)?)?;
        link(&mut out, 6, &tagged_bytes(vec![], &features)?)?;
        link(&mut out, 8, &list)?;
        Ok(out)
    }
}
#[derive(Default)]
struct Access {
    targets: Map<u16, Set<u16>>,
    rules: Map<u16, Vec<Rule>>,
}
pub(super) struct Layout<'a> {
    gs: Option<Plan<'a>>,
    gp: Option<Plan<'a>>,
    math: Option<Data<'a>>,
    gd: Option<Data<'a>>,
    kern: Option<(Tag, Data<'a>)>,
}
impl<'a> Layout<'a> {
    pub fn new(
        f: &Face<'a>,
        r: &SubsetRequest,
        v: &Instance<'_>,
        dropped: &mut Dropped,
    ) -> Result<Self> {
        let mut plan = |tag: &Tag, pos| {
            let Some(&d) = f.tables.get(tag) else {
                return Ok(None);
            };
            optional_table(*tag, Plan::parse(d, pos, r, v, f.count), dropped)
        };
        Ok(Self {
            gs: if r.features.as_ref().is_some_and(Set::is_empty) {
                None
            } else {
                plan(b"GSUB", false)?
            },
            gp: if r.profile == SubsetProfile::FullLayout {
                plan(b"GPOS", true)?
            } else {
                None
            },
            math: f
                .tables
                .get(b"MATH")
                .copied()
                .filter(|_| r.profile == SubsetProfile::FullLayout),
            gd: f.tables.get(b"GDEF").copied(),
            kern: [*b"kerx", *b"kern"]
                .into_iter()
                .find_map(|tag| f.tables.get(&tag).map(|&d| (tag, d)))
                .filter(|_| r.features.as_ref().is_none_or(|s| s.contains(b"kern"))),
        })
    }
    pub fn drops(&self, dropped: &mut Dropped) {
        for (tag, plan) in [(b"GSUB", &self.gs), (b"GPOS", &self.gp)] {
            if let Some(plan) = plan {
                dropped.extend(
                    plan.dropped
                        .borrow()
                        .iter()
                        .map(|&(id, slot)| (*tag, id, slot)),
                );
            }
        }
    }
    pub fn expand(
        &mut self,
        keep: &mut Set<u16>,
        text: &mut Map<u16, Vec<char>>,
        dropped: &mut Dropped,
    ) -> Result<()> {
        if self.gs.is_none() && self.math.is_none() {
            return Ok(());
        }
        let map = keep.iter().map(|&g| (g, g)).collect();
        if let Some(gs) = &self.gs {
            gs.closure(&map, keep, text)?
        }
        if let Some(t) = self.math {
            let mut extra = Set::new();
            let read = t
                .sub(8)
                .and_then(|d| math::variants(d, &map, Some(&mut extra)));
            if optional_table(*b"MATH", read, dropped)?.is_some() {
                keep.extend(extra);
            } else {
                self.math = None;
            }
        }
        Ok(())
    }
    pub fn write(
        &self,
        out: &mut Tables,
        map: &Gids,
        v: &Instance<'_>,
        dropped: &mut Dropped,
    ) -> Result<()> {
        if let Some((tag, d)) = self.kern {
            optional_table(tag, kern::write(tag, d, map, out, dropped), dropped)?;
        }
        let mut filters = position::Filters::default();
        if let Some(d) = self.gd {
            if let Some(bytes) =
                optional_table(*b"GDEF", position::gdef(d, map, v, &mut filters), dropped)?
            {
                out.insert(*b"GDEF", bytes);
            } else {
                filters = position::Filters::default();
            }
        }
        for (tag, plan) in [(b"GSUB", &self.gs), (b"GPOS", &self.gp)] {
            if let Some(plan) = plan
                && let Some(bytes) = optional_table(*tag, plan.encode(map, v, &filters), dropped)?
            {
                out.insert(*tag, bytes);
            }
        }
        if let Some(t) = self.math
            && let Some(bytes) = optional_table(*b"MATH", math::encode(t, map), dropped)?
        {
            out.insert(*b"MATH", bytes);
        }
        Ok(())
    }
}
