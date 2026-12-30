use crate::inventory::{Definition, Reference};
use crate::*;

type Table = BTreeMap<String, BTreeMap<String, Vec<usize>>>;

pub(crate) const UNREADABLE: &str = "unreadable_value";

pub(crate) fn home(c: &Clause) -> String {
    c.scope
        .last()
        .cloned()
        .unwrap_or_else(|| format!("doc{}", c.anchor.source))
}

fn defined(body: &str) -> Vec<(bool, &str, &str)> {
    let lower = body.to_ascii_lowercase();
    let meanings = ["means ", "mean ", "shall mean ", "has the meaning "];
    body.match_indices('{')
        .filter_map(|(at, _)| {
            let rest = &body[at + 1..];
            let (term, rest) = rest.split_at(rest.find(['{', '}'])?);
            let rest = rest.strip_prefix('}')?;
            let before = lower[..at].trim_end();
            let after = lower[body.len() - rest.len()..].trim_start();
            let defines =
                before.ends_with("define") || meanings.iter().any(|m| after.starts_with(m));
            (defines && line(term)).then_some((before == "define", term.trim(), rest))
        })
        .collect()
}

fn token(rest: &str) -> Option<&str> {
    let value = rest.trim().strip_prefix('=')?;
    let value = value.trim_end_matches(['.', ';']).trim();
    let known = parse::variable(value)
        || parse::fraction(value).is_some()
        || parse::ordinal(value).is_some();
    known.then_some(value)
}

fn nearest(
    c: &Clause,
    table: &Table,
    key: &str,
    outer: bool,
) -> std::result::Result<usize, &'static str> {
    let entries = table.get(key).ok_or("undefined_term")?;
    let doc = format!("doc{}", c.anchor.source);
    let parent = (c.anchor.source != 0).then_some("doc0");
    for node in c
        .scope
        .iter()
        .rev()
        .map(String::as_str)
        .chain([doc.as_str()])
        .chain(parent)
        .skip(usize::from(outer))
    {
        if let Some(ids) = entries.get(node) {
            return match ids.as_slice() {
                [one] => Ok(*one),
                _ => Err("ambiguous_shadow"),
            };
        }
    }
    Err("out_of_scope")
}

fn target<'a>(text: &'a str, diagnostics: &mut Vec<Diagnostic>) -> Option<&'a str> {
    let id = text.trim();
    let prefix = id.strip_prefix("cl_");
    if prefix.is_some_and(|name| slug(name, 60)) {
        return Some(id);
    }
    if prefix.is_some() || !line(id) {
        diagnostics.push(Diagnostic::UnreadLink(id.into()));
    }
    None
}

fn links(c: &mut Clause, ids: &BTreeMap<String, usize>, headings: &BTreeSet<usize>) {
    let mut found = Vec::new();
    let mut body = c.body.strip_suffix('.').unwrap_or(&c.body).trim();
    let mut precedence = None;
    if let Some(rest) = body.strip_prefix("notwithstanding ")
        && let Some((id, rule)) = rest.split_once([' ', ','])
        && let Some(id) = target(id, &mut found)
    {
        precedence = Some(id);
        body = rule.trim();
    }
    let see = body
        .rsplit_once(" see ")
        .or_else(|| Some(("", body.strip_prefix("see ")?)));
    if let Some((rule, id)) = see
        && let Some(id) = target(id, &mut found)
    {
        c.cross_reference = Some(id.into());
        body = rule.trim();
    }
    if let Some((rule, id)) = body
        .rsplit_once(" overrides ")
        .or_else(|| body.rsplit_once(" notwithstanding "))
        && let Some(id) = target(id, &mut found)
    {
        if precedence.replace(id).is_some() {
            found.push(Diagnostic::InvalidExpression);
        }
        body = rule.trim();
    }
    if let Some(id) = precedence {
        c.overrides = Some(id.into());
        match ids.get(id) {
            None => found.push(Diagnostic::DanglingOverride(id.into())),
            Some(at) if headings.contains(at) => {
                found.push(Diagnostic::HeadingOverride(id.into()));
            }
            Some(_) => {}
        }
    }
    if let Some(id) = &c.cross_reference
        && (!ids.contains_key(id) || *id == c.id)
    {
        found.push(Diagnostic::MissingReference(id.clone()));
    }
    c.body = body.to_owned();
    c.diagnostics = found;
}

