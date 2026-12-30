//! The states, transitions and windows of a pinned policy.

use super::{
    ClauseId, Context, ContextId, Edge, Expr, Instance, Occurrence, Path, RowId, Sort, State,
    Symbol, Var, Window, deletion::eval, types::Listing,
};
use crate::{
    Error, R, V,
    grammar::{charge, day, item_id, line, require, rounds, unique},
    json::{self, closed, items},
    wire::nonempty,
};
use weavon_base::{Fuel, json::JsonRef};

impl Context {
    pub(super) fn window(&self, row: RowId) -> Option<&Window> {
        let at = self.windows.binary_search_by_key(&row, |x| x.row).ok()?;
        Some(&self.windows[at])
    }
}

pub(super) fn read(case: &Instance, root: JsonRef<'_>, f: &mut Fuel) -> R<(V<Symbol>, V<Context>)> {
    let o = closed(root, &["contexts"], &[], f)?;
    let list = nonempty(o.at("contexts")?)?;
    let list = Listing::read(list, "id", item_id, &case.types.names, f)?;
    let mut contexts = V::new();
    for &node in list.nodes.iter() {
        contexts.push(read_context(case, node, f)?, f)?;
    }
    Ok((list.ids, contexts))
}

fn read_context(case: &Instance, node: JsonRef<'_>, f: &mut Fuel) -> R<Context> {
    let names = &case.types.names;
    let o = closed(node, &["id", "states", "targets", "edges"], &["windows"], f)?;
    let list = Listing::read(o.items("states")?, "key", item_id, names, f)?;
    let mut states: V<State> = V::new();
    for (&key, &node) in list.ids.iter().zip(list.nodes.iter()) {
        let o = closed(node, &["key", "day", "valuation"], &[], f)?;
        let state = State {
            key,
            day: day(o.text("day")?)?,
            valuation: case.types.model(o.at("valuation")?, f)?,
        };
        states.push(state, f)?;
    }
    let state = |key: &str, f: &mut Fuel| {
        let at = names.index(&list.ids, key, f)?;
        u32::try_from(at).map_err(|_| Error::Range)
    };
    let initial = state("initial", f)?;
    let mut targets = V::new();
    for key in nonempty(o.at("targets")?)? {
        targets.push(state(json::text(key)?, f)?, f)?;
    }
    let targets = unique(targets.iter().copied(), f)?;
    if targets.contains(&initial) {
        return Err(Error::Transition);
    }
    let mut edges: V<Edge> = V::new();
    let mut last: Option<usize> = None;
    for node in items(o.at("edges")?)? {
        let o = closed(node, &["from", "to", "event", "guards", "active"], &[], f)?;
        let (from, to) = (state(o.text("from")?, f)?, state(o.text("to")?, f)?);
        let end = &states[to as usize];
        if from == to || states[from as usize].day > end.day {
            return Err(Error::Transition);
        }
        let event = o.text("event")?;
        require(line(event))?;
        let guards = case.types.predicates(o.at("guards")?, f)?;
        let mut open = true;
        for &guard in guards.iter() {
            open &= eval(guard, &end.valuation, f)?;
        }
        let mut active = V::new();
        for id in o.items("active")? {
            let clause = names.index(&case.clause_ids, json::text(id)?, f)?;
            if case.clauses[clause].floor.is_some_and(|x| x > end.day) {
                return Err(Error::Transition);
            }
            active.push(ClauseId::of(clause)?, f)?;
        }
        let active = unique(active.iter().copied(), f)?;
        if open && targets.contains(&to) {
            // One context has one set of duties at its end. With two, a path to one
            // set would hide what happens under the other.
            f.step(active.len())?;
            if last.is_some_and(|at| *edges[at].active != *active) {
                return Err(Error::Transition);
            }
            last = Some(edges.len());
        }
        let edge = Edge {
            from,
            to,
            event: names.find(event, f)?,
            guards,
            active,
        };
        edges.push(edge, f)?;
    }
    let mut windows = V::new();
    if let Some(list) = o.find("windows") {
        let list = Listing::read(items(list)?, "row", crate::grammar::row_id, names, f)?;
        for &node in list.nodes.iter() {
            windows.push(read_window(case, node, f)?, f)?;
        }
    }
    Ok(Context {
        occurrences: occurrences(case, &windows, &states, &targets, f)?,
        initial,
        states,
        edges,
        targets,
        windows,
    })
}

