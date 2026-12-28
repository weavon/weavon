//! The layered layout engine that places the nodes, edges and groups of a diagram.

mod block;
mod column;
mod coordinate;
mod cycle;
mod group;
mod order;
mod rank;
mod route;

use block::collapse;
use coordinate::{assign_coordinates, node_centers};
use cycle::mark_back_edges;
use group::{Bounds, Tree, fill_spans, merge};
use order::order_layers;
use rank::{rank_nodes, tighten_ranks};
use weavon_ast::SortCold as _;

use crate::diagrams::budget::Budget;
use crate::diagrams::metrics::Metrics;
use crate::diagrams::svg::{bold_text_width, label_lines};

use super::{Direction, Endpoint, Group, Limits, Node, Shape, VIRTUAL_POINTS_PER_EDGE, one_line};

#[derive(Clone, Copy)]
pub(crate) struct Layout<'a> {
    pub(crate) direction: Direction,
    pub(crate) metrics: &'a Metrics,
}

/// The width of a virtual point.
const VIRTUAL_WIDTH: f64 = 12.0;
/// The horizontal padding before and after a group title.
pub(crate) const GROUP_TITLE_PAD: f64 = 8.0;

/// The box `(x0, y0, x1, y1)` of a node or a group.
pub(crate) type Rect = (f64, f64, f64, f64);

/// Returns the width of a group title with its horizontal padding, or 0
/// when the group has no title.
pub(super) fn group_title_extent(title: &str) -> f64 {
    let title = one_line(title);
    if title.is_empty() {
        0.0
    } else {
        bold_text_width(&title) + 2.0 * GROUP_TITLE_PAD
    }
}

/// One item of a rank: a node, a virtual point of an edge, or an empty item
/// that holds a rank open for a group.
#[derive(Debug, Clone, Copy)]
struct Item {
    /// The node, or `None` for another item.
    node: Option<usize>,
    /// The size along the rank and across the rank.
    along: f64,
    across: f64,
    /// The group key that keeps group members together.
    group: Option<usize>,
    order: usize,
}

impl Item {
    /// Whether the item only holds a rank open for its group.
    fn is_empty(&self) -> bool {
        self.along == 0.0
    }
}

/// A size of a node: width and height.
pub(super) fn node_size(node: &Node, metrics: &Metrics) -> (f64, f64) {
    let lines = label_lines(&node.label);
    let (width, height) = metrics.label_size(&lines);
    let width = width.max(24.0);
    let pad_x = metrics.node_pad_x;
    let pad_y = metrics.node_pad_y;
    let (width, height) = match node.shape {
        Shape::Box | Shape::Rounded | Shape::Plain | Shape::Asymmetric => (
            width.max(metrics.node_min_width) + 2.0 * pad_x,
            height + 2.0 * pad_y,
        ),
        Shape::Hexagon | Shape::Parallelogram | Shape::Subroutine => {
            (width + 2.0 * pad_x + 8.0, height + 2.0 * pad_y)
        }
        Shape::Stadium => (width + 2.0 * pad_x + 12.0, height + 2.0 * pad_y),
        Shape::Database => (width + 2.0 * pad_x, height + 2.0 * pad_y + 12.0),
        Shape::Diamond => (width * 1.5 + 30.0, height * 1.5 + 28.0),
        Shape::Ellipse => (width * 1.3 + 24.0, height + 24.0),
        Shape::Circle => {
            let side = (width.max(height) + 24.0).max(48.0);
            (side, side)
        }
    };
    (node.width.unwrap_or(width), node.height.unwrap_or(height))
}

/// Output of the shared Sugiyama layered layout engine.
pub(crate) struct BoxLayout {
    /// Center `(x, y)` of each node.
    pub(crate) node_center: Vec<(f64, f64)>,
    /// Intermediate bend points for each edge (in edge direction from -> to).
    pub(crate) edge_middle: Vec<Vec<(f64, f64)>>,
    /// Bounding box `(x0, y0, x1, y1)` of each group, if non-empty.
    pub(crate) group_boxes: Vec<Option<Rect>>,
    /// Group indices sorted from outer (depth 0) to inner.
    pub(crate) group_order: Vec<usize>,
    /// Overall bounding box `(min_x, min_y, max_x, max_y)` of nodes and groups.
    pub(crate) bounds: Rect,
}

