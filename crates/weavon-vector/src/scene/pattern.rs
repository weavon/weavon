//! The tile of a pattern paint and its placement on a painted shape.

use std::sync::Arc;

use super::{GradientUnits, Item, Transform};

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
            (Some(_), _) => fit_view_box(self.view_box, w, h),
            (None, GradientUnits::ObjectBoundingBox) => {
                let [_, _, bw, bh] = bbox?;
                Transform::scale(bw, bh)
            }
            (None, GradientUnits::UserSpaceOnUse) => Transform::identity(),
        };
        Some(([x, y, w, h], Transform::translate(x, y).multiply(content)))
    }
}

/// Returns the transform that fits `view_box` into `[0..width, 0..height]`
/// with `xMidYMid meet`, or the identity when either box is degenerate.
pub(crate) fn fit_view_box(view_box: Option<[f64; 4]>, width: f64, height: f64) -> Transform {
    let Some([vx, vy, vw, vh]) = view_box else {
        return Transform::identity();
    };
    let sizes = [vw, vh, width, height];
    if !(vx.is_finite() && vy.is_finite() && sizes.iter().all(|v| v.is_finite() && *v > 0.0)) {
        return Transform::identity();
    }
    let s = (width / vw).min(height / vh);
    let tx = (width - vw * s) * 0.5 - vx * s;
    let ty = (height - vh * s) * 0.5 - vy * s;
    Transform([s, 0.0, 0.0, s, tx, ty])
}
