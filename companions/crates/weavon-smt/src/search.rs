use super::*;
use theory::{Trial, days, excludes, model};

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Sat {
        context: ContextId,
        path: Path,
        model: Model,
    },
    Clash {
        context: ContextId,
        bundle: Bundle,
    },
    Unreachable {
        context: ContextId,
    },
    Unknown {
        context: ContextId,
        cause: Stop,
    },
}
#[derive(Debug)]
pub struct Analysis {
    pub answers: V<Answer>,
    pub graph: Option<Buf>,
}

pub fn solve(case: &Instance, context: ContextId, f: &mut Fuel) -> Search<Answer> {
    let ctx = case
        .contexts()
        .get(context.0 as usize)
        .ok_or(Error::Unbound)?;
    let mut answer = Answer::Unreachable { context };
    let mut parent = fill(ctx.states.len(), None, f)?;
    let mut queue = copy(&[ctx.initial], f)?;
    let mut head = 0;
    while head < queue.len() {
        let k = queue[head];
        head += 1;
        f.step(1 + ctx.targets.len())?;
        if ctx.targets.contains(&k) {
            let mut at = k;
            let mut edges = V::new();
            while at != ctx.initial {
                f.step(1)?;
                let id = parent[at as usize].ok_or(Error::Transition)?;
                edges.push(id, f)?;
                at = ctx.edges[id as usize].from;
            }
            edges.reverse();
            let candidate = at_target(case, ctx, context, Path { edges }, f)?;
            answer = match (answer, candidate) {
                (a @ Answer::Clash { .. }, _) | (_, a @ Answer::Clash { .. }) => a,
                (a @ Answer::Unknown { .. }, _) | (_, a @ Answer::Unknown { .. }) => a,
                (a @ Answer::Sat { .. }, _) => a,
                (_, a) => a,
            };
        }
        let mut next = V::new();
        for (i, e) in ctx.edges.iter().enumerate() {
            f.step(1)?;
            if e.from != k || e.to == ctx.initial || parent[e.to as usize].is_some() {
                continue;
            }
            let state = &ctx.states[e.to as usize];
            let mut ok = true;
            for p in e.guards.iter() {
                f.step(26)?;
                let read = |v: Var| {
                    state
                        .valuation
                        .values
                        .binary_search_by_key(&v, |x| x.0)
                        .map(|i| state.valuation.values[i].1)
                        .map_err(|_| Error::Transition)
                };
                let rhs = match p.rhs {
                    Right::Var(v) => read(v)?,
                    Right::Literal(x) => x,
                };
                ok &= (read(p.lhs)? == rhs) != p.negated;
            }
            if ok {
                let event = case.name(e.event)?;
                let name = case.name(state.key)?;
                f.step((event.len() + name.len() + 1).saturating_mul(32))?;
                next.push((state.day, event, name, i as u32), f)?;
            }
        }
        next.sort_unstable();
        for &(_, _, _, i) in next.iter() {
            let to = ctx.edges[i as usize].to;
            if parent[to as usize].is_none() {
                parent[to as usize] = Some(i);
                queue.push(to, f)?;
            }
        }
    }
    Ok(answer)
}

fn shrink<T: Copy>(
    ids: &mut V<T>,
    mut run: impl FnMut(&[T], &mut Fuel) -> Search<Trial>,
    f: &mut Fuel,
) -> Search<V<(T, Model)>> {
    let mut drops = V::new();
    let mut at = 0;
    while at < ids.len() {
        f.step(1 + 2 * (ids.len() - at))?;
        ids[at..].rotate_left(1);
        let (id, keep) = ids.split_last().ok_or(Error::Evidence)?;
        match run(keep, f)? {
            Trial::Sat(m) => {
                drops.push((*id, m), f)?;
                ids[at..].rotate_right(1);
                at += 1;
            }
            Trial::Conflict(_) => {
                ids.pop();
            }
        }
    }
    Ok(drops)
}

