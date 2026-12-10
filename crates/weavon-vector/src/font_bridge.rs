//! Bridge adapting [`weavon_font`] TrueType fonts to [`crate::GlyphOutliner`].
//!
//! Converts TrueType glyph contours emitted through [`weavon_font::PathSink`]
//! into [`PathSeg`] vectors scaled to `item.font_size / units_per_em`, flipped
//! from TrueType's Y-up coordinate system to SVG's Y-down coordinate system,
//! advanced by glyph width and kerning, and aligned according to
//! [`TextAnchor`].

use weavon_font::{Face, FontStack, GlyphId, OutlineFormat, PathSink, reorder_bidi, shape};

use crate::raster::GlyphOutliner;
use crate::scene::{PathSeg, TextAnchor, TextItem, Transform};

/// Faux-italic horizontal shear factor applied when `item.italic` is set on a
/// non-italic font face (`tan(12°)`).
const FAUX_ITALIC_SHEAR: f64 = 0.2125;

#[derive(Clone, Debug)]
enum FontSource<'a> {
    Stack(&'a FontStack),
    Face(Box<Face<'a>>),
}

/// Adapts a [`weavon_font::FontStack`] or [`weavon_font::Face`] to
/// [`GlyphOutliner`] for TrueType SVG `<text>` rasterization.
#[derive(Clone, Debug)]
pub struct FontOutliner<'a> {
    source: FontSource<'a>,
}

impl<'a> FontOutliner<'a> {
    /// Creates an outliner backed by a fallback [`FontStack`].
    #[must_use]
    pub const fn new(stack: &'a FontStack) -> Self {
        Self {
            source: FontSource::Stack(stack),
        }
    }

    /// Creates an outliner backed by a fallback [`FontStack`].
    #[must_use]
    pub const fn from_stack(stack: &'a FontStack) -> Self {
        Self::new(stack)
    }

    /// Creates an outliner backed by a single parsed [`Face`].
    #[must_use]
    pub fn from_face(face: Face<'a>) -> Self {
        Self {
            source: FontSource::Face(Box::new(face)),
        }
    }

    /// Outlines `item` into `sink` with `item.transform` already applied to
    /// every emitted path coordinate.
    ///
    /// Returns `true` if the outliner handled `item`, or `false` if no usable
    /// TrueType face could outline the glyphs.
    pub fn outline_transformed(&self, item: &TextItem, sink: &mut Vec<PathSeg>) -> bool {
        self.outline_impl(item, Some(item.transform), sink)
    }

    fn outline_impl(
        &self,
        item: &TextItem,
        transform: Option<Transform>,
        sink: &mut Vec<PathSeg>,
    ) -> bool {
        if item.text.is_empty() {
            return true;
        }
        let size = if item.font_size.is_finite() && item.font_size > 0.0 {
            item.font_size
        } else {
            16.0
        };
        let Some(placed) = self.place_glyphs(&item.text, size) else {
            return false;
        };
        let total_advance: f64 = placed.iter().map(|g| g.advance).sum();
        let start_x = match item.anchor {
            TextAnchor::Start => item.x,
            TextAnchor::Middle => item.x - total_advance * 0.5,
            TextAnchor::End => item.x - total_advance,
        };

        let mut local_segs = Vec::new();
        let mut pen_x = start_x;
        for glyph in &placed {
            let shear_x = if item.italic && glyph.face.metrics().italic_angle.abs() < 0.01 {
                FAUX_ITALIC_SHEAR
            } else {
                0.0
            };
            let mut adapter = PathSegSink {
                pen_x,
                baseline_y: item.y,
                scale: glyph.scale,
                shear_x,
                transform,
                out: &mut local_segs,
            };
            if glyph.face.outline(glyph.id, &mut adapter).is_err() {
                return false;
            }
            pen_x += glyph.advance;
        }

        sink.extend(local_segs);
        true
    }

