//! Compares the table readers with `ttf-parser`, an independent parser, on
//! the fonts of the system and on the test fonts of the repository.
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

mod common;

use weavon_font::{
    Color, EmbeddingPermission, Face, Fill, FontLimits, GlyphId, MathCorner, MathStretch,
    MathTable, PaintOp, VariationSetting,
};

fn for_each_face(check: impl Fn(&str, &Face<'_>, &ttf_parser::Face<'_>) -> bool) -> usize {
    let mut checked = 0;
    for path in common::font_files() {
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        for index in 0..ttf_parser::fonts_in_collection(&data).unwrap_or(1) {
            let (Ok(ours), Ok(theirs)) = (
                Face::parse_index(&data, index as usize, &FontLimits::default()),
                ttf_parser::Face::parse(&data, index),
            ) else {
                continue;
            };
            let name = format!("{} face {index}", path.display());
            checked += usize::from(check(&name, &ours, &theirs));
        }
    }
    checked
}

#[test]
fn embedding_rights_match_the_other_parser() {
    let checked = for_each_face(|name, ours, theirs| {
        let rights = ours.embedding_rights();
        let permission = match theirs.permissions() {
            Some(ttf_parser::Permissions::Installable) => EmbeddingPermission::Installable,
            Some(ttf_parser::Permissions::Restricted) => EmbeddingPermission::Restricted,
            Some(ttf_parser::Permissions::PreviewAndPrint) => EmbeddingPermission::PreviewAndPrint,
            Some(ttf_parser::Permissions::Editable) => EmbeddingPermission::Editable,
            // `ttf-parser` gives no permission when more than one bit is set.
            None => return false,
        };
        assert_eq!(rights.permission, permission, "{name}");
        true
    });
    println!("{checked} faces with one embedding permission");
    assert!(checked >= 4, "only {checked} faces");
}

fn check_math_constants(name: &str, ours: &MathTable<'_>, theirs: &ttf_parser::math::Table<'_>) {
    let (Some(o), Some(t)) = (ours.constants(), theirs.constants) else {
        assert!(ours.constants().is_none() && theirs.constants.is_none());
        return;
    };
    macro_rules! same {
        (plain: $($plain:ident)*; value: $($value:ident)*;) => {
            $(assert_eq!(o.$plain, t.$plain(), "{name} {}", stringify!($plain));)*
            $(assert_eq!(o.$value, t.$value().value, "{name} {}", stringify!($value));)*
        };
    }
    same! {
        plain:
            script_percent_scale_down
            script_script_percent_scale_down
            delimited_sub_formula_min_height
            display_operator_min_height
            radical_degree_bottom_raise_percent;
        value:
            math_leading
            axis_height
            accent_base_height
            flattened_accent_base_height
            subscript_shift_down
            subscript_top_max
            subscript_baseline_drop_min
            superscript_shift_up
            superscript_shift_up_cramped
            superscript_bottom_min
            superscript_baseline_drop_max
            sub_superscript_gap_min
            superscript_bottom_max_with_subscript
            space_after_script
            upper_limit_gap_min
            upper_limit_baseline_rise_min
            lower_limit_gap_min
            lower_limit_baseline_drop_min
            stack_top_shift_up
            stack_top_display_style_shift_up
            stack_bottom_shift_down
            stack_bottom_display_style_shift_down
            stack_gap_min
            stack_display_style_gap_min
            stretch_stack_top_shift_up
            stretch_stack_bottom_shift_down
            stretch_stack_gap_above_min
            stretch_stack_gap_below_min
            fraction_numerator_shift_up
            fraction_numerator_display_style_shift_up
            fraction_denominator_shift_down
            fraction_denominator_display_style_shift_down
            fraction_numerator_gap_min
            fraction_num_display_style_gap_min
            fraction_rule_thickness
            fraction_denominator_gap_min
            fraction_denom_display_style_gap_min
            skewed_fraction_horizontal_gap
            skewed_fraction_vertical_gap
            overbar_vertical_gap
            overbar_rule_thickness
            overbar_extra_ascender
            underbar_vertical_gap
            underbar_rule_thickness
            underbar_extra_descender
            radical_vertical_gap
            radical_display_style_vertical_gap
            radical_rule_thickness
            radical_extra_ascender
            radical_kern_before_degree
            radical_kern_after_degree;
    }
}