fn cycles(clauses: &mut [Clause], ids: &BTreeMap<String, usize>, f: &mut Fuel) -> Result<()> {
    charge(f, clauses.len(), 96, 32)?;
    let mut done = vec![false; clauses.len()];
    let mut path = Vec::new();
    let mut positions = vec![None; clauses.len()];
    for start in 0..clauses.len() {
        let mut node = Some(start);
        while let Some(i) = node {
            if done[i] {
                break;
            }
            if let Some(pos) = positions[i] {
                for &index in &path[pos..] {
                    let c: &mut Clause = &mut clauses[index];
                    c.diagnostics.push(Diagnostic::PriorityCycle);
                    c.status = Status::Outside(Reason::AmbiguousSyntax);
                }
                break;
            }
            positions[i] = Some(path.len());
            path.push(i);
            node = clauses[i]
                .overrides
                .as_ref()
                .and_then(|id| ids.get(id))
                .copied();
        }
        for index in path.drain(..) {
            done[index] = true;
        }
    }
    Ok(())
}

fn window(c: &Clause, form: bool) -> bool {
    let has_form = |atom: &Atom| matches!(atom, Atom::Duty { dated, .. } if *dated == form);
    c.atoms.iter().any(has_form)
}

fn one_calendar(clauses: &mut [Clause], f: &mut Fuel) -> Result<()> {
    for c in clauses.iter() {
        f.step(sum(c.atoms.len(), 1)?)?;
    }
    if clauses.iter().any(|c| window(c, true)) {
        for c in clauses.iter_mut().filter(|c| window(c, false)) {
            c.atoms.clear();
            c.guards.clear();
            c.unread = None;
            c.diagnostics.push(Diagnostic::DayNumber);
            c.status = Status::Outside(Reason::AmbiguousSyntax);
        }
    }
    Ok(())
}

fn named<'a>(text: &'a str, ids: &'a BTreeMap<String, usize>) -> impl Iterator<Item = usize> + 'a {
    let part = |b: &u8| b.is_ascii_alphanumeric() || b"_.:/-".contains(b);
    text.match_indices("cl_").filter_map(move |(at, _)| {
        let whole = at == 0 || !part(&text.as_bytes()[at - 1]);
        let len = text.as_bytes()[at..].iter().take_while(|b| part(b)).count();
        let id = whole.then_some(&text[at..at + len])?;
        ids.get(id)
            .or_else(|| ids.get(id.trim_end_matches(['.', ':', '/', '-'])))
            .copied()
    })
}

fn placed(
    clauses: &[Clause],
    places: &BTreeMap<String, usize>,
    f: &mut Fuel,
) -> Result<Vec<(usize, usize)>> {
    let mut found = Vec::new();
    let mut nodes: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut section = (0, None);
    for (i, c) in clauses.iter().enumerate() {
        charge(f, sum(c.scope.len(), 2)?, 64, 512)?;
        f.step(product(c.anchor.address.len(), 48)?)?;
        let own = c.label.as_deref();
        if let Some(node) = c.scope.last() {
            nodes.entry(node).or_insert(own);
        }
        if section.0 != c.anchor.source {
            section = (c.anchor.source, None);
        }
        if own.is_some_and(|label| label.starts_with(|c: char| c.is_ascii_digit())) {
            section.1 = own;
        }
        if !matches!(c.status, Status::Formalized | Status::Partial(_)) {
            continue;
        }
        let around = c.scope.iter().filter_map(|node| *nodes.get(node.as_str())?);
        let cause = around
            .chain(own)
            .chain(section.1)
            .chain(mention::paragraphs(&c.anchor.address))
            .flat_map(mention::wider)
            .chain([mention::EVERY])
            .find_map(|label| places.get(label));
        found.extend(cause.map(|cause| (i, *cause)));
    }
    Ok(found)
}