    fn place_glyphs(&self, text: &str, size: f64) -> Option<Vec<PlacedGlyph<'a>>> {
        match &self.source {
            FontSource::Stack(stack) => {
                if stack.faces.is_empty() {
                    return None;
                }
                let mut placed = Vec::new();
                for bidi_run in reorder_bidi(text, None) {
                    let Some(slice) = text.get(bidi_run.range.clone()) else {
                        continue;
                    };
                    let shaped = shape(slice, stack, bidi_run.direction);
                    for sg in shaped.glyphs {
                        let face = stack.faces.get(sg.face)?.face();
                        if face.outline_format() != OutlineFormat::TrueType {
                            return None;
                        }
                        let upem = f64::from(face.units_per_em().max(1));
                        let scale = size / upem;
                        let advance = (f64::from(sg.advance) + f64::from(sg.kern)) * scale;
                        placed.push(PlacedGlyph {
                            face,
                            id: sg.glyph,
                            scale,
                            advance,
                        });
                    }
                }
                Some(placed)
            }
            FontSource::Face(face) => {
                let face = **face;
                if face.outline_format() != OutlineFormat::TrueType {
                    return None;
                }
                let upem = f64::from(face.units_per_em().max(1));
                let scale = size / upem;
                let glyphs: Vec<GlyphId> = text
                    .chars()
                    .map(|ch| face.glyph(ch).unwrap_or(GlyphId(0)))
                    .collect();
                let mut placed = Vec::with_capacity(glyphs.len());
                for (index, &id) in glyphs.iter().enumerate() {
                    let kern = glyphs.get(index + 1).map_or(0, |&next| face.kern(id, next));
                    let advance = (f64::from(face.advance(id)) + f64::from(kern)) * scale;
                    placed.push(PlacedGlyph {
                        face,
                        id,
                        scale,
                        advance,
                    });
                }
                Some(placed)
            }
        }
    }
}

impl<'a> From<&'a FontStack> for FontOutliner<'a> {
    fn from(stack: &'a FontStack) -> Self {
        Self::new(stack)
    }
}

impl<'a> From<Face<'a>> for FontOutliner<'a> {
    fn from(face: Face<'a>) -> Self {
        Self::from_face(face)
    }
}

impl GlyphOutliner for FontOutliner<'_> {
    /// Emits TrueType glyph contours in `item`'s local coordinate space (before
    /// `item.transform`, which [`crate::render`] composes with the root scene
    /// transform).
    fn outline_text(&self, item: &TextItem, sink: &mut Vec<PathSeg>) -> bool {
        self.outline_impl(item, None, sink)
    }

    fn measure_text(&self, item: &TextItem) -> Option<f64> {
        if item.text.is_empty() {
            return Some(0.0);
        }
        let size = if item.font_size.is_finite() && item.font_size > 0.0 {
            item.font_size
        } else {
            16.0
        };
        let placed = self.place_glyphs(&item.text, size)?;
        Some(placed.iter().map(|g| g.advance).sum())
    }
}

struct PlacedGlyph<'a> {
    face: Face<'a>,
    id: GlyphId,
    scale: f64,
    advance: f64,
}

struct PathSegSink<'a> {
    pen_x: f64,
    baseline_y: f64,
    scale: f64,
    shear_x: f64,
    transform: Option<Transform>,
    out: &'a mut Vec<PathSeg>,
}

impl PathSegSink<'_> {
    fn map(&self, fx: f32, fy: f32) -> (f64, f64) {
        let sx = f64::from(fx) * self.scale;
        let sy = f64::from(fy) * self.scale;
        let lx = self.pen_x + sx + sy * self.shear_x;
        let ly = self.baseline_y - sy;
        match self.transform {
            Some(xform) => xform.apply(lx, ly),
            None => (lx, ly),
        }
    }
}

impl PathSink for PathSegSink<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.map(x, y);
        self.out.push(PathSeg::MoveTo(px, py));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (px, py) = self.map(x, y);
        self.out.push(PathSeg::LineTo(px, py));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (cx, cy) = self.map(x1, y1);
        let (px, py) = self.map(x, y);
        self.out.push(PathSeg::QuadTo(cx, cy, px, py));
    }

    fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1x, c1y) = self.map(x1, y1);
        let (c2x, c2y) = self.map(x2, y2);
        let (px, py) = self.map(x, y);
        self.out.push(PathSeg::CubicTo(c1x, c1y, c2x, c2y, px, py));
    }

    fn close(&mut self) {
        self.out.push(PathSeg::Close);
    }
}

#[cfg(test)]
mod tests {

    use std::sync::Arc;