fn check_math_glyph(
    name: &str,
    g: u16,
    ours: &MathTable<'_>,
    theirs: &ttf_parser::math::Table<'_>,
) {
    let glyph = GlyphId(g);
    let other = ttf_parser::GlyphId(g);
    let info = theirs.glyph_info;
    assert_eq!(
        ours.italics_correction(glyph),
        info.and_then(|i| i.italic_corrections?.get(other))
            .map(|v| v.value),
        "{name} glyph {g} italics correction"
    );
    assert_eq!(
        ours.top_accent_attachment(glyph),
        info.and_then(|i| i.top_accent_attachments?.get(other))
            .map(|v| v.value),
        "{name} glyph {g} top accent"
    );
    assert_eq!(
        ours.is_extended_shape(glyph),
        info.and_then(|i| i.extended_shapes)
            .is_some_and(|c| c.get(other).is_some()),
        "{name} glyph {g} extended shape"
    );
    let kerns = || info?.kern_infos?.get(other);
    for (corner, kern) in [
        (MathCorner::TopRight, kerns().and_then(|k| k.top_right)),
        (MathCorner::TopLeft, kerns().and_then(|k| k.top_left)),
        (
            MathCorner::BottomRight,
            kerns().and_then(|k| k.bottom_right),
        ),
        (MathCorner::BottomLeft, kerns().and_then(|k| k.bottom_left)),
    ] {
        let mine = ours.kern(glyph, corner);
        assert_eq!(
            mine.is_some(),
            kern.is_some(),
            "{name} glyph {g} {corner:?}"
        );
        let (Some(mine), Some(kern)) = (mine, kern) else {
            continue;
        };
        for i in 0..kern.count() {
            let height = i32::from(kern.height(i).expect("height").value);
            let below = kern.kern(i).expect("kern").value;
            let above = kern.kern(i + 1).expect("kern").value;
            assert_eq!(
                mine.value_at(height - 1),
                below,
                "{name} glyph {g} {corner:?}"
            );
            assert_eq!(mine.value_at(height), above, "{name} glyph {g} {corner:?}");
        }
    }
    for (stretch, constructions) in [
        (
            MathStretch::Vertical,
            theirs.variants.map(|v| v.vertical_constructions),
        ),
        (
            MathStretch::Horizontal,
            theirs.variants.map(|v| v.horizontal_constructions),
        ),
    ] {
        let mine = ours.construction(glyph, stretch);
        let other = constructions.and_then(|c| c.get(other));
        let mine = mine.map(|c| {
            let variants: Vec<_> = c.variants().map(|v| (v.glyph.0, v.advance)).collect();
            let assembly = c.assembly().map(|a| {
                let parts: Vec<_> = a
                    .parts()
                    .map(|p| {
                        (
                            p.glyph.0,
                            p.start_connector,
                            p.end_connector,
                            p.full_advance,
                            p.is_extender,
                        )
                    })
                    .collect();
                (a.italics_correction(), parts)
            });
            (variants, assembly)
        });
        let other = other.map(|c| {
            let variants: Vec<_> = c
                .variants
                .into_iter()
                .map(|v| (v.variant_glyph.0, v.advance_measurement))
                .collect();
            let assembly = c.assembly.map(|a| {
                let parts: Vec<_> = a
                    .parts
                    .into_iter()
                    .map(|p| {
                        (
                            p.glyph_id.0,
                            p.start_connector_length,
                            p.end_connector_length,
                            p.full_advance,
                            p.part_flags.extender(),
                        )
                    })
                    .collect();
                (a.italics_correction.value, parts)
            });
            (variants, assembly)
        });
        assert_eq!(mine, other, "{name} glyph {g} {stretch:?}");
    }
}

#[test]
fn math_table_matches_the_other_parser() {
    let checked = for_each_face(|name, ours, theirs| {
        let math = ours.math().expect("MATH");
        assert_eq!(math.is_some(), theirs.tables().math.is_some(), "{name}");
        let (Some(math), Some(other)) = (math, theirs.tables().math) else {
            return false;
        };
        check_math_constants(name, &math, &other);
        assert_eq!(
            math.min_connector_overlap(),
            other.variants.map_or(0, |v| v.min_connector_overlap),
            "{name}"
        );
        for g in 0..ours.num_glyphs() {
            check_math_glyph(name, g, &math, &other);
        }
        true
    });
    if cfg!(target_os = "macos") {
        assert!(checked >= 1, "macOS has STIX Two Math");
    }
    println!("{checked} faces with a MATH table");
}

