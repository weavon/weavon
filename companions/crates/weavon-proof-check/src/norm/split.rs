//! Integer branch trees with one exact refutation at each leaf.

use super::{
    Var,
    farkas::{Bound, Dual, Inequality, contradiction, filled},
};
use crate::{Error, R, V};
use weavon_base::Fuel;

const DEPTH: usize = 16;

/// One node of a tree in postorder. Children precede their parent and the root is last.
#[derive(Debug, PartialEq, Eq)]
pub enum Branch {
    Leaf(Dual),
    /// Prove `var <= bound` on the left and `var >= bound + 1` on the right.
    Split {
        var: Var,
        bound: i128,
        left: u32,
        right: u32,
    },
}

/// Replay each leaf over its own path and return the rows that carry weight in any leaf.
/// `column` maps an integer variable to its position and rejects each other variable.
pub(crate) fn replay(
    rows: &[&Inequality],
    width: usize,
    tree: &[Branch],
    column: impl Fn(Var) -> R<usize>,
    f: &mut Fuel,
) -> R<V<bool>> {
    check_shape(tree, f)?;
    let mut used = filled(rows.len(), false, f)?;
    let mut path = V::new();
    let mut open = V::new();
    open.push((tree.len() - 1, None), f)?;
    while let Some((at, step)) = open.pop() {
        f.step(1)?;
        if let Some((depth, bound)) = step {
            while path.len() > depth {
                path.pop();
            }
            path.push(bound, f)?;
        }
        if path.len() > DEPTH {
            return Err(Error::Split);
        }
        match &tree[at] {
            Branch::Leaf(dual) => contradiction(rows, &path, width, dual, &mut used, f)?,
            Branch::Split {
                var,
                bound,
                left,
                right,
            } => {
                let next = bound.checked_add(1).ok_or(Error::Split)?;
                let column = column(*var)?;
                for (child, negated, limit) in [(*right, true, -next), (*left, false, *bound)] {
                    let bound = Bound {
                        column,
                        negated,
                        limit,
                    };
                    open.push((child as usize, Some((path.len(), bound))), f)?;
                }
            }
        }
    }
    Ok(used)
}

/// Require a split root and exactly one parent for each other node.
fn check_shape(tree: &[Branch], f: &mut Fuel) -> R<()> {
    if !matches!(tree.last(), Some(Branch::Split { .. })) {
        return Err(Error::Split);
    }
    let mut owned = filled(tree.len(), false, f)?;
    for (at, node) in tree.iter().enumerate() {
        let Branch::Split { left, right, .. } = node else {
            continue;
        };
        for child in [*left as usize, *right as usize] {
            if child >= at || core::mem::replace(&mut owned[child], true) {
                return Err(Error::Split);
            }
        }
    }
    if owned[..tree.len() - 1].contains(&false) {
        return Err(Error::Split);
    }
    Ok(())
}
