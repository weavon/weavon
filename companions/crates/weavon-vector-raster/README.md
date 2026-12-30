# weavon-vector-raster

Draw paths and positioned OpenType glyphs into a premultiplied sRGB RGBA8 canvas. Read its pixels or encode a straight RGBA8 PNG. The library uses Rust <!-- fact:msrv -->1.88<!-- /fact --> or newer, `no_std`, `alloc`, and the sibling `weavon-base` crate. It forbids unsafe code.

## Draw a page

```rust
use weavon_vector_raster::*;

fn render() -> Result<Vec<u8>> {
    let mut fuel = Fuel::new(32 << 20, 100_000_000, 48);
    let mut page = Canvas::new(320, 240, &mut fuel)?;
    let ring = circle(Point(160., 120.), 70.);
    let pen = Stroke { width: 6., dash: &[9., 6.], cap: Cap::Round, ..Stroke::default() };
    page.stroke(&ring, Affine::IDENTITY, pen, Color(17, 99, 148, 255).into(),
                Composite::default(), &mut fuel)?;
    page.png(&mut fuel)
}

assert!(render().unwrap().starts_with(b"\x89PNG"));
```

Pass one `Fuel` through the document. It charges allocation growth and work, including edge comparisons, curve subdivision, font parsing, compositing, and compression. Dropping a buffer does not refund its cost. A limit returns `Error::Budget`. Discard a partially drawn run if a later glyph fails. A failed group allocation or group exit leaves the current layer in place.

## Coordinates and coverage

The origin is the top left. A path uses `Command` values. Fill implicitly closes each contour. Stroke expands in path space before the affine transform, including dash phase, caps and joins. Width zero draws nothing. Angles are radians. An arc takes a center, radii, rotation, start angle and signed sweep. Use `a.then(b)` to apply `a` first.

The rasterizer splits rows at vertices, keeps the active edges in horizontal order and handles adjacent edges that swap. Each crossing changes the winding at those two edges. The rasterizer integrates the area on each side of the boundary. It carries the fractional byte across samples to avoid rounding bias. A row at half coverage can alternate between 128 and 127. Rendering a tile separately can change a byte by one.

The device tolerance for flattening curves is 0.004 px. The transform's Frobenius norm bounds magnification. For a Bézier stroke the test limits both the control hull's distance to the chord and the rotation of the offset normals. For a circular stroke the step size uses the radius plus half the width. Ellipses also account for the change in normal direction. The tolerance applies to geometry before byte rounding.

Strokes follow both offset boundaries. The pen uses endpoint tangents for caps and merges points within 1/4096 of the flattening tolerance, including at the closing seam. A move alone leaves no mark. A `MoveTo` followed by `Close` counts as a zero-length segment. Round caps draw a dot there unless the point falls in a dash gap. Square dashes follow the tangent. A directionless square stays upright. Round caps extend only past the endpoint.

`Mask::fill` and `Mask::stroke` return cropped coverage. Each row gives its device origin and coverage bytes. Reuse the mask with `Canvas::paint`.

## Paint and layers

- Supply straight channels to `Color`. `Color::cmyk` applies the complement of each ink times the complement of black. This conversion assumes unprofiled inks.
- Paint coordinates are device pixels. A path transform leaves the paint fixed. Gradient stops must be finite and in ascending order. Equal offsets form a hard transition. With `Spread::Pad`, samples before the first offset use its first color. At the offset the last coincident stop wins. Choose sRGB or linear light for premultiplied interpolation. Linear light charges three extra steps per pixel for conversion to sRGB.
- Linear, two-circle radial and conic gradients accept pad, repeat and reflect. A conic gradient covers one turn. A radial gradient picks the largest valid root with nonnegative radius.
- A `CoonsPatch` has twelve boundary points and four corner colors in PDF Type 6 order. `Paint::Mesh` draws the last matching patch. `Paint::Patch` extends the two parameters with a spread rule. Inversion uses up to twelve Newton steps at each of five starting points. A missing solution gives transparent black. Folded patches can have multiple solutions.
- `Composite` selects one of twelve Porter-Duff operators, a blend mode and opacity. The sixteen blend modes operate in sRGB. Coverage interpolates the complete operation against the previous pixel.
- `push_clip` intersects path geometry before quantization. `soft_mask` extracts alpha or luminosity from a second canvas. Pass the result to `push_mask` to scale source opacity. `pop_mask` removes the last clip or mask.
- `begin_group` creates a layer. Isolation starts it transparent. Knockout composites each object against the initial backdrop, including through nested knockout groups. `end_group` applies the parent's masks and group composite once.

While a group is open, `pixels` borrows the active layer and `into_pixels` consumes the canvas and returns only that layer. Neither method composites the group onto the page. Close every group before encoding. Otherwise `png` returns `Error::State`.

Groups store 8-bit channels. Rounding at each level can accumulate. Blend modes that divide or rescale channels, such as Color Dodge and Hue, can amplify a small rounding difference.

## Text

`Font::parse` borrows an SFNT byte slice. `outline` returns commands in design units, positive up. `Canvas::glyphs` accepts absolute baseline positions relative to `Text::origin` in points, positive down. Size and origin are in points at 72 points per inch. DPI controls the device scale.

TrueType outlines shift by the left side bearing in `hmtx` minus the glyph's `xMin`. A composite inherits this shift from the component marked `USE_MY_METRICS`. The shift applies once after assembly. If a metrics table is absent, the metric count is invalid, or the selected bearing is incomplete, the outline keeps its design coordinates. CFF outlines keep their own bearings.

For rotated or slanted text, pass the commands from `outline` to `fill` with an affine transform. `Text` and gradient paints have no matrix. A radial gradient uses circles in device space and cannot directly describe an ellipse.

For a shaped run, pass `run.iter().map(|g| (g.id, g.x, g.y, g.advance, g.y_advance))` to `Canvas::shaped`. It accumulates the pen and converts the shaper's upward offsets. Shaping and font selection stay with the caller.

## Scope and bounds

This crate consumes drawing commands. A document reader must resolve PDF, SVG or DrawingML syntax, resources and color profiles. Coverage is analytical for the flattened outline. Paint uses the pixel center. Each transparency group composites back as a raster image.

The font reader accepts unhinted TrueType and CFF1 outlines. It skips hint programs. It does not apply variable font deltas, font-specific CFF matrices, or legacy Type 2 composite end characters. Unsupported operators return an error. Collections and CFF2 faces return `Error::Font`, the same error as malformed font data. Supply the intended static face and transform as appropriate.

The maximum canvas has 67,108,864 pixels and no side over 65,536 pixels. Coordinate magnitudes and matrix entries must stay within one billion. Each path and each flattened contour has a limit of 1,048,576 commands or points. A single arc has at most one million segments. The depth limits are 32 for Bézier subdivision, 32 TrueType glyphs, 10 Type 2 subroutine calls and 64 transparency groups. Type 2 allows 48 operands. The caller's fuel can stop work sooner. Work grows with the number of active edges in each band and the number of crossings. A dense set of crossings can still exhaust the budget.
