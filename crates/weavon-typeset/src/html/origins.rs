//! The paths of the prepared tree in the caller's tree.

use weavon_ast::SortColdFn as _;

use weavon_core::NodePath;

enum Origin {
    /// A node that the step moved. The nodes inside it keep their places.
    Moved(NodePath),
    /// A node that the step made from the raw node at this path, which is
    /// also the origin of each node inside it.
    Generated(NodePath),
}

/// The origin of each node that the step moved or made, by prepared path.
#[derive(Default)]
pub(super) struct Origins(Vec<(NodePath, Origin)>);

impl Origins {
    pub(super) fn moved(&mut self, prepared: NodePath, original: NodePath) {
        self.0.push((prepared, Origin::Moved(original)));
    }

    pub(super) fn generated(&mut self, prepared: NodePath, original: NodePath) {
        self.0.push((prepared, Origin::Generated(original)));
    }

    pub(super) fn finish(mut self) -> Self {
        // A later record for the same path replaces the earlier one.
        self.0.sort_cold_fn(|a, b| a.0.cmp(&b.0));
        self
    }

    /// Returns the path in the caller's tree of the node at `path`. The
    /// nearest recorded ancestor decides. A path without one is the same
    /// in both trees.
    pub(super) fn original(&self, path: &NodePath) -> NodePath {
        let indices = path.indices();
        for length in (1..=indices.len()).rev() {
            let (head, tail) = indices.split_at(length);
            let end = self.0.partition_point(|(key, _)| key.indices() <= head);
            if let Some((key, origin)) = self.0.get(..end).and_then(|entries| entries.last())
                && key.indices() == head
            {
                return match origin {
                    Origin::Moved(original) => {
                        NodePath::from_indices(original.indices().iter().chain(tail).copied())
                    }
                    Origin::Generated(original) => original.clone(),
                };
            }
        }
        path.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_mapping_of_nearest_ancestor_wins() {
        let path = |indices: [u32; 2]| NodePath::from_indices(indices);
        let mut origins = Origins::default();
        origins.generated(path([4, 7]), path([3, 2]));
        origins.moved(NodePath::from_indices([4]), NodePath::from_indices([1]));
        origins.generated(path([4, 7]), path([9, 1]));
        let origins = origins.finish();
        assert_eq!(
            origins.original(&NodePath::from_indices([4, 7, 3])),
            path([9, 1])
        );
        assert_eq!(origins.original(&path([4, 5])), path([1, 5]));
        assert_eq!(origins.original(&path([5, 7])), path([5, 7]));
    }
}