fn read_window(case: &Instance, node: JsonRef<'_>, f: &mut Fuel) -> R<Window> {
    let o = closed(node, &["row", "first_day", "last_day", "choices"], &[], f)?;
    let row = case.types.names.index(&case.row_ids, o.text("row")?, f)?;
    let (first_day, last_day) = (day(o.text("first_day")?)?, day(o.text("last_day")?)?);
    let mut choices = V::new();
    for (today, name) in (first_day..=last_day).zip(o.items("choices")?) {
        let var = case.types.var(json::text(name)?, f)?;
        if *case.sort(var)? != Sort::Bool {
            return Err(Error::Type);
        }
        choices.push((today, var), f)?;
    }
    let days = last_day - first_day + 1;
    if days < 1 || o.items("choices")?.len() as i128 != days {
        return Err(Error::Transition);
    }
    Ok(Window {
        row: RowId::of(row)?,
        first_day,
        last_day,
        choices,
    })
}

/// List the occurrence variables. Each actor, action and day has one, and it is free.
fn occurrences(
    case: &Instance,
    windows: &[Window],
    states: &[State],
    targets: &[u32],
    f: &mut Fuel,
) -> R<V<(Occurrence, Var)>> {
    let mut all = V::new();
    for window in windows {
        let Expr::Modal { atom, .. } = &case.row(window.row)?.expr else {
            return Err(Error::Type);
        };
        for &(today, var) in window.choices.iter() {
            all.push((var, (atom.actor, atom.action, today)), f)?;
        }
    }
    charge(all.len(), rounds(all.len()), f)?;
    all.sort_unstable();
    if all.windows(2).any(|x| x[0].0 == x[1].0 && x[0].1 != x[1].1) {
        return Err(Error::Transition);
    }
    for &target in targets {
        for (var, _) in states[target as usize].valuation.values.iter() {
            f.step(rounds(all.len()))?;
            if all.binary_search_by_key(var, |x| x.0).is_ok() {
                return Err(Error::Transition);
            }
        }
    }
    let mut named = V::new();
    for &(var, occurrence) in all.iter() {
        named.push((occurrence, var), f)?;
    }
    charge(named.len(), rounds(named.len()), f)?;
    named.sort_unstable();
    let mut single = V::new();
    for x in named.chunk_by(|a, b| a == b) {
        single.push(x[0], f)?;
    }
    if single.windows(2).any(|x| x[0].0 == x[1].0) {
        return Err(Error::Transition);
    }
    Ok(single)
}

impl Instance {
    /// Walk a path from the initial state and return its last transition.
    pub(super) fn end(&self, c: ContextId, path: &Path, f: &mut Fuel) -> R<&Edge> {
        let context = self.context(c)?;
        let mut visited = super::farkas::filled(context.states.len(), false, f)?;
        let mut at = context.initial;
        let mut last = None;
        for &edge in path.edges.iter() {
            f.step(1)?;
            let edge = context.edges.get(edge as usize).ok_or(Error::Transition)?;
            visited[at as usize] = true;
            if edge.from != at || visited[edge.to as usize] {
                return Err(Error::Transition);
            }
            for &guard in edge.guards.iter() {
                if !eval(guard, &context.states[edge.to as usize].valuation, f)? {
                    return Err(Error::Transition);
                }
            }
            at = edge.to;
            last = Some(edge);
        }
        match last {
            Some(edge) if context.targets.contains(&at) => Ok(edge),
            _ => Err(Error::Transition),
        }
    }

    /// The rows in force at the end of a path when only the kept clauses are active.
    ///
    /// An override applies only between kept clauses.
    pub fn active_rows(
        &self,
        c: ContextId,
        path: &Path,
        keep: &[ClauseId],
        f: &mut Fuel,
    ) -> R<V<RowId>> {
        let end = self.end(c, path, f)?;
        charge(keep.len(), rounds(end.active.len()), f)?;
        if !keep.iter().all(|x| end.active.binary_search(x).is_ok()) {
            return Err(Error::Support);
        }
        let mut live = self.marked(keep, f)?;
        self.defeat(&mut live, f)?;
        self.rows_of(&live, f)
    }
}