#[test]
fn variations_match_the_other_parser() {
    let checked = for_each_face(|name, ours, theirs| {
        let variations = ours.variations().expect("variations");
        assert_eq!(variations.is_some(), theirs.is_variable(), "{name}");
        let Some(variations) = variations else {
            return false;
        };
        // `ttf-parser` 0.25.1 does not read the hidden flag from bit 0, so the
        // comparison leaves the flag out.
        let mine: Vec<_> = variations
            .axes()
            .map(|a| {
                let range = [a.min, a.default, a.max].map(|v| v as f32);
                (a.tag, range, a.name_id)
            })
            .collect();
        let other: Vec<_> = theirs
            .variation_axes()
            .into_iter()
            .map(|a| {
                let range = [a.min_value, a.def_value, a.max_value];
                (a.tag.to_bytes(), range, a.name_id)
            })
            .collect();
        assert_eq!(mine, other, "{name}");
        for axis in variations.axes() {
            for step in 0..=20 {
                let share = f64::from(step) / 20.0;
                let value = (axis.min + (axis.max - axis.min) * share).round();
                let mut moved = theirs.clone();
                moved.set_variation(ttf_parser::Tag::from_bytes(&axis.tag), value as f32);
                let position = variations.normalize(&[VariationSetting {
                    tag: axis.tag,
                    value,
                }]);
                let other = moved.variation_coordinates();
                assert_eq!(position.len(), other.len(), "{name}");
                // `ttf-parser` drops the fraction of the position before it
                // applies `avar`. This crate rounds as the specification
                // tells, so the last digits can differ.
                for (mine, other) in position.iter().zip(other) {
                    assert!(
                        mine.0.abs_diff(other.get()) <= 3,
                        "{name} axis {:?} at {value}: {} and {}",
                        axis.tag,
                        mine.0,
                        other.get()
                    );
                }
            }
        }
        true
    });
    println!("{checked} variable faces");
    assert!(checked >= 1, "the repository has a variable font");
}

const FOREGROUND: [u8; 4] = [1, 2, 3, 255];

/// The two parsers split a transformation around a center in different ways,
/// and the products are the same.
struct Steps {
    list: Vec<(String, [f32; 6])>,
    transforms: Vec<[f32; 6]>,
}

impl Steps {
    fn new() -> Self {
        Self {
            list: Vec::new(),
            transforms: vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]],
        }
    }

    fn push(&mut self, text: String) {
        self.list.push((text, *self.transforms.last().unwrap()));
    }

    fn push_transform(&mut self, [xx, yx, xy, yy, dx, dy]: [f32; 6]) {
        let m = *self.transforms.last().unwrap();
        self.transforms.push([
            m[0] * xx + m[2] * yx,
            m[1] * xx + m[3] * yx,
            m[0] * xy + m[2] * yy,
            m[1] * xy + m[3] * yy,
            m[0] * dx + m[2] * dy + m[4],
            m[1] * dx + m[3] * dy + m[5],
        ]);
    }

    fn assert_same(&self, other: &Self, name: &str) {
        for ((mine, m), (theirs, t)) in self.list.iter().zip(&other.list) {
            assert_eq!(mine, theirs, "{name}");
            let near = m.iter().zip(t).all(|(a, b)| (a - b).abs() < 0.02);
            assert!(near, "{name}: {mine} with {m:?} and {t:?}");
        }
        assert_eq!(self.list.len(), other.list.len(), "{name}");
    }
}

/// For version 0, `ttf-parser` gives an outline and its color without a clip.
struct StepRecorder {
    steps: Steps,
    outline: Option<u16>,
    palette: u16,
}

fn color_text(c: [u8; 4]) -> String {
    format!("{:02x}{:02x}{:02x}/{}", c[0], c[1], c[2], c[3])
}

fn stops_text(stops: impl Iterator<Item = (f32, [u8; 4])>) -> String {
    let stops: Vec<_> = stops
        .map(|(offset, color)| format!("{offset:.4}:{}", color_text(color)))
        .collect();
    stops.join(" ")
}