fn proof(case: &Instance, ctx: &Context, ids: &[RowId], f: &mut Fuel) -> Search<(V<Var>, Proof)> {
    let mut linear_rows = V::new();
    let mut used = fill(case.sorts().len(), false, f)?;
    for &id in ids {
        f.step(1)?;
        match &case.rows()[id.0 as usize].expr {
            Expr::Lra(a) | Expr::Lia(a) | Expr::Idl(a) => {
                f.step(a.terms.len())?;
                for &(v, _) in a.terms.iter() {
                    used[v.0 as usize] = true;
                }
                linear_rows.push(a, f)?;
            }
            _ => {}
        }
    }
    if linear_rows.is_empty() {
        return Ok((V::new(), derive(case, ctx, ids, f)?));
    }
    if linear_rows.len() != ids.len() {
        return Err(Stop::NoReplay);
    }
    let mut columns = V::new();
    for (i, &u) in used.iter().enumerate() {
        if u {
            columns.push(Var(i as u32), f)?;
        }
    }
    let p = linear::refute(case.sorts(), &linear_rows, f)?;
    Ok((columns, p))
}
fn step(
    steps: &mut V<Step>,
    rule: Rule,
    earlier: &[u32],
    conclusion: Formula,
    f: &mut Fuel,
) -> R<u32> {
    let i = steps.len();
    ensure(i < 1_000_000, Error::Range)?;
    steps.push(
        Step {
            rule,
            earlier: copy(earlier, f)?,
            conclusion,
        },
        f,
    )?;
    Ok(i as u32)
}
fn prove(steps: &mut V<Step>, goal: Predicate, n: usize, f: &mut Fuel) -> Search<u32> {
    let mut edges = V::new();
    f.step(n)?;
    for _ in 0..n {
        edges.push(V::new(), f)?;
    }
    for (i, s) in steps.iter().enumerate() {
        f.step(1)?;
        let Formula::Eq(p) = s.conclusion else {
            continue;
        };
        if p == goal {
            return Ok(i as u32);
        }
        edges[p.lhs.0 as usize].push((p.rhs, p.negated, i as u32, false), f)?;
        if let Right::Var(v) = p.rhs {
            edges[v.0 as usize].push((Right::Var(p.lhs), p.negated, i as u32, true), f)?;
        }
    }
    let mut seen = fill(n, [false; 2], f)?;
    seen[goal.lhs.0 as usize][0] = true;
    let mut queue = V::new();
    queue.push((goal.lhs, false, None), f)?;
    let mut head = 0;
    while head < queue.len() {
        let (var, neg, prefix) = queue[head];
        head += 1;
        for &(rhs, ne, mut at, reverse) in edges[var.0 as usize].iter() {
            f.step(1)?;
            if ne && (neg || !goal.negated) {
                continue;
            }
            let p = Predicate {
                lhs: goal.lhs,
                rhs,
                negated: neg || ne,
            };
            if p != goal {
                let Right::Var(to) = rhs else { continue };
                if core::mem::replace(&mut seen[to.0 as usize][usize::from(p.negated)], true) {
                    continue;
                }
            }
            if reverse {
                let symmetric = Predicate {
                    lhs: var,
                    rhs,
                    negated: ne,
                };
                at = step(steps, Rule::Symmetry, &[at], Formula::Eq(symmetric), f)?;
            }
            if let Some(start) = prefix {
                at = step(steps, Rule::Transitivity, &[start, at], Formula::Eq(p), f)?;
            }
            if p == goal {
                return Ok(at);
            }
            if let Right::Var(to) = rhs {
                queue.push((to, p.negated, Some(at)), f)?;
            }
        }
    }
    Err(Stop::NoReplay)
}
fn derive(case: &Instance, ctx: &Context, ids: &[RowId], f: &mut Fuel) -> Search<Proof> {
    let mut steps = V::new();
    let mut acts = V::new();
    for &id in ids {
        f.step(1)?;
        match &case.rows()[id.0 as usize].expr {
            Expr::Eq(p) => {
                step(&mut steps, Rule::Axiom(id), &[], Formula::Eq(*p), f)?;
            }
            Expr::Modal { atom, guards } => acts.push((id, *atom, guards), f)?,
            _ => return Err(Stop::NoReplay),
        }
    }
    if acts.len() != 2 {
        return Err(Stop::NoReplay);
    }
    let mut last = V::new();
    for &(id, atom, guards) in acts.iter() {
        let mut refs = V::new();
        for &p in guards.iter() {
            refs.push(prove(&mut steps, p, case.sorts().len(), f)?, f)?;
        }
        if guards.is_empty() {
            last.push(
                step(&mut steps, Rule::Axiom(id), &[], Formula::Modal(atom), f)?,
                f,
            )?;
        } else {
            refs.push(
                step(
                    &mut steps,
                    Rule::Axiom(id),
                    &[],
                    Formula::Guarded(atom, copy(guards, f)?),
                    f,
                )?,
                f,
            )?;
            last.push(
                step(
                    &mut steps,
                    Rule::ModusPonens,
                    &refs,
                    Formula::Modal(atom),
                    f,
                )?,
                f,
            )?;
        }
    }
    let (a, b) = (acts[0].1, acts[1].1);
    if !excludes((a, days(ctx, acts[0].0, f)?), (b, days(ctx, acts[1].0, f)?)) {
        return Err(Stop::NoReplay);
    }
    step(
        &mut steps,
        if a.op == Op::O || b.op == Op::O {
            Rule::ObligationBan
        } else {
            Rule::PermissionBan
        },
        &last,
        Formula::False,
        f,
    )?;
    let mut used = fill(steps.len(), false, f)?;
    used[steps.len() - 1] = true;
    for i in (0..steps.len()).rev() {
        if used[i] {
            for &j in steps[i].earlier.iter() {
                f.step(1)?;
                used[j as usize] = true;
            }
        }
    }
    let mut map = fill(steps.len(), 0u32, f)?;
    let mut out = V::new();
    for (i, mut s) in steps.into_vec().into_iter().enumerate() {
        if used[i] {
            map[i] = out.len() as u32;
            for j in s.earlier.iter_mut() {
                *j = map[*j as usize];
            }
            out.push(s, f)?;
        }
    }
    Ok(Proof::Derive(out))
}