/// Runs the layered layout over pre-measured node boxes, edges, and
/// groups. Shared by flowcharts, DOT, D2, ER, Class, and State diagrams.
pub(crate) fn compute_layout(
    layout: Layout<'_>,
    sizes: &[(f64, f64)],
    edges: &[(Endpoint, Endpoint)],
    groups: &[Group],
    label_room: f64,
    limits: Limits,
    budget: &Budget,
) -> crate::StrResult<BoxLayout> {
    let Layout { direction, metrics } = layout;
    if sizes.is_empty() {
        return Ok(BoxLayout {
            node_center: Vec::new(),
            edge_middle: Vec::new(),
            group_boxes: Vec::new(),
            group_order: Vec::new(),
            bounds: (0.0, 0.0, 0.0, 0.0),
        });
    }
    budget.check()?;
    let mut collapsed = collapse(layout, sizes, edges, groups, label_room, limits, budget)?;
    let outer_sizes = &collapsed.sizes;
    let count = outer_sizes.len();
    let mut oriented = std::mem::take(&mut collapsed.edges);
    let reversed = mark_back_edges(count, &oriented);
    for ((from, to), &backward) in oriented.iter_mut().zip(&reversed) {
        if backward {
            std::mem::swap(from, to);
        }
    }
    budget.check()?;
    let rank = rank_nodes(count, &oriented);
    let rank = tighten_ranks(count, &oriented, &rank, budget);
    budget.check()?;
    let outer_groups = collapsed.outer_groups(groups, budget)?;
    let tree = Tree::new(&outer_groups, count, budget)?;
    let ranks =
        insert_virtual_points(layout, outer_sizes, &oriented, &tree, &rank, limits, budget)?;
    budget.check()?;
    let place = order_layers(&ranks.layers, &ranks.chains, &tree.paths, budget);
    budget.check()?;
    let mut bounds = Bounds::new(layout, &ranks.layers, &outer_groups, &tree.paths);
    let mut grid = assign_coordinates(
        direction,
        label_room,
        &ranks.layers,
        &place,
        &ranks.chains,
        &mut bounds,
        budget,
    );
    budget.check()?;
    let mut group_order: Vec<usize> = (0..groups.len()).collect();
    group_order.sort_cold_by_key(|&index| groups[index].depth);
    if metrics.orthogonal_edges && groups.is_empty() {
        coordinate::align_chains(&ranks, &mut grid, budget);
        column::optimize_columns(&ranks, &reversed, edges, sizes, metrics, &mut grid, budget);
        budget.check()?;
    }
    let item_centers = node_centers(&grid, &ranks.position);
    let node_center = collapsed.place_members(&item_centers, budget)?;
    let mut group_boxes = bounds.boxes(&grid);
    collapsed.place_groups(&item_centers, &mut group_boxes);

    let mut edge_middle = if metrics.orthogonal_edges {
        let input = route::OrthogonalInput {
            chains: &ranks.chains,
            reversed: &reversed,
            edges,
            node_center: &node_center,
            sizes,
            group_boxes: &group_boxes,
            layers: &ranks.layers,
            grid: &grid,
            metrics,
            budget,
        };
        route::orthogonal_edge_middle(&input)?
    } else {
        route::edge_middle(&ranks.chains, &reversed, &grid)
    };
    collapsed.place_edges(&item_centers, &mut edge_middle, budget)?;
    budget.check()?;

    let mut overall: Option<Rect> = None;
    for (&(x, y), &(w, h)) in node_center.iter().zip(sizes) {
        overall = Some(merge(
            overall,
            (x - w / 2.0, y - h / 2.0, x + w / 2.0, y + h / 2.0),
        ));
    }
    for gb in group_boxes.iter().flatten() {
        overall = Some(merge(overall, *gb));
    }

    Ok(BoxLayout {
        node_center,
        edge_middle,
        group_boxes,
        group_order,
        bounds: overall.unwrap_or((0.0, 0.0, 0.0, 0.0)),
    })
}

struct Ranks {
    layers: Vec<Vec<Item>>,
    position: Vec<(usize, usize)>,
    chains: Vec<Vec<(usize, usize)>>,
}

fn insert_virtual_points(
    layout: Layout<'_>,
    sizes: &[(f64, f64)],
    oriented: &[(usize, usize)],
    tree: &Tree,
    rank: &[usize],
    limits: Limits,
    budget: &Budget,
) -> crate::StrResult<Ranks> {
    let count = sizes.len();
    let rank_of = |node: usize| rank.get(node).copied().unwrap_or(0);
    let virtual_points: usize = oriented
        .iter()
        .map(|&(from, to)| rank_of(to).saturating_sub(rank_of(from) + 1))
        .sum();
    let max_virtual = limits.max_edges.saturating_mul(VIRTUAL_POINTS_PER_EDGE);
    if virtual_points > max_virtual {
        return Err(weavon_ast::join_text!(
            "the long edges need more than ",
            max_virtual,
            " bend points (the edge limit)"
        )
        .into());
    }
    let horizontal = layout.direction.horizontal();
    let rank_count = rank.iter().copied().max().map_or(0, |max| max + 1);
    let mut layers: Vec<Vec<Item>> = vec![Vec::new(); rank_count];
    let mut position = vec![(0, 0); count];
    for (node, ((&(width, height), &rank), &group)) in
        sizes.iter().zip(rank).zip(&tree.node_group).enumerate()
    {
        budget.step()?;
        let (along, across) = if horizontal {
            (height, width)
        } else {
            (width, height)
        };
        if let Some(layer) = layers.get_mut(rank) {
            position[node] = (rank, layer.len());
            layer.push(Item {
                node: Some(node),
                along,
                across,
                group,
                order: if layout.metrics.orthogonal_edges {
                    node
                } else {
                    layer.len()
                },
            });
        }
    }
    let mut chains: Vec<Vec<(usize, usize)>> = Vec::with_capacity(oriented.len());
    for &(from, to) in oriented {
        budget.step()?;
        let mut chain = vec![position.get(from).copied().unwrap_or((0, 0))];
        let (a, b) = (tree.node_group[from], tree.node_group[to]);
        let shared = if layout.metrics.orthogonal_edges {
            tree.shared(a, b).or(b).or(a)
        } else {
            tree.shared(a, b)
        };
        for (layer_index, layer) in layers
            .iter_mut()
            .enumerate()
            .take(rank_of(to))
            .skip(rank_of(from) + 1)
        {
            budget.step()?;
            layer.push(Item {
                node: None,
                along: VIRTUAL_WIDTH,
                across: 0.0,
                group: shared,
                order: if layout.metrics.orthogonal_edges {
                    to
                } else {
                    layer.len()
                },
            });
            chain.push((layer_index, layer.len() - 1));
        }
        chain.push(position.get(to).copied().unwrap_or((0, 0)));
        chains.push(chain);
    }
    fill_spans(&mut layers, &tree.paths);
    Ok(Ranks {
        layers,
        position,
        chains,
    })
}