impl<'a> ttf_parser::colr::Painter<'a> for StepRecorder {
    fn outline_glyph(&mut self, glyph: ttf_parser::GlyphId) {
        self.outline = Some(glyph.0);
    }
    fn paint(&mut self, paint: ttf_parser::colr::Paint<'a>) {
        use ttf_parser::colr::{GradientStopsIter, Paint};
        let bytes = |c: ttf_parser::RgbaColor| [c.red, c.green, c.blue, c.alpha];
        let stops = |iter: GradientStopsIter<'_, '_>| {
            stops_text(iter.map(|s| (s.stop_offset, bytes(s.color))))
        };
        let version_0 = self.outline.is_some();
        if version_0 {
            ttf_parser::colr::Painter::push_clip(self);
        }
        self.steps.push(match paint {
            Paint::Solid(color) => format!("solid {}", color_text(bytes(color))),
            Paint::LinearGradient(g) => {
                let (nx, ny) = (g.y0 - g.y2, g.x2 - g.x0);
                let along = (g.x1 - g.x0) * nx + (g.y1 - g.y0) * ny;
                if along == 0.0 {
                    // `COLR` tells a renderer not to paint this gradient.
                    return;
                }
                let share = along / (nx * nx + ny * ny);
                format!(
                    "linear {:.0},{:.0} {:.0},{:.0} {:?} {}",
                    g.x0,
                    g.y0,
                    g.x0 + share * nx,
                    g.y0 + share * ny,
                    g.extend,
                    stops(g.stops(self.palette, &[]))
                )
            }
            // `COLR` tells a renderer not to paint this gradient.
            Paint::RadialGradient(g) if g.r0 == 0.0 && g.r1 == 0.0 => return,
            Paint::RadialGradient(g) => format!(
                "radial {},{},{} {},{},{} {:?} {}",
                g.x0,
                g.y0,
                g.r0,
                g.x1,
                g.y1,
                g.r1,
                g.extend,
                stops(g.stops(self.palette, &[]))
            ),
            Paint::SweepGradient(g) => format!(
                "sweep {},{} {:.2} {:.2} {:?} {}",
                g.center_x,
                g.center_y,
                (g.start_angle + 1.0) * 180.0,
                (g.end_angle + 1.0) * 180.0,
                g.extend,
                stops(g.stops(self.palette, &[]))
            ),
        });
        if version_0 {
            self.steps.push("pop clip".into());
        }
    }
    fn push_clip(&mut self) {
        let glyph = self.outline.take().expect("an outline before a clip");
        self.steps.push(format!("clip glyph {glyph}"));
    }
    fn push_clip_box(&mut self, b: ttf_parser::colr::ClipBox) {
        self.steps.push(format!(
            "clip box {} {} {} {}",
            b.x_min, b.y_min, b.x_max, b.y_max
        ));
    }
    fn pop_clip(&mut self) {
        self.steps.push("pop clip".into());
    }
    fn push_layer(&mut self, mode: ttf_parser::colr::CompositeMode) {
        self.steps.push(format!("layer {mode:?}"));
    }
    fn pop_layer(&mut self) {
        self.steps.push("pop layer".into());
    }
    fn push_transform(&mut self, t: ttf_parser::Transform) {
        self.steps.push_transform([t.a, t.b, t.c, t.d, t.e, t.f]);
    }
    fn pop_transform(&mut self) {
        self.steps.transforms.pop();
    }
}