fn doubts(clauses: &mut [Clause], ids: &BTreeMap<String, usize>, f: &mut Fuel) -> Result<()> {
    let mut headings = BTreeMap::new();
    let mut places = BTreeMap::new();
    let mut open = Vec::new();
    for (i, c) in clauses.iter().enumerate() {
        charge(f, 1, 64, 8)?;
        let unread = match c.status {
            Status::Structural | Status::Formalized => {
                open.extend(c.doubt.map(|cause| (i, cause)));
                continue;
            }
            Status::Partial(_) => {
                open.push((i, i));
                c.unread.as_deref().unwrap_or_default()
            }
            Status::Outside(_) => &c.body,
        };
        charge(f, unread.len(), 1, 2)?;
        for place in mention::mentions(unread, f)? {
            charge(f, 1, 128, 32)?;
            places.entry(place).or_insert(i);
        }
        let over = c.overrides.as_ref().and_then(|id| ids.get(id)).copied();
        for at in named(unread, ids).chain(over).filter(|at| *at != i) {
            charge(f, 1, 128, 32)?;
            if clauses[at].status == Status::Structural {
                headings.entry(home(&clauses[at])).or_insert(i);
            } else {
                open.push((at, i));
            }
        }
    }
    if !headings.is_empty() {
        for (i, c) in clauses.iter().enumerate() {
            charge(f, sum(c.scope.len(), 1)?, 8, 32)?;
            let cause = c.scope.iter().find_map(|node| headings.get(node));
            open.extend(cause.map(|cause| (i, *cause)));
        }
    }
    if !places.is_empty() {
        open.extend(placed(clauses, &places, f)?);
    }
    let mut users: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, c) in clauses.iter().enumerate() {
        for at in c.references.iter().filter_map(|r| r.target.ok()) {
            charge(f, 1, 64, 32)?;
            users.entry(at).or_default().push(i);
        }
    }
    for c in clauses.iter_mut() {
        c.doubt = None;
    }
    while let Some((at, cause)) = open.pop() {
        f.step(1)?;
        if clauses[at].doubt.is_some() {
            continue;
        }
        if at != cause {
            charge(f, clauses[cause].id.len(), 2, 1)?;
            let id = clauses[cause].id.clone();
            clauses[at].diagnostics.push(Diagnostic::Uncertain(id));
        }
        clauses[at].doubt = Some(cause);
        let over = clauses[at].overrides.as_ref().and_then(|id| ids.get(id));
        let used = users.get(&at).into_iter().flatten().chain(over);
        open.extend(used.map(|next| (*next, cause)));
    }
    Ok(())
}

