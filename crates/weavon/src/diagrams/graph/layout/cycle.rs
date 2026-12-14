//! Cycle breaking for the layered layout.

/// Marks the edges that close a cycle, so the ranking can reverse them.
pub(super) fn mark_back_edges(count: usize, edges: &[(usize, usize)]) -> Vec<bool> {
    let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (index, &(from, to)) in edges.iter().enumerate() {
        if from != to
            && let Some(list) = outgoing.get_mut(from)
        {
            list.push(index);
        }
    }
    let mut reversed = vec![false; edges.len()];
    let mut state = vec![0u8; count]; // 0 new, 1 on the stack, 2 done
    for start in 0..count {
        if state.get(start).copied().unwrap_or(2) != 0 {
            continue;
        }
        let mut stack = vec![(start, 0usize)];
        if let Some(slot) = state.get_mut(start) {
            *slot = 1;
        }
        while let Some(&mut (node, ref mut next)) = stack.last_mut() {
            if let Some(&edge) = outgoing.get(node).and_then(|v| v.get(*next)) {
                *next += 1;
                let target = edges.get(edge).map_or(0, |&(_, t)| t);
                match state.get_mut(target) {
                    Some(slot @ 0) => {
                        *slot = 1;
                        stack.push((target, 0));
                    }
                    Some(1) => {
                        if let Some(slot) = reversed.get_mut(edge) {
                            *slot = true;
                        }
                    }
                    _ => {}
                }
            } else {
                if let Some(slot) = state.get_mut(node) {
                    *slot = 2;
                }
                stack.pop();
            }
        }
    }
    reversed
}
