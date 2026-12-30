use crate::*;
use Error::{Ambiguous, Invalid, Unrepresentable};

fn product(mut a: i128, mut b: i128, exp: i16) -> Result<i128> {
    if a == 0 || b == 0 {
        return Ok(0);
    }
    for _ in exp..0 {
        for factor in [2, 5] {
            if a % factor == 0 {
                a /= factor
            } else if b % factor == 0 {
                b /= factor
            } else {
                return Err(Unrepresentable);
            }
        }
    }
    ratio(a.checked_mul(b).ok_or(Unrepresentable)?, 1, exp.max(0))
}

fn solve(e: &Edge, i: usize, y: i128, nodes: &Nodes) -> Result<i128> {
    let at = |index: usize| &nodes[&e.inputs[index]];
    let x = |index| match at(index).value {
        Value::Number(v) => Ok(v),
        _ => Err(Invalid),
    };
    let target = nodes[&e.target].site.scale;
    match e.rule {
        Rule::Copy | Rule::Plot => Ok(y),
        Rule::Rounded { .. } if at(0).site.scale >= target => {
            ratio(y, 1, i16::from(target) - i16::from(at(0).site.scale))
        }
        Rule::Sum => {
            let rest = (0..e.inputs.len())
                .filter(|&k| k != i)
                .map(x)
                .collect::<Result<Vec<_>>>()?;
            y.checked_sub(exact::sum(&rest)?).ok_or(Unrepresentable)
        }
        Rule::Difference if i == 0 => y.checked_add(x(1)?).ok_or(Unrepresentable),
        Rule::Difference => x(0)?.checked_sub(y).ok_or(Unrepresentable),
        Rule::Ratio => {
            let exp = i16::from(at(0).site.scale) - i16::from(at(1).site.scale) - i16::from(target);
            if i == 0 {
                product(y, x(1)?, -exp)
            } else if y == 0 {
                Err(Ambiguous)
            } else {
                ratio(x(0)?, y, exp)
            }
        }
        _ => Err(Ambiguous),
    }
}

pub(crate) fn project(
    nodes: &mut Nodes,
    order: &[String],
    edges: &BTreeMap<&str, &Edge>,
    changes: &BTreeMap<String, Value>,
    f: &mut Fuel,
) -> Result<()> {
    let mut fixed = BTreeSet::new();
    for (id, n) in nodes.iter() {
        if n.site.kind == Kind::IxbrlFact || changes.contains_key(id) {
            fixed.insert(id.clone());
        }
    }
    loop {
        let count = fixed.len();
        for id in order {
            let Some(e) = edges.get(id.as_str()) else {
                continue;
            };
            f.step(1 + e.inputs.len())?;
            if !fixed.contains(id)
                && nodes[id].site.kind.numeric()
                && e.rule != Rule::Unsupported
                && e.inputs.iter().all(|k| fixed.contains(k))
            {
                let value = graph::compute(e, nodes, f)?;
                nodes.get_mut(id).ok_or(Invalid)?.value = value;
                fixed.insert(id.clone());
            }
        }
        let mut unresolved = false;
        for id in order.iter().rev() {
            let Some(e) = edges.get(id.as_str()) else {
                continue;
            };
            f.step(1 + e.inputs.len())?;
            if !fixed.contains(id) || !nodes[id].site.kind.numeric() {
                continue;
            }
            if e.rule == Rule::Unsupported {
                return Err(Error::ReadOnly);
            }
            let mut unknown = e
                .inputs
                .iter()
                .enumerate()
                .filter(|(_, k)| !fixed.contains(*k));
            let Some((i, k)) = unknown.next() else {
                continue;
            };
            if unknown.next().is_some() {
                unresolved = true;
                continue;
            }
            let Value::Number(y) = nodes[id].value else {
                return Err(Invalid);
            };
            let value = match solve(e, i, y, nodes) {
                Err(Ambiguous) => {
                    unresolved = true;
                    continue;
                }
                other => other?,
            };
            nodes.get_mut(k).ok_or(Invalid)?.value = Value::Number(value);
            fixed.insert(k.clone());
        }
        if !unresolved {
            return Ok(());
        }
        if fixed.len() == count {
            return Err(Ambiguous);
        }
    }
}
