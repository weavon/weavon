use crate::{
    BudgetError, Error, Fuel, Result, charge,
    outline::Outline,
    tap::{Converged, Image, MathNode, Record, Role},
};
use std::collections::{BTreeMap, BTreeSet};
use weavon_page_diff::SemanticRole;

#[derive(Clone, Copy)]
pub(super) enum Fact<'a> {
    Word(&'a str),
    Formula(&'a MathNode),
    Figure(&'a str),
}

pub(super) struct Token<'a> {
    pub fact: Fact<'a>,
    pub role: SemanticRole,
    /// The note or float that holds the token. Its text has its own order.
    pub flow: Option<u64>,
    pub joined: bool,
    pub links: Vec<u64>,
}

/// The tokens that the engine executed, in execution order. It comes from the
/// tap records and not from the projection.
pub(super) struct Inventory<'a> {
    pub order: Vec<u64>,
    pub tokens: BTreeMap<u64, Token<'a>>,
    pub images: BTreeMap<u64, &'a Image>,
    pub flows: BTreeSet<u64>,
}

#[derive(Clone, Copy)]
struct Place {
    /// The role of text in this group now. A heading ends at its first block.
    role: SemanticRole,
    /// The role of text that leaves the heading, such as a float in it.
    outside: SemanticRole,
    flow: Option<u64>,
}

pub(super) fn inventory<'a>(run: &'a Converged, f: &mut Fuel) -> Result<Inventory<'a>> {
    charge(f, run.records.len(), 1536)?;
    let heading_ends = Outline::new(run, f)?.heading_ends();
    let mut inv = Inventory {
        order: Vec::new(),
        tokens: BTreeMap::new(),
        images: BTreeMap::new(),
        flows: BTreeSet::new(),
    };
    let mut alts = BTreeMap::new();
    let mut labels = BTreeMap::new();
    let mut joined = BTreeSet::new();
    let mut refs = Vec::new();
    for r in &run.records {
        f.step(64)?;
        match r {
            Record::Alt(id, s, _) => {
                alts.insert(*id, s.as_str());
            }
            Record::Join(id) => {
                joined.insert(*id);
            }
            Record::Reference(id, key, _) => refs.push((*id, key.as_str())),
            _ => {}
        }
    }
    let mut stack: Vec<Place> = Vec::new();
    let mut hidden = 0usize;
    let mut groups = BTreeSet::new();
    for r in &run.records {
        f.step(128)?;
        let here = stack.last().copied();
        let (id, fact, role) = match r {
            Record::Open(id, role, _) => {
                if hidden > 0 || run.discarded.contains(id) {
                    hidden = hidden.checked_add(1).ok_or(BudgetError::Overflow)?;
                    continue;
                }
                groups.insert(*id);
                if heading_ends.contains(id)
                    && let Some(place) = stack.last_mut()
                {
                    place.role = place.outside;
                }
                let body = (SemanticRole::BodyText, SemanticRole::BodyText);
                let (around, outside) = stack.last().map_or(body, |p| (p.role, p.outside));
                let lifted = matches!(role, Role::Footnote | Role::Float);
                let flow = if lifted {
                    inv.flows.insert(*id);
                    Some(*id)
                } else {
                    here.and_then(|p| p.flow)
                };
                let (inside, outside) = match role {
                    Role::Section(_) | Role::Title => (SemanticRole::Heading, around),
                    Role::TableCell => (SemanticRole::TableCell, SemanticRole::TableCell),
                    Role::Footnote => (SemanticRole::Footnote, SemanticRole::Footnote),
                    Role::Caption => (SemanticRole::Caption, SemanticRole::Caption),
                    Role::Float => (outside, outside),
                    _ => (around, outside),
                };
                stack.push(Place {
                    role: inside,
                    outside,
                    flow,
                });
                if *role != Role::Figure {
                    continue;
                }
                let alt = *alts.get(id).ok_or(Error::Alignment)?;
                (*id, Fact::Figure(alt), SemanticRole::FigureAnnotation)
            }
            Record::Close if hidden > 0 => {
                hidden -= 1;
                continue;
            }
            Record::Close => {
                stack.pop();
                continue;
            }
            Record::Image(id, image) => {
                inv.images.insert(*id, image);
                continue;
            }
            Record::Label(id, key) => {
                if !run.discarded.contains(id) {
                    labels.entry(key.as_str()).or_insert(Vec::new()).push(*id);
                }
                continue;
            }
            Record::Word(id, s, _) => (
                *id,
                Fact::Word(s),
                here.map_or(SemanticRole::BodyText, |p| p.role),
            ),
            Record::Formula(id, tree, ..) => (*id, Fact::Formula(tree), SemanticRole::MathSymbol),
            Record::Unknown(id, e) if hidden == 0 && !run.discarded.contains(id) => {
                return Err(e.clone());
            }
            _ => continue,
        };
        if hidden > 0 || run.discarded.contains(&id) {
            continue;
        }
        inv.order.push(id);
        let flow = stack.last().ok_or(Error::Alignment)?.flow;
        let token = Token {
            fact,
            role,
            flow,
            joined: joined.contains(&id),
            links: Vec::new(),
        };
        if inv.tokens.insert(id, token).is_some() {
            return Err(Error::Alignment);
        }
    }
    let tokens = &inv.tokens;
    inv.images.retain(|id, _| tokens.contains_key(id));
    for (id, key) in refs {
        f.step(key.len().saturating_mul(64))?;
        let Some(token) = inv.tokens.get_mut(&id) else {
            continue;
        };
        let mut targets = labels.get(key).into_iter().flatten();
        let target = *targets
            .find(|id| groups.contains(id))
            .ok_or(Error::Alignment)?;
        if !token.links.contains(&target) {
            token.links.push(target);
        }
    }
    Ok(inv)
}