    use weavon_font::{Face, FaceData, FontLimits, FontStack};

    use weavon_ast::sort::SortCold;

    use super::*;
    use crate::svg_path::path_bounds;
    use crate::{Color, Fill, SvgLimits, parse_svg, render, svg_to_png_with_outliner};

    fn u16s(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    fn simple_glyph(points: &[(i16, i16, bool)]) -> Vec<u8> {
        let xs: Vec<i16> = points.iter().map(|p| p.0).collect();
        let ys: Vec<i16> = points.iter().map(|p| p.1).collect();
        let mut out = Vec::new();
        out.extend(1i16.to_be_bytes());
        for v in [
            *xs.iter().min().unwrap_or(&0),
            *ys.iter().min().unwrap_or(&0),
            *xs.iter().max().unwrap_or(&0),
            *ys.iter().max().unwrap_or(&0),
        ] {
            out.extend(v.to_be_bytes());
        }
        let n = u16::try_from(points.len()).unwrap_or(1);
        out.extend(u16s(&[n - 1, 0]));
        for p in points {
            out.push(u8::from(p.2));
        }
        let mut prev = 0i16;
        for p in points {
            out.extend((p.0 - prev).to_be_bytes());
            prev = p.0;
        }
        prev = 0;
        for p in points {
            out.extend((p.1 - prev).to_be_bytes());
            prev = p.1;
        }
        out
    }

    fn build_sfnt(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
        tables.sort_cold_by_key(|(tag, _)| *tag);
        let n = u16::try_from(tables.len()).unwrap();
        let mut entry_sel = 0u16;
        let mut sr = 1u16;
        while sr * 2 <= n {
            sr *= 2;
            entry_sel += 1;
        }
        let search_range = sr * 16;
        let range_shift = n * 16 - search_range;

        let mut out = Vec::new();
        out.extend(0x0001_0000u32.to_be_bytes());
        out.extend(u16s(&[n, search_range, entry_sel, range_shift]));

        let mut offset = 12 + usize::from(n) * 16;
        for (tag, data) in &tables {
            let checksum = data.chunks(4).fold(0u32, |acc, chunk| {
                let mut b = [0u8; 4];
                b[..chunk.len()].copy_from_slice(chunk);
                acc.wrapping_add(u32::from_be_bytes(b))
            });
            out.extend(tag);
            out.extend(checksum.to_be_bytes());
            out.extend(u32::try_from(offset).unwrap().to_be_bytes());
            out.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
            offset += (data.len() + 3) & !3;
        }
        for (_, data) in &tables {
            out.extend(data);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        out
    }

    /// Builds a valid TrueType font with:
    /// - glyph 0: `.notdef` box
    /// - glyph 1 (`'A'`): diagonal triangle/wedge (produces antialiased edges)
    /// - glyph 2 (`'O'`): quadratic Bézier rounded diamond/circle (antialiased)
    /// - glyph 3 (`' '`): empty space glyph
    /// - `kern` table: pair `(1, 2)` has `-100` font units kerning
    fn synthetic_ttf() -> Vec<u8> {
        let glyphs = vec![
            simple_glyph(&[
                (0, 0, true),
                (0, 700, true),
                (500, 700, true),
                (500, 0, true),
            ]),
            simple_glyph(&[(50, 0, true), (300, 750, true), (550, 0, true)]),
            simple_glyph(&[
                (50, 50, false),
                (50, 650, false),
                (550, 650, false),
                (550, 50, false),
            ]),
            Vec::new(),
        ];
        let n = u16::try_from(glyphs.len()).unwrap();
        let mut glyf = Vec::new();
        let mut loca = Vec::new();
        for g in &glyphs {
            loca.extend(u32::try_from(glyf.len()).unwrap().to_be_bytes());
            glyf.extend(g);
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
        }
        loca.extend(u32::try_from(glyf.len()).unwrap().to_be_bytes());

        let mut head = vec![0u8; 54];
        head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        head[50..52].copy_from_slice(&1u16.to_be_bytes());

        let mut hhea = vec![0u8; 36];
        hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
        hhea[34..36].copy_from_slice(&n.to_be_bytes());

        let mut maxp = vec![0u8; 32];
        maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        maxp[4..6].copy_from_slice(&n.to_be_bytes());

        let mut hmtx = Vec::new();
        for adv in [600u16, 600, 600, 300] {
            hmtx.extend(u16s(&[adv, 0]));
        }

        // cmap format 12 subtable mapping ' ', 'A', 'O'.
        let mut sub12 = Vec::new();
        sub12.extend(u16s(&[12, 0]));
        let groups: &[(u32, u32, u32)] = &[(0x20, 0x20, 3), (0x41, 0x41, 1), (0x4F, 0x4F, 2)];
        let sub_len = 16u32 + u32::try_from(groups.len()).unwrap() * 12;
        sub12.extend(sub_len.to_be_bytes());
        sub12.extend(0u32.to_be_bytes());
        sub12.extend(u32::try_from(groups.len()).unwrap().to_be_bytes());
        for &(start, end, gid) in groups {
            sub12.extend(start.to_be_bytes());
            sub12.extend(end.to_be_bytes());
            sub12.extend(gid.to_be_bytes());
        }
        let mut cmap = u16s(&[0, 1, 3, 10]);
        cmap.extend(12u32.to_be_bytes());
        cmap.extend(sub12);

        // kern format 0 subtable: pair (1, 2) = -100.
        let mut kern = u16s(&[0, 1, 0, 20, 0x0001, 1, 6, 0, 0, 1, 2]);
        kern.extend((-100i16).to_be_bytes());

        build_sfnt(vec![
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"maxp", maxp),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"glyf", glyf),
            (*b"cmap", cmap),
            (*b"kern", kern),
        ])
    }