fn clause_ids(case: &Instance, rows: &[RowId], f: &mut Fuel) -> R<V<ClauseId>> {
    let mut ids = V::new();
    f.step(rows.len().saturating_mul(32))?;
    for &id in rows {
        ids.push(case.rows()[id.0 as usize].clause, f)?;
    }
    ids.sort_unstable();
    let mut unique = V::new();
    for group in ids.chunk_by(|a, b| a == b) {
        unique.push(group[0], f)?;
    }
    Ok(unique)
}

struct Target<'a> {
    case: &'a Instance,
    ctx: &'a Context,
    facts: &'a Model,
    context: ContextId,
    path: &'a Path,
}
impl Target<'_> {
    fn trial(&self, clauses: &[ClauseId], f: &mut Fuel) -> Search<Trial> {
        let rows = self.case.active_rows(self.context, self.path, clauses, f)?;
        model(self.case, self.ctx, self.facts, &rows, f)
    }

    fn export(&self, clauses: &mut V<ClauseId>, f: &mut Fuel) -> Search<Bundle> {
        let clause_drops = shrink(clauses, |keep, f| self.trial(keep, f), f)?;
        if clauses.len() < 2 {
            return Err(Stop::Singleton);
        }
        let mut rows = self.case.active_rows(self.context, self.path, clauses, f)?;
        let row_drops = if rows.len() == clauses.len() {
            let mut drops = V::new();
            f.step(rows.len().saturating_mul(32))?;
            for &row in rows.iter() {
                let id = self.case.rows()[row.0 as usize].clause;
                let at = clauses.binary_search(&id).map_err(|_| Error::Support)?;
                let values = copy(&clause_drops[at].1.values, f)?;
                drops.push((row, Model { values }), f)?;
            }
            drops
        } else {
            shrink(
                &mut rows,
                |keep, f| model(self.case, self.ctx, self.facts, keep, f),
                f,
            )?
        };
        let (columns, proof) = proof(self.case, self.ctx, &rows, f)?;
        let clash = Clash {
            context: self.context,
            path: Path {
                edges: copy(&self.path.edges, f)?,
            },
            clauses: copy(clauses, f)?,
            rows,
            columns,
            proof,
            clause_drops,
            row_drops,
        };
        match emit(self.case, &clash, f) {
            Err(Error::Deletion) => Err(Stop::NoReplay),
            other => Ok(other?),
        }
    }
}

