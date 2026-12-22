//! QR, Code 128, EAN-13 and UPC-A symbols as vector scenes.
//!
//! [`Barcode::scene`] gives a [`Scene`] that [`emit_pdf`](crate::emit_pdf)
//! writes as PDF paths and [`render`](crate::render) draws as pixels.
//! [`Barcode::svg`] gives an SVG document.

mod linear;
mod qr;

use std::fmt::Write as _;

#[cfg(test)]
pub(crate) use linear::CODE128_WIDTHS;
pub use linear::{code128, ean13, upc_a};
pub use qr::{QrLevel, qr};

use crate::svg_path::rect_path;
use crate::{Color, Fill, FillRule, Item, Paint, PathSeg, Scene, Transform};

/// The dark areas of one symbol, with the quiet zone that a scanner needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Barcode {
    width: u32,
    height: u32,
    dark: Vec<[u32; 4]>,
}

impl Barcode {
    /// The width in modules, with the quiet zone on both sides.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The height in modules, with the quiet zone of a QR symbol.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Returns whether the module in column `x` of row `y` is dark.
    pub fn is_dark(&self, x: u32, y: u32) -> bool {
        self.dark
            .iter()
            .any(|[left, top, w, h]| (*left..left + w).contains(&x) && (*top..top + h).contains(&y))
    }

    /// Draws the symbol in black on white. Each module is `module` units wide.
    pub fn scene(&self, module: f64) -> Scene {
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let dark = self.dark.iter().flat_map(|rect| {
            let [x, y, w, h] = rect.map(f64::from);
            rect_path(x, y, w, h, 0.0, 0.0)
        });
        let paper = rect_path(0.0, 0.0, width, height, 0.0, 0.0);
        let item = |segs: Vec<PathSeg>, color| Item::Path {
            segs,
            fill: Some(Fill {
                paint: Paint::Solid(color),
                opacity: 1.0,
                rule: FillRule::NonZero,
            }),
            stroke: None,
            transform: Transform::scale(module, module),
            clip: None,
            opacity: 1.0,
        };
        Scene {
            width: width * module,
            height: height * module,
            view_box: None,
            baseline: None,
            items: vec![
                item(paper, Color::WHITE),
                item(dark.collect(), Color::BLACK),
            ],
        }
    }

    /// Returns an SVG document. Each module is `module` units wide.
    pub fn svg(&self, module: f64) -> String {
        let (w, h) = (self.width, self.height);
        let mut out = String::new();
        let _ = write!(
            out,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {w} {h}\" shape-rendering=\"crispEdges\"><path fill=\"#fff\" d=\"M0 0h{w}v{h}H0z\"/><path d=\"",
            f64::from(w) * module,
            f64::from(h) * module,
        );
        for [x, y, w, h] in &self.dark {
            let _ = write!(out, "M{x} {y}h{w}v{h}h-{w}z");
        }
        out.push_str("\"/></svg>");
        out
    }
}
