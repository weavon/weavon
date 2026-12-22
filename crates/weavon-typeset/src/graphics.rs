//! The graphics that the layout places: images and compiled LaTeX fragments.
//!
//! The layout reads only the size of a graphic. The caller keeps the content
//! of each graphic behind [`Graphics`], and the layout names it by its index
//! in [`DrawOp::Image`](super::display::DrawOp::Image).

use weavon_ast::Attr;
use weavon_core::Context;
use weavon_scene::RelativeRect;

use crate::PdfResult as Result;

/// The largest width or height of an image on the page, in points. It is
/// the largest page side.
pub const MAX_POINTS: f64 = 14_400.0;
/// The smallest width or height of an image on the page, in points.
pub const MIN_POINTS: f64 = 0.5;

/// A graphic that the page can show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Graphic {
    /// The index of the graphic in the store of the caller.
    pub index: usize,
    /// The natural width and height in points.
    pub natural: (f64, f64),
    /// The baseline in points above the bottom edge at the natural size.
    /// `None` when the graphic does not state one.
    pub baseline: Option<f64>,
}

/// A graphic and the part of it that the page shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ImageView {
    pub(crate) index: usize,
    pub(crate) crop: RelativeRect,
}

impl ImageView {
    pub(crate) fn full(index: usize) -> Self {
        let crop = RelativeRect::default();
        Self { index, crop }
    }
}

/// The box of the full image whose part inside `crop` fills a box of `w` x
/// `h`. It is the left, the top, the width and the height, from the top left
/// corner of that box.
pub(crate) fn uncropped(crop: &RelativeRect, w: f64, h: f64) -> (f64, f64, f64, f64) {
    let [left, top, right, bottom] = [crop.left(), crop.top(), crop.right(), crop.bottom()]
        .map(|side| f64::from(side.get()) / 100_000.0);
    let (full_w, full_h) = (w / (1.0 - left - right), h / (1.0 - top - bottom));
    (-left * full_w, -top * full_h, full_w, full_h)
}

/// The source of the graphics of one document.
///
/// The layout can ask for the same graphic more than one time, because it
/// can need more than one pass. An implementation gives the same answer each
/// time and emits each diagnostic one time.
pub trait Graphics {
    /// Returns the image at `url`, or `None` when the page must show the alt
    /// text. Returns an error only when the conversion must stop.
    fn image(&mut self, context: &mut Context, url: &str, alt: &str) -> Result<Option<Graphic>>;

    /// Returns the image at `url` as a data URI, for an SVG graphic that
    /// contains the image. Returns `None` when the image does not load.
    fn data_uri(&mut self, context: &mut Context, url: &str) -> Option<String>;

    /// Compiles raw LaTeX as a standalone graphic. Returns the reason when it
    /// fails.
    fn fragment(
        &mut self,
        context: &mut Context,
        source: &str,
    ) -> std::result::Result<Graphic, String>;
}

#[cfg(test)]
pub(crate) struct NoGraphics;

#[cfg(test)]
impl Graphics for NoGraphics {
    fn image(&mut self, _: &mut Context, _: &str, _: &str) -> Result<Option<Graphic>> {
        Ok(None)
    }

    fn data_uri(&mut self, _: &mut Context, _: &str) -> Option<String> {
        None
    }

    fn fragment(&mut self, _: &mut Context, _: &str) -> std::result::Result<Graphic, String> {
        Err("no engine".to_owned())
    }
}

/// Returns the width and the height that the attributes of an image ask
/// for, in points. `content` is the width and the height of the page
/// content area, for percentages. A missing dimension keeps the aspect
/// ratio, and no dimension gives the natural size. Each side is at most
/// [`MAX_POINTS`], with the same aspect ratio.
pub(crate) fn requested_size(attr: &Attr, natural: (f64, f64), content: (f64, f64)) -> (f64, f64) {
    let attribute = |name: &str, whole: f64| {
        attr.attributes
            .iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| attribute_length(value, whole))
    };
    let (natural_w, natural_h) = (natural.0.max(0.01), natural.1.max(0.01));
    let ratio = natural_h / natural_w;
    let size = match (
        attribute("width", content.0),
        attribute("height", content.1),
    ) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * ratio),
        (None, Some(h)) => (h / ratio, h),
        (None, None) => (natural_w, natural_h),
    };
    fit(size, MAX_POINTS, MAX_POINTS)
}