pub(crate) fn resolve(
    clauses: &mut [Clause],
    ids: &BTreeMap<String, usize>,
    vars: &parse::Vars,
    f: &mut Fuel,
) -> Result<()> {
    parse::validate(vars, f)?;
    let mut constants: BTreeSet<&str> = vars.keys().map(String::as_str).collect();
    constants.extend(["true", "false"]);
    for ty in vars.values() {
        if let Type::Enum { values, .. } = ty {
            constants.extend(values.iter().map(String::as_str));
        }
    }
    let headings: BTreeSet<usize> = (0..clauses.len())
        .filter(|i| clauses[*i].status == Status::Structural)
        .collect();
    let mut table = Table::new();
    let mut amended = BTreeMap::new();
    let mut values = BTreeMap::new();
    for (i, c) in clauses.iter_mut().enumerate() {
        if c.status == Status::Structural {
            continue;
        }
        charge(f, sum(c.body.len(), 1)?, 12, 12)?;
        let found = defined(&c.body);
        let value = match found[..] {
            [(true, _, rest)] => token(rest).map(str::to_owned),
            _ => None,
        };
        let first = found.first().map(|(_, term, _)| (*term).to_owned());
        for (_, term, _) in found {
            charge(f, 1, 3072, 32)?;
            let key = term_key(term, f)?;
            if c.amendment {
                amended.entry(key).or_insert(i);
            } else {
                let scopes = table.entry(key).or_default();
                scopes.entry(home(c)).or_default().push(i);
            }
        }
        if c.amendment {
            continue;
        }
        let Some(term) = first else {
            links(c, ids, &headings);
            continue;
        };
        c.status = match &value {
            None => {
                c.diagnostics
                    .push(Diagnostic::UnreadableValue(term.clone()));
                Status::Outside(Reason::UnsupportedLogic)
            }
            Some(name) if parse::variable(name) && !constants.contains(name.as_str()) => {
                c.diagnostics
                    .push(Diagnostic::UnknownVariable(name.clone()));
                Status::Outside(Reason::AmbiguousSyntax)
            }
            Some(_) => Status::Formalized,
        };
        values.insert(i, value.clone());
        c.definition = Some(Definition {
            term,
            value,
            shadows: None,
        });
    }
    cycles(clauses, ids, f)?;
    for c in clauses.iter_mut() {
        if c.status == Status::Structural || c.amendment {
            continue;
        }
        if let Some(def) = &c.definition {
            let key = term_key(&def.term, f)?;
            let outer = nearest(c, &table, &key, true).ok();
            if nearest(c, &table, &key, false).is_err() {
                c.diagnostics
                    .push(Diagnostic::AmbiguousShadow(def.term.clone()));
                c.status = Status::Outside(Reason::AmbiguousSyntax);
            }
            if let Some(def) = &mut c.definition {
                def.shadows = outer;
            }
            continue;
        }
        let mut tail = c.body.as_str();
        let mut text = String::new();
        let mut terms = Vec::new();
        while let Some((prefix, rest)) = tail.split_once('{') {
            text.push_str(prefix);
            let Some((term, suffix)) = rest.split_once('}') else {
                c.diagnostics.push(Diagnostic::InvalidExpression);
                break;
            };
            if !line(term) || term.contains('{') {
                c.diagnostics.push(Diagnostic::InvalidExpression);
                break;
            }
            charge(f, 1, 1024, 64)?;
            let key = term_key(term, f)?;
            c.doubt = c.doubt.or(amended.get(&key).copied());
            let target = nearest(c, &table, &key, false).and_then(|i| match values.get(&i) {
                Some(Some(value)) => {
                    text.push_str(&format!("{{{}}}", terms.len()));
                    terms.push(value.clone());
                    Ok(i)
                }
                _ => Err(UNREADABLE),
            });
            if let Err(why) = target {
                let term = term.to_owned();
                c.diagnostics.push(match why {
                    "out_of_scope" => Diagnostic::OutOfScope(term),
                    "ambiguous_shadow" => Diagnostic::AmbiguousShadow(term),
                    UNREADABLE => Diagnostic::UnreadableValue(term),
                    _ => Diagnostic::UndefinedTerm(term),
                });
            }
            c.references.push(Reference {
                text: term.into(),
                target,
            });
            tail = suffix;
        }
        text.push_str(tail);
        if c.diagnostics.is_empty() {
            let names = parse::Names {
                vars,
                terms: &terms,
            };
            parse::clause(c, &text, &names, f)?;
        } else {
            c.status = Status::Outside(Reason::AmbiguousSyntax);
        }
    }
    one_calendar(clauses, f)?;
    doubts(clauses, ids, f)
}