const RETRY_STEPS: usize = 4_000_000;

fn at_target(
    case: &Instance,
    ctx: &Context,
    context: ContextId,
    path: Path,
    f: &mut Fuel,
) -> Search<Answer> {
    let edge = &ctx.edges[*path.edges.last().ok_or(Error::Transition)? as usize];
    let facts = &ctx.states[edge.to as usize].valuation;
    let target = Target {
        case,
        ctx,
        facts,
        context,
        path: &path,
    };
    let active = case.active_rows(context, &path, &edge.active, f)?;
    let mut queue = V::new();
    queue.push(clause_ids(case, &active, f)?, f)?;
    let mut head = 0;
    let mut first = None;
    let mut retry_start = f.steps_left();
    while head < queue.len() && retry_start - f.steps_left() < RETRY_STEPS {
        let set = &queue[head];
        let trial = if head == 0 {
            model(case, ctx, facts, &active, f)
        } else {
            target.trial(set, f)
        };
        head += 1;
        let (failed, cause) = match trial {
            Ok(Trial::Sat(m)) if head == 1 => {
                check_model(case, context, &path, &edge.active, &m, f)?;
                return Ok(Answer::Sat {
                    context,
                    path,
                    model: m,
                });
            }
            Ok(Trial::Sat(_)) => continue,
            Ok(Trial::Conflict(rows)) => {
                let mut core = clause_ids(case, &rows, f)?;
                match target.export(&mut core, f) {
                    Ok(bundle) => return Ok(Answer::Clash { context, bundle }),
                    Err(e) => (core, e),
                }
            }
            Err(e) => (copy(set, f)?, e),
        };
        match cause {
            Stop::Singleton
            | Stop::NoReplay
            | Stop::WireRange
            | Stop::SplitDepth
            | Stop::OutsideFragment => {
                if first.is_none() {
                    first = Some(cause);
                    retry_start = f.steps_left();
                }
            }
            _ => return Err(cause),
        }
        if set.len() <= 2 {
            continue;
        }
        let whole = (failed.len() > 1 && set.len() >= failed.len() + 2).then_some(&failed[..]);
        for drop in whole
            .into_iter()
            .chain(failed.iter().map(core::slice::from_ref))
        {
            if retry_start - f.steps_left() >= RETRY_STEPS {
                break;
            }
            let set = &queue[head - 1];
            f.step(set.len().saturating_mul(drop.len()))?;
            let mut rest = V::new();
            for &id in set.iter() {
                if !drop.contains(&id) {
                    rest.push(id, f)?;
                }
            }
            f.step(queue.len().saturating_mul(rest.len()))?;
            if !queue.contains(&rest) {
                queue.push(rest, f)?;
                if drop.len() > 1 {
                    f.step(queue.len() - head)?;
                    queue[head..].rotate_right(1);
                }
            }
        }
    }
    Ok(Answer::Unknown {
        context,
        cause: first.ok_or(Error::Evidence)?,
    })
}
pub fn analyze(case: &Instance, f: &mut Fuel) -> Search<Analysis> {
    let mut answers = V::new();
    let mut complete = true;
    for i in 0..case.contexts().len() {
        let a = solve(case, ContextId(i as u32), f)?;
        complete &= !matches!(a, Answer::Unknown { .. });
        answers.push(a, f)?;
    }
    let graph = if complete {
        let mut bundles = V::new();
        for a in answers.iter() {
            if let Answer::Clash { bundle, .. } = a {
                bundles.push(bundle, f)?;
            }
        }
        Some(graph(case, &bundles, f)?)
    } else {
        None
    };
    Ok(Analysis { answers, graph })
}