    #[test]
    fn rasterizes_svg_text_with_truetype_outliner_and_antialiasing() {
        let ttf = synthetic_ttf();
        let face_data = FaceData::new(ttf.clone(), &FontLimits::default()).expect("parse font");
        let mut stack = FontStack::new();
        stack.push(Arc::new(face_data));
        let outliner = FontOutliner::new(&stack);

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60" viewBox="0 0 120 60">
  <text x="10" y="45" font-size="36" fill="#112233">AO</text>
</svg>"##;

        let (scene, unsupported) = parse_svg(svg, &SvgLimits::default()).expect("parse svg");
        assert!(unsupported.is_empty());
        let img = render(&scene, 1.0, &SvgLimits::default(), Some(&outliner)).expect("render");
        assert_eq!((img.width, img.height), (120, 60));

        let mut opaque = 0usize;
        let mut antialiased = 0usize;
        for px in img.data.as_chunks::<4>().0 {
            if px[3] == 255 {
                opaque += 1;
            } else if px[3] > 0 {
                antialiased += 1;
            }
        }
        assert!(
            opaque > 150,
            "expected substantial filled TrueType pixels, got {opaque}"
        );
        assert!(
            antialiased > 20,
            "expected antialiased edge pixels on diagonal/curved TrueType contours, got {antialiased}"
        );

        // Also verify svg_to_png_with_outliner works with single-Face outliner.
        let face = Face::parse(&ttf, &FontLimits::default()).expect("face");
        let face_outliner = FontOutliner::from_face(face);
        let (png, w, h, _) =
            svg_to_png_with_outliner(svg, 2.0, &SvgLimits::default(), Some(&face_outliner))
                .expect("png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!((w, h), (240, 120));
    }

    #[test]
    fn honors_text_anchor_kerning_and_transform() {
        let ttf = synthetic_ttf();
        let face_data = FaceData::new(ttf, &FontLimits::default()).expect("parse font");
        let mut stack = FontStack::new();
        stack.push(Arc::new(face_data));
        let outliner = FontOutliner::new(&stack);

        // Single 'A' at font_size=100 (scale=0.1): advance=60, glyph x in [5, 55], y in [0, 75].
        let make_item =
            |text: &str, x: f64, y: f64, anchor: TextAnchor, transform: Transform| TextItem {
                text: text.to_owned(),
                x,
                y,
                font_family: "sans-serif".to_owned(),
                font_size: 100.0,
                bold: false,
                italic: false,
                anchor,
                fill: Some(Fill {
                    paint: crate::Paint::Solid(Color::BLACK),
                    ..Fill::default()
                }),
                stroke: None,
                transform,
                clip: None,
            };

        // Start anchor at x=20, y=100 -> x in [25, 75], y in [25, 100] (Y flipped!).
        let mut segs_start = Vec::new();
        assert!(outliner.outline_text(
            &make_item("A", 20.0, 100.0, TextAnchor::Start, Transform::identity()),
            &mut segs_start,
        ));
        let b_start = path_bounds(&segs_start).expect("bounds");
        assert!((b_start[0] - 25.0).abs() < 1e-6, "{b_start:?}");
        assert!((b_start[1] - 25.0).abs() < 1e-6, "{b_start:?}");
        assert!((b_start[2] - 75.0).abs() < 1e-6, "{b_start:?}");
        assert!((b_start[3] - 100.0).abs() < 1e-6, "{b_start:?}");

        // Middle anchor at x=50 shifts left by half advance (30) -> x in [25, 75].
        let mut segs_mid = Vec::new();
        assert!(outliner.outline_text(
            &make_item("A", 50.0, 100.0, TextAnchor::Middle, Transform::identity()),
            &mut segs_mid,
        ));
        let b_mid = path_bounds(&segs_mid).expect("bounds");
        assert!((b_mid[0] - 25.0).abs() < 1e-6, "{b_mid:?}");
        assert!((b_mid[2] - 75.0).abs() < 1e-6, "{b_mid:?}");

        // End anchor at x=80 shifts left by full advance (60) -> x in [25, 75].
        let mut segs_end = Vec::new();
        assert!(outliner.outline_text(
            &make_item("A", 80.0, 100.0, TextAnchor::End, Transform::identity()),
            &mut segs_end,
        ));
        let b_end = path_bounds(&segs_end).expect("bounds");
        assert!((b_end[0] - 25.0).abs() < 1e-6, "{b_end:?}");
        assert!((b_end[2] - 75.0).abs() < 1e-6, "{b_end:?}");

        // Kerning on "AO": advance(A)=600 + kern(A,O)=-100 -> pen_x for 'O' is 50 instead of 60.
        // 'O' off-curve control points are x in [50, 550] -> scaled [5, 55] -> at pen_x=50 -> [55, 105].
        let mut segs_kern = Vec::new();
        assert!(outliner.outline_text(
            &make_item("AO", 0.0, 100.0, TextAnchor::Start, Transform::identity()),
            &mut segs_kern,
        ));
        let b_kern = path_bounds(&segs_kern).expect("bounds");
        assert!(
            (b_kern[2] - 105.0).abs() < 1e-6,
            "expected kerned max_x=105.0, got {b_kern:?}"
        );

        // Transformed outline helper applies item.transform cleanly.
        let mut segs_xform = Vec::new();
        assert!(outliner.outline_transformed(
            &make_item(
                "A",
                0.0,
                100.0,
                TextAnchor::Start,
                Transform::translate(40.0, 10.0),
            ),
            &mut segs_xform,
        ));
        let b_xform = path_bounds(&segs_xform).expect("bounds");
        assert!((b_xform[0] - 45.0).abs() < 1e-6, "{b_xform:?}");
        assert!((b_xform[3] - 110.0).abs() < 1e-6, "{b_xform:?}");

        // SVG render applies item.transform once (no double-translation).
        let svg_xform = br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80">
  <text x="10" y="50" font-size="40" transform="translate(50, 0)" fill="#000000">A</text>
</svg>"##;
        let (scene, _) = parse_svg(svg_xform, &SvgLimits::default()).expect("parse");
        let img = render(&scene, 1.0, &SvgLimits::default(), Some(&outliner)).expect("render");
        // Triangle apex is at x = 10 + 50 + 0.3*40 = 72, base around y = 50 -> (72, 40) is inside!
        assert_eq!(img.pixel(72, 40), Some([0, 0, 0, 255]));
        // Untransformed position (22, 40) and double-transformed (122 -> off canvas) are blank.
        assert_eq!(img.pixel(22, 40), Some([0, 0, 0, 0]));

        // Empty stack returns false so rasterizer falls back to built-in stroke font.
        let empty = FontStack::new();
        let mut sink = Vec::new();
        assert!(!FontOutliner::new(&empty).outline_text(
            &make_item("A", 0.0, 50.0, TextAnchor::Start, Transform::identity()),
            &mut sink,
        ));
        assert!(sink.is_empty());
    }
}
