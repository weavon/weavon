//! The tile of a pattern paint and its placement on a painted shape.

use std::sync::Arc;

use super::{GradientUnits, Item, Scene, Transform};

/// A tile of drawn items that repeats across the painted area (`<pattern>`).
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    /// The first tile as `[x, y, width, height]`, in the units of `units`.
    pub tile: [f64; 4],
    /// Coordinate space of `tile` (`patternUnits`).
    pub units: GradientUnits,
    /// Coordinate space of `items` when `view_box` is `None` (`patternContentUnits`).
    pub content_units: GradientUnits,
    /// The `viewBox` that maps `items` into the tile.
    pub view_box: Option<[f64; 4]>,
    /// Maps pattern space to the user space of the painted item (`patternTransform`).
    pub transform: Transform,
    /// The tile content, shared by each item that the pattern paints.
    pub items: Arc<[Item]>,
}

impl Pattern {
    /// Returns the tile `[x, y, width, height]` in pattern space and the
    /// transform from the content to pattern space, for a shape whose
    /// bounding box is `bounds` (`[min_x, min_y, max_x, max_y]`). Returns
    /// `None` when the tile is empty, so the pattern paints nothing.
    pub(crate) fn place(&self, bounds: Option<[f64; 4]>) -> Option<([f64; 4], Transform)> {
        let bbox = bounds.map(|[x0, y0, x1, y1]| [x0, y0, x1 - x0, y1 - y0]);
        let [x, y, w, h] = match self.units {
            GradientUnits::UserSpaceOnUse => self.tile,
            GradientUnits::ObjectBoundingBox => {
                let [bx, by, bw, bh] = bbox?;
                let [x, y, w, h] = self.tile;
                [bx + x * bw, by + y * bh, w * bw, h * bh]
            }
        };
        if !(w > 0.0 && h > 0.0 && [x, y, w, h].iter().all(|v| v.is_finite())) {
            return None;
        }
        let content = match (self.view_box, self.content_units) {
            (Some(view_box), _) => Scene {
                width: w,
                height: h,
                view_box: Some(view_box),
                ..Scene::default()
            }
            .view_box_transform(),
            (None, GradientUnits::ObjectBoundingBox) => {
                let [_, _, bw, bh] = bbox?;
                Transform::scale(bw, bh)
            }
            (None, GradientUnits::UserSpaceOnUse) => Transform::identity(),
        };
        Some(([x, y, w, h], Transform::translate(x, y).multiply(content)))
    }
}
