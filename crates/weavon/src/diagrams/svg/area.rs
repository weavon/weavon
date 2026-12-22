//! The area that the shapes of a drawing cover.

/// The space around a drawing in pixels.
const MARGIN: f64 = 16.0;
/// The largest width and height of a drawing in pixels.
pub(crate) const MAX_CANVAS: f64 = 16_384.0;
/// The largest distance of a shape from the origin in pixels. A viewer keeps
/// a coordinate in 32 bits, and a larger one loses its decimal place.
const MAX_COORDINATE: f64 = 1_000_000.0;

#[derive(Debug, Clone, Copy)]
pub(super) enum Area {
    Empty,
    Covered {
        min: (f64, f64),
        max: (f64, f64),
    },
    /// A shape is too far from the origin, or its place is not a number.
    TooFar,
}

impl Area {
    pub(super) fn include(&mut self, x: f64, y: f64) {
        *self = match *self {
            _ if !(x.abs() <= MAX_COORDINATE && y.abs() <= MAX_COORDINATE) => Area::TooFar,
            Area::Empty => Area::Covered {
                min: (x, y),
                max: (x, y),
            },
            Area::Covered { min, max } => Area::Covered {
                min: (min.0.min(x), min.1.min(y)),
                max: (max.0.max(x), max.1.max(y)),
            },
            Area::TooFar => Area::TooFar,
        };
    }

    pub(super) fn include_area(&mut self, other: Area) {
        match other {
            Area::Empty => {}
            Area::Covered { min, max } => {
                self.include(min.0, min.1);
                self.include(max.0, max.1);
            }
            Area::TooFar => *self = Area::TooFar,
        }
    }

    /// Adds free space to the left, the top, the right and the bottom.
    pub(super) fn pad(&mut self, [left, top, right, bottom]: [f64; 4]) {
        if let Area::Covered { min, max } = *self {
            self.include(min.0 - left, min.1 - top);
            self.include(max.0 + right, max.1 + bottom);
        }
    }

    /// The middle of the upper side.
    pub(super) fn top(self) -> (f64, f64) {
        match self {
            Area::Covered { min, max } => (f64::midpoint(min.0, max.0), min.1),
            Area::Empty | Area::TooFar => (0.0, 0.0),
        }
    }

    /// The left side, the upper side, the width and the height of the view.
    pub(super) fn view(self) -> crate::StrResult<[f64; 4]> {
        let (min, max) = match self {
            Area::Empty => ((0.0, 0.0), (0.0, 0.0)),
            Area::Covered { min, max } => (min, max),
            Area::TooFar => {
                return Err(
                    "a shape is more than 1000000 pixels from the origin (the size limit)".into(),
                );
            }
        };
        let (x, y) = ((min.0 - MARGIN).floor(), (min.1 - MARGIN).floor());
        let width = (max.0 + MARGIN).ceil() - x;
        let height = (max.1 + MARGIN).ceil() - y;
        if width > MAX_CANVAS || height > MAX_CANVAS {
            return Err("the drawing is larger than 16384 pixels (the size limit)".into());
        }
        Ok([x, y, width, height])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_without_a_usable_place_does_not_make_an_empty_drawing() {
        assert_eq!(Area::Empty.view().ok(), Some([-16.0, -16.0, 32.0, 32.0]));
        for place in [f64::NAN, f64::INFINITY, -1e20, 1e7] {
            for (x, y) in [(place, 0.0), (0.0, place)] {
                let mut area = Area::Empty;
                area.include(x, y);
                area.include(1.0, 1.0);
                assert!(area.view().is_err(), "{x} {y}");
                let mut outer = Area::Empty;
                outer.include_area(area);
                assert!(outer.view().is_err(), "{x} {y}");
            }
        }
    }
}