fn our_steps(ops: &[PaintOp]) -> Steps {
    // `ttf-parser` keeps 8 bits of the alpha value and drops the fraction.
    let bytes = |c: Color| [c.red, c.green, c.blue, (c.alpha * 255.0) as u8];
    let line_text = |line: &weavon_font::ColorLine| {
        let stops = stops_text(line.stops.iter().map(|s| (s.offset, bytes(s.color))));
        format!("{:?} {stops}", line.extend)
    };
    let mut steps = Steps::new();
    for op in ops {
        let text = match op {
            PaintOp::PushTransform(t) => {
                steps.push_transform([t.xx, t.yx, t.xy, t.yy, t.dx, t.dy]);
                continue;
            }
            PaintOp::PopTransform => {
                steps.transforms.pop();
                continue;
            }
            PaintOp::PushClipGlyph(g) => format!("clip glyph {}", g.0),
            PaintOp::PushClipBox(b) => {
                format!("clip box {} {} {} {}", b.x_min, b.y_min, b.x_max, b.y_max)
            }
            PaintOp::PopClip => "pop clip".into(),
            PaintOp::PushLayer(mode) => format!("layer {mode:?}"),
            PaintOp::PopLayer => "pop layer".into(),
            PaintOp::Fill(Fill::Solid(color)) => format!("solid {}", color_text(bytes(*color))),
            PaintOp::Fill(Fill::Linear { start, end, line }) => format!(
                "linear {:.0},{:.0} {:.0},{:.0} {}",
                start.x,
                start.y,
                end.x,
                end.y,
                line_text(line)
            ),
            PaintOp::Fill(Fill::Radial {
                start,
                start_radius,
                end,
                end_radius,
                line,
            }) => format!(
                "radial {},{},{start_radius} {},{},{end_radius} {}",
                start.x,
                start.y,
                end.x,
                end.y,
                line_text(line)
            ),
            PaintOp::Fill(Fill::Sweep {
                center,
                start_angle,
                end_angle,
                line,
            }) => format!(
                "sweep {},{} {start_angle:.2} {end_angle:.2} {}",
                center.x,
                center.y,
                line_text(line)
            ),
        };
        steps.push(text);
    }
    steps
}

#[test]
fn color_glyphs_match_the_other_parser() {
    let [red, green, blue, _] = FOREGROUND;
    let foreground = Color {
        red,
        green,
        blue,
        alpha: 1.0,
    };
    let checked = for_each_face(|name, ours, theirs| {
        if theirs.tables().colr.is_none() {
            return false;
        }
        let mut glyphs = 0;
        for g in 0..ours.num_glyphs() {
            let mine = ours.color_glyph(GlyphId(g), 0, foreground).expect("COLR");
            let mut other = StepRecorder {
                steps: Steps::new(),
                outline: None,
                palette: 0,
            };
            let painted = theirs.paint_color_glyph(
                ttf_parser::GlyphId(g),
                0,
                ttf_parser::RgbaColor::new(red, green, blue, 255),
                &mut other,
            );
            assert_eq!(mine.is_some(), painted.is_some(), "{name} glyph {g}");
            let Some(mine) = mine else { continue };
            assert!(mine.complete, "{name} glyph {g}");
            our_steps(&mine.ops).assert_same(&other.steps, &format!("{name} glyph {g}"));
            glyphs += 1;
        }
        if glyphs > 0 {
            println!("{name}: {glyphs} color glyphs");
        }
        glyphs > 0
    });
    println!("{checked} faces with color layers");
}