/// Reads an image dimension: a length with a unit, a percentage of
/// `whole`, or a number of pixels at 96 pixels for each inch. The result
/// is at most [`MAX_POINTS`].
fn attribute_length(value: &str, whole: f64) -> Option<f64> {
    let value = value.trim();
    let points = if let Some(percent) = value.strip_suffix('%') {
        percent.trim().parse::<f64>().ok()? / 100.0 * whole
    } else if let Ok(pixels) = value.parse::<f64>() {
        pixels * 0.75
    } else {
        super::page_size::parse_points(value)?
    };
    (points.is_finite() && points > 0.0).then(|| points.min(MAX_POINTS))
}

/// Scales a size down to fit in `max_w` x `max_h`, with the same aspect
/// ratio. A size that fits stays the same. The result is always finite and
/// at least [`MIN_POINTS`] on each side: a side that is not a positive
/// number counts as [`MIN_POINTS`], and a limit that is not a positive
/// number counts as [`MAX_POINTS`].
pub(crate) fn fit((w, h): (f64, f64), max_w: f64, max_h: f64) -> (f64, f64) {
    let positive = |value: f64| value.is_finite() && value > 0.0;
    let side = |value: f64| if positive(value) { value } else { MIN_POINTS };
    let limit = |value: f64| {
        if positive(value) {
            value.min(MAX_POINTS)
        } else {
            MAX_POINTS
        }
    };
    let (w, h) = (side(w), side(h));
    let scale = (limit(max_w) / w).min(limit(max_h) / h).min(1.0);
    ((w * scale).max(MIN_POINTS), (h * scale).max(MIN_POINTS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_size_attributes() {
        let attr = |pairs: &[(&str, &str)]| {
            Attr::new(
                "",
                vec![],
                pairs
                    .iter()
                    .map(|(key, value)| ((*key).into(), (*value).into()))
                    .collect(),
            )
        };
        let natural = (200.0, 100.0);
        let content = (400.0, 600.0);
        assert_eq!(requested_size(&attr(&[]), natural, content), (200.0, 100.0));
        assert_eq!(
            requested_size(&attr(&[("width", "1in")]), natural, content),
            (72.0, 36.0)
        );
        assert_eq!(
            requested_size(&attr(&[("height", "50%")]), natural, content),
            (600.0, 300.0)
        );
        assert_eq!(
            requested_size(
                &attr(&[("width", "100"), ("height", "2cm")]),
                natural,
                content
            ),
            (75.0, 72.0 / 2.54 * 2.0)
        );
        assert_eq!(
            requested_size(&attr(&[("width", "huge")]), natural, content),
            natural
        );
        assert_eq!(fit((800.0, 400.0), 400.0, 1000.0), (400.0, 200.0));
        assert_eq!(fit((100.0, 50.0), 400.0, 1000.0), (100.0, 50.0));
    }

    #[test]
    fn extreme_sizes_stay_finite_and_bounded() {
        let attr = |key: &str, value: &str| Attr::new("", vec![], vec![(key.into(), value.into())]);
        let natural = (10.0, 20.0);
        let content = (468.0, 648.0);
        for (key, value) in [
            ("width", "1e308"),
            ("height", "1e308"),
            ("width", "inf"),
            ("width", "-5"),
            ("height", "0"),
            ("width", "NaN"),
            ("width", "1e308%"),
        ] {
            let (w, h) = requested_size(&attr(key, value), natural, content);
            assert!(w.is_finite() && h.is_finite(), "{key}={value}: {w} x {h}");
            assert!((MIN_POINTS..=MAX_POINTS).contains(&w), "{key}={value}: {w}");
            assert!((MIN_POINTS..=MAX_POINTS).contains(&h), "{key}={value}: {h}");
        }
        // A huge width keeps the aspect ratio of the image.
        assert_eq!(
            requested_size(&attr("width", "1e308"), natural, content),
            (7200.0, 14_400.0)
        );
        for size in [
            (f64::INFINITY, 10.0),
            (f64::NAN, f64::NAN),
            (0.0, 0.0),
            (-1.0, 5.0),
            (1e308, 1e308),
        ] {
            let (w, h) = fit(size, 468.0, 648.0);
            assert!(w.is_finite() && h.is_finite() && w >= MIN_POINTS && h >= MIN_POINTS);
            assert!(w <= 468.0 && h <= 648.0, "{size:?}: {w} x {h}");
        }
        let (w, h) = fit((100.0, 50.0), f64::NAN, 0.0);
        assert_eq!((w, h), (100.0, 50.0));
    }
}
