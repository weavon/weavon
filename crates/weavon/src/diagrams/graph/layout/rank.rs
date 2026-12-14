//! Rank assignment for the layered layout.

/// Gives each node the length of the longest path to it.
pub(super) fn rank_nodes(count: usize, oriented: &[(usize, usize)]) -> Vec<usize> {
    let mut indegree = vec![0usize; count];
    let mut forward: Vec<Vec<usize>> = vec![Vec::new(); count];
    for &(from, to) in oriented {
        if from != to {
            if let Some(list) = forward.get_mut(from) {
                list.push(to);
            }
            if let Some(deg) = indegree.get_mut(to) {
                *deg += 1;
            }
        }
    }
    let mut rank = vec![0usize; count];
    let mut ready = Vec::new();
    for (node, &degree) in indegree.iter().enumerate() {
        if degree == 0 {
            ready.push(node);
        }
    }
    while let Some(node) = ready.pop() {
        let next_rank = rank.get(node).copied().unwrap_or(0) + 1;
        for &next in forward.get(node).map(Vec::as_slice).unwrap_or(&[]) {
            if let Some(r) = rank.get_mut(next) {
                *r = (*r).max(next_rank);
            }
            if let Some(deg) = indegree.get_mut(next) {
                *deg -= 1;
                if *deg == 0 {
                    ready.push(next);
                }
            }
        }
    }
    rank
}