fn be16(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn sfnt(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let count = u16::try_from(tables.len()).expect("table count");
    let mut directory = be16(&[1, 0, count, 0, 0, 0]);
    let mut body = Vec::new();
    for (tag, table) in tables {
        let offset = 12 + 16 * tables.len() + body.len();
        directory.extend(*tag);
        directory.extend([0; 4]);
        for number in [offset, table.len()] {
            directory.extend(u32::try_from(number).expect("u32").to_be_bytes());
        }
        body.extend(table);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    [directory, body].concat()
}

const F2DOT14_ONE: u16 = 1 << 14;

fn font_with_each_alpha() -> Vec<u8> {
    let mut colr = be16(&[1, 0, 0, 0, 0, 0, 0, 0, 34, 0, 0, 0, 0, 0, 0, 0, 0]);
    colr.extend(be16(&[0, 1, 0, 0, 10]));
    colr.extend([10, 0, 0, 6, 0, 0]);
    colr.extend([4, 0, 0, 16]);
    colr.extend(be16(&[0, 0, 100, 0, 0, 100]));
    colr.push(0);
    colr.extend(be16(&[F2DOT14_ONE + 1]));
    colr.extend((0..=F2DOT14_ONE).flat_map(|alpha| be16(&[alpha, 0, alpha])));

    let mut cpal = be16(&[0, 1, 256, 256, 0, 12 + 2 * 256]);
    cpal.extend(be16(&(0..256).collect::<Vec<_>>()));
    cpal.extend((0..=255).flat_map(|alpha| [0, 0, 0, alpha]));

    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[18..20].copy_from_slice(&1000_u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[..4].copy_from_slice(&[0, 1, 0, 0]);
    hhea[35] = 1;
    sfnt(&[
        (b"COLR", colr),
        (b"CPAL", cpal),
        (b"glyf", vec![0; 4]),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", vec![0; 4]),
        (b"loca", vec![0; 4]),
        (b"maxp", vec![0, 0, 0x50, 0, 0, 1]),
    ])
}

#[test]
fn each_alpha_value_matches_the_other_parser() {
    let data = font_with_each_alpha();
    let ours = Face::parse(&data, &FontLimits::default()).expect("our face");
    let theirs = ttf_parser::Face::parse(&data, 0).expect("other face");
    let mut pairs = 0;
    for palette in 0..256 {
        let mine = ours.color_glyph(GlyphId(0), palette, Color::BLACK);
        let mine = our_steps(&mine.expect("COLR").expect("color glyph").ops);
        let mut other = StepRecorder {
            steps: Steps::new(),
            outline: None,
            palette,
        };
        let black = ttf_parser::RgbaColor::new(0, 0, 0, 255);
        theirs
            .paint_color_glyph(ttf_parser::GlyphId(0), palette, black, &mut other)
            .expect("other color glyph");
        let words = |steps: &Steps| -> Vec<String> {
            let words = steps.list.iter().flat_map(|(text, _)| text.split(' '));
            words.map(str::to_owned).collect()
        };
        let (mine, other) = (words(&mine), words(&other.steps));
        assert_eq!(mine.len(), other.len(), "palette {palette}");
        for (mine, other) in mine.iter().zip(&other) {
            assert_eq!(mine, other, "palette {palette}");
            pairs += usize::from(mine.contains('/'));
        }
    }
    assert_eq!(pairs, 256 * (usize::from(F2DOT14_ONE) + 1));
}

#[test]
fn glyph_images_match_the_other_parser() {
    let checked = for_each_face(|name, ours, theirs| {
        let tables = theirs.tables();
        if tables.sbix.is_none() && tables.cbdt.is_none() {
            return false;
        }
        let units = f32::from(ours.units_per_em());
        let (mut same, mut mirrored) = (0, 0);
        for g in 0..ours.num_glyphs() {
            for size in [1, 40, 109, 160, u16::MAX] {
                let mine = ours.glyph_bitmap(GlyphId(g), size);
                let other = theirs.glyph_raster_image(ttf_parser::GlyphId(g), size);
                let Some(mine) = mine else {
                    assert!(other.is_none(), "{name} glyph {g} size {size}");
                    continue;
                };
                // `ttf-parser` does not know the mirrored copies of Apple.
                if mine.placement.xx < 0.0 {
                    assert!(other.is_none(), "{name} glyph {g} size {size}");
                    mirrored += 1;
                    continue;
                }
                // `ttf-parser` looks in one strike only.
                let other = other.or_else(|| {
                    theirs.glyph_raster_image(ttf_parser::GlyphId(g), mine.pixels_per_em)
                });
                let other = other.unwrap_or_else(|| panic!("{name} glyph {g} size {size}"));
                assert_eq!(mine.pixels_per_em, other.pixels_per_em, "{name} glyph {g}");
                assert_eq!(mine.png, other.data, "{name} glyph {g} size {size}");
                assert_eq!(
                    (mine.width, mine.height),
                    (u32::from(other.width), u32::from(other.height))
                );
                // `ttf-parser` gives the position without the outline corner.
                let corner = match tables.sbix {
                    Some(_) => ours.bbox(GlyphId(g)).unwrap_or_default(),
                    None => weavon_font::Rect::default(),
                };
                let scale = units / f32::from(other.pixels_per_em);
                let x = f32::from(corner.x_min) + f32::from(other.x) * scale;
                let y = f32::from(corner.y_min) + f32::from(other.y) * scale;
                assert!(
                    (mine.placement.dx - x).abs() < 0.01 && (mine.placement.dy - y).abs() < 0.01,
                    "{name} glyph {g} size {size}: {mine:?} and {x}, {y}",
                    mine = mine.placement
                );
                same += 1;
            }
        }
        println!("{name}: {same} equal images, {mirrored} mirrored images");
        true
    });
    if cfg!(target_os = "macos") {
        assert!(checked >= 1, "macOS has Apple Color Emoji");
    }
}
