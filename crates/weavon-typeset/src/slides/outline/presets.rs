//! The outlines of the preset shapes (ECMA-376 part 1, 20.1.10.56).

use weavon_scene::{Adjust, PathFill, PrstGeom};

use super::{Outline, Part, Point, Step, arc, ellipse, polygon, rect};

pub(super) struct Preset<'a> {
    pub(super) shape: PrstGeom,
    pub(super) adjust: &'a [Adjust],
    pub(super) w: f64,
    pub(super) h: f64,
}

impl Preset<'_> {
    /// Returns the outline. A shape without an outline here is a rectangle.
    pub(super) fn outline(&self) -> Outline {
        self.corners()
            .or_else(|| self.polygons())
            .or_else(|| self.arrows())
            .or_else(|| self.solids())
            .or_else(|| self.symbols())
            .or_else(|| self.lines())
            .unwrap_or_else(|| Outline::closed(rect(self.w, self.h)))
    }

    fn adj(&self, index: usize, default: f64) -> f64 {
        self.adjust
            .get(index)
            .map_or(default, |adjust| adjust.value as f64 / 100_000.0)
    }

    fn part(&self, index: usize, default: f64, max: f64) -> f64 {
        self.adj(index, default).clamp(0.0, max)
    }

    fn short(&self) -> f64 {
        self.w.min(self.h)
    }

    fn corner(&self, index: usize) -> f64 {
        self.part(index, 0.166_67, 0.5) * self.short()
    }

    fn corners(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { w, h, .. } = self;
        let short = self.short();
        let (is_round, radii, inset) = match self.shape {
            P::RoundRect | P::FlowChartAlternateProcess => {
                let r = self.corner(0);
                (true, [r; 4], r * 0.29)
            }
            P::Round1Rect => (true, [0.0, self.corner(0), 0.0, 0.0], 0.0),
            P::Round2SameRect => {
                let c = self.corner(0);
                let b = self.part(1, 0.0, 0.5) * short;
                (true, [c, c, b, b], 0.0)
            }
            P::Round2DiagRect => {
                let c = self.corner(0);
                let o = self.part(1, 0.0, 0.5) * short;
                (true, [c, o, c, o], 0.0)
            }
            P::Snip1Rect => (false, [0.0, self.corner(0), 0.0, 0.0], 0.0),
            P::Snip2SameRect => {
                let c = self.corner(0);
                let b = self.part(1, 0.0, 0.5) * short;
                (false, [c, c, b, b], 0.0)
            }
            P::Snip2DiagRect => {
                let o = self.part(1, 0.166_67, 0.5) * short;
                let a = self.part(0, 0.0, 0.5) * short;
                (false, [a, o, a, o], 0.0)
            }
            P::FlowChartPunchedCard => (false, [short * 0.2, 0.0, 0.0, 0.0], 0.0),
            P::FlowChartTerminator => (true, [short / 2.0; 4], 0.0),
            P::Octagon => (false, [self.part(0, 0.292_89, 0.5) * short; 4], 0.0),
            _ => return None,
        };
        let steps = if is_round {
            rounded(w, h, radii)
        } else {
            snipped(w, h, radii)
        };
        Some(Outline::closed(steps).with_text([inset; 4]))
    }

    fn polygons(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { shape, w, h, .. } = self;
        let short = self.short();
        let (cx, cy) = (w / 2.0, h / 2.0);
        for &(s, pts, text) in FIXED_POLYGONS {
            if s == shape {
                let scaled: Vec<Point> = pts
                    .iter()
                    .map(|&(x, y)| (w * f64::from(x) / 100.0, h * f64::from(y) / 100.0))
                    .collect();
                return Some(Outline::polygon(&scaled).with_text([
                    w * f64::from(text[0]) / 100.0,
                    h * f64::from(text[1]) / 100.0,
                    w * f64::from(text[2]) / 100.0,
                    h * f64::from(text[3]) / 100.0,
                ]));
            }
        }
        for &(s, n, def, text) in STAR_SPECS {
            if s == shape {
                let mut out = Outline::polygon(&star(n, self.part(0, def, 0.5) * 2.0, w, h));
                if text != [0; 4] {
                    out = out.with_text([
                        w * f64::from(text[0]) / 100.0,
                        h * f64::from(text[1]) / 100.0,
                        w * f64::from(text[2]) / 100.0,
                        h * f64::from(text[3]) / 100.0,
                    ]);
                }
                return Some(out);
            }
        }
        Some(match self.shape {
            P::Ellipse | P::FlowChartConnector => {
                Outline::closed(ellipse((cx, cy), (cx, cy), true)).with_text([
                    w * 0.146,
                    h * 0.146,
                    w * 0.146,
                    h * 0.146,
                ])
            }
            P::Triangle | P::FlowChartExtract => {
                let top = w * self.part(0, 0.5, 1.0);
                Outline::polygon(&[(top, 0.0), (w, h), (0.0, h)]).with_text([
                    w * 0.25,
                    h * 0.5,
                    w * 0.25,
                    0.0,
                ])
            }
            P::Parallelogram | P::FlowChartInputOutput => {
                let inset = (self.part(0, 0.25, 10.0) * short).min(w);
                let inset = if shape == P::FlowChartInputOutput {
                    w * 0.2
                } else {
                    inset
                };
                Outline::polygon(&[(inset, 0.0), (w, 0.0), (w - inset, h), (0.0, h)]).with_text([
                    inset * 0.7,
                    h * 0.1,
                    inset * 0.7,
                    h * 0.1,
                ])
            }
            P::Trapezoid => {
                let inset = (self.part(0, 0.25, 10.0) * short).min(cx);
                Outline::polygon(&[(inset, 0.0), (w - inset, 0.0), (w, h), (0.0, h)]).with_text([
                    inset * 0.7,
                    h * 0.15,
                    inset * 0.7,
                    0.0,
                ])
            }
            P::Pentagon => {
                let point = |angle: f64| {
                    let (sin, cos) = angle.to_radians().sin_cos();
                    // The regular pentagon fills the box of the shape.
                    (cx + w * 0.5257 * cos, h * (0.5528 + 0.5528 * sin))
                };
                Outline::polygon(&[-90.0, -18.0, 54.0, 126.0, 198.0].map(point)).with_text([
                    w * 0.19,
                    h * 0.24,
                    w * 0.19,
                    0.0,
                ])
            }
            P::Hexagon | P::FlowChartPreparation => {
                let inset = if shape == P::Hexagon {
                    (self.part(0, 0.25, 10.0) * short).min(cx)
                } else {
                    w * 0.2
                };
                Outline::polygon(&[
                    (inset, 0.0),
                    (w - inset, 0.0),
                    (w, cy),
                    (w - inset, h),
                    (inset, h),
                    (0.0, cy),
                ])
                .with_text([inset * 0.7, h * 0.1, inset * 0.7, h * 0.1])
            }
            _ => return None,
        })
    }

    fn arrows(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { shape, w, h, .. } = self;
        let short = self.short();
        let cy = h / 2.0;
        Some(match self.shape {
            P::RightArrow | P::LeftArrow | P::UpArrow | P::DownArrow | P::NotchedRightArrow => {
                arrow(
                    shape,
                    self.part(0, 0.5, 1.0),
                    self.part(1, 0.5, 100.0),
                    w,
                    h,
                )
            }
            P::LeftRightArrow | P::UpDownArrow => {
                let vert = shape == P::UpDownArrow;
                let (long, high) = if vert { (h, w) } else { (w, h) };
                let head = (self.part(1, 0.5, 100.0) * short).min(long / 2.0);
                let side = high * (1.0 - self.part(0, 0.5, 1.0)) / 2.0;
                let mid = high / 2.0;
                let mut pts = [
                    (0.0, mid),
                    (head, 0.0),
                    (head, side),
                    (long - head, side),
                    (long - head, 0.0),
                    (long, mid),
                    (long - head, high),
                    (long - head, high - side),
                    (head, high - side),
                    (head, high),
                ];
                let text = if vert {
                    for p in &mut pts {
                        *p = (p.1, p.0);
                    }
                    [side, head / 2.0, side, head / 2.0]
                } else {
                    [head / 2.0, side, head / 2.0, side]
                };
                Outline::polygon(&pts).with_text(text)
            }
            P::HomePlate | P::Chevron => {
                let head = (self.part(0, 0.5, 100.0) * short).min(w);
                let mut pts = vec![
                    (0.0, 0.0),
                    (w - head, 0.0),
                    (w, cy),
                    (w - head, h),
                    (0.0, h),
                ];
                let text = if shape == P::Chevron {
                    pts.push((head, cy));
                    [head, 0.0, head, 0.0]
                } else {
                    [0.0, 0.0, head / 2.0, 0.0]
                };
                Outline::polygon(&pts).with_text(text)
            }
            _ => return None,
        })
    }

    fn solids(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { shape, w, h, .. } = self;
        let short = self.short();
        let (cx, cy) = (w / 2.0, h / 2.0);
        Some(match self.shape {
            P::Plus | P::MathPlus => {
                let inset = if shape == P::Plus {
                    self.part(0, 0.25, 0.5) * short
                } else {
                    short * 0.38
                };
                Outline::polygon(&[
                    (inset, 0.0),
                    (w - inset, 0.0),
                    (w - inset, inset),
                    (w, inset),
                    (w, h - inset),
                    (w - inset, h - inset),
                    (w - inset, h),
                    (inset, h),
                    (inset, h - inset),
                    (0.0, h - inset),
                    (0.0, inset),
                    (inset, inset),
                ])
                .with_text([0.0, inset, 0.0, inset])
            }
            P::Donut => {
                let ring = self.part(0, 0.25, 0.5) * short;
                let mut steps = ellipse((cx, cy), (cx, cy), true);
                steps.extend(ellipse((cx, cy), (cx - ring, cy - ring), false));
                Outline::closed(steps).with_text([w * 0.146, h * 0.146, w * 0.146, h * 0.146])
            }
            P::Frame => {
                let ring = self.part(0, 0.125, 0.5) * short;
                let mut steps = rect(w, h);
                steps.extend(polygon(&[
                    (ring, ring),
                    (ring, h - ring),
                    (w - ring, h - ring),
                    (w - ring, ring),
                ]));
                Outline::closed(steps).with_text([ring; 4])
            }
            P::HalfFrame => {
                let (side, top) = (
                    self.part(1, 0.333_33, 1.0) * short,
                    self.part(0, 0.333_33, 1.0) * short,
                );
                Outline::polygon(&[
                    (0.0, 0.0),
                    (w, 0.0),
                    (w - top * w / h.max(0.01), top),
                    (side, top),
                    (side, h - side * h / w.max(0.01)),
                    (0.0, h),
                ])
            }
            P::Corner => {
                let (up, side) = (
                    self.part(0, 0.5, 100.0) * short,
                    self.part(1, 0.5, 100.0) * short,
                );
                let (up, side) = (up.min(h), side.min(w));
                Outline::polygon(&[
                    (0.0, 0.0),
                    (side, 0.0),
                    (side, h - up),
                    (w, h - up),
                    (w, h),
                    (0.0, h),
                ])
                .with_text([0.0, h - up, 0.0, 0.0])
            }
            P::Pie | P::Chord | P::Arc | P::BlockArc => curved(shape, self.adjust, w, h),
            P::Can | P::FlowChartMagneticDisk => {
                let ry = if shape == P::Can {
                    self.part(0, 0.25, 0.5) * short / 2.0
                } else {
                    h / 6.0
                };
                let mut body = vec![Step::Move((0.0, ry))];
                arc(&mut body, (cx, ry), (cx, ry), 180.0, 180.0);
                body.push(Step::Line((w, h - ry)));
                arc(&mut body, (cx, h - ry), (cx, ry), 0.0, 180.0);
                body.push(Step::Close);
                let mut lid = vec![Step::Move((w, ry))];
                arc(&mut lid, (cx, ry), (cx, ry), 0.0, 180.0);
                let mut outline = Outline::closed(body).with_text([0.0, 2.0 * ry, 0.0, ry]);
                outline.parts.push(Part {
                    steps: lid,
                    fill: PathFill::None,
                    line: true,
                });
                outline
            }
            P::Cube => {
                let side = self.part(0, 0.25, 1.0) * short;
                let face = |points: &[Point], fill| Part {
                    steps: polygon(points),
                    fill,
                    line: true,
                };
                Outline {
                    parts: vec![
                        face(
                            &[(0.0, side), (w - side, side), (w - side, h), (0.0, h)],
                            PathFill::Normal,
                        ),
                        face(
                            &[(0.0, side), (side, 0.0), (w, 0.0), (w - side, side)],
                            PathFill::LightenLess,
                        ),
                        face(
                            &[(w - side, side), (w, 0.0), (w, h - side), (w - side, h)],
                            PathFill::DarkenLess,
                        ),
                    ],
                    text: [0.0, side, side, 0.0],
                }
            }
            _ => return None,
        })
    }

    fn symbols(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { shape, w, h, .. } = self;
        let short = self.short();
        let (cx, cy) = (w / 2.0, h / 2.0);
        Some(match self.shape {
            P::FlowChartDocument => Outline::closed(vec![
                Step::Move((0.0, 0.0)),
                Step::Line((w, 0.0)),
                Step::Line((w, h * 0.8)),
                Step::Cubic((cx, h * 0.8), (cx, h * 1.1), (0.0, h * 0.93)),
                Step::Close,
            ])
            .with_text([0.0, 0.0, 0.0, h * 0.2]),
            P::FlowChartPredefinedProcess => {
                let mut outline =
                    Outline::closed(rect(w, h)).with_text([w / 8.0, 0.0, w / 8.0, 0.0]);
                for x in [w / 8.0, w * 7.0 / 8.0] {
                    outline.parts.push(Part {
                        steps: vec![Step::Move((x, 0.0)), Step::Line((x, h))],
                        fill: PathFill::None,
                        line: true,
                    });
                }
                outline
            }
            P::FlowChartDelay => {
                let mut steps = vec![Step::Move((0.0, 0.0)), Step::Line((cx, 0.0))];
                arc(&mut steps, (cx, cy), (cx, cy), -90.0, 180.0);
                steps.push(Step::Line((0.0, h)));
                steps.push(Step::Close);
                Outline::closed(steps).with_text([0.0, h * 0.146, w * 0.146, h * 0.146])
            }
            P::Heart => Outline::closed(vec![
                Step::Move((cx, h * 0.25)),
                Step::Cubic((w * 0.708, h * -0.333), (w * 1.52, h * 0.25), (cx, h)),
                Step::Cubic(
                    (w * -0.52, h * 0.25),
                    (w * 0.292, h * -0.333),
                    (cx, h * 0.25),
                ),
                Step::Close,
            ])
            .with_text([w * 0.2, h * 0.25, w * 0.2, h * 0.33]),
            P::WedgeRectCallout | P::WedgeRoundRectCallout | P::WedgeEllipseCallout => {
                callout(shape, (self.adj(0, -0.208_33), self.adj(1, 0.625)), w, h)
            }
            P::LeftBracket | P::RightBracket => {
                let r = (self.part(0, 0.083_33, 0.5) * short).min(cy);
                let mut steps = vec![Step::Move((w, 0.0))];
                arc(&mut steps, (w, r), (w, r), -90.0, -90.0);
                steps.push(Step::Line((0.0, h - r)));
                arc(&mut steps, (w, h - r), (w, r), 180.0, -90.0);
                let mut outline = Outline::open(steps);
                outline.flip(shape == P::RightBracket, false, w, h);
                outline
            }
            _ => return None,
        })
    }

    fn lines(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { w, h, .. } = self;
        let (cx, cy) = (w / 2.0, h / 2.0);
        Some(match self.shape {
            P::Line | P::StraightConnector1 => {
                Outline::open(vec![Step::Move((0.0, 0.0)), Step::Line((w, h))])
            }
            P::LineInv => Outline::open(vec![Step::Move((0.0, h)), Step::Line((w, 0.0))]),
            P::BentConnector2 => Outline::open(vec![
                Step::Move((0.0, 0.0)),
                Step::Line((w, 0.0)),
                Step::Line((w, h)),
            ]),
            P::BentConnector3 => {
                let x = w * self.adj(0, 0.5);
                Outline::open(vec![
                    Step::Move((0.0, 0.0)),
                    Step::Line((x, 0.0)),
                    Step::Line((x, h)),
                    Step::Line((w, h)),
                ])
            }
            P::CurvedConnector2 => Outline::open(vec![
                Step::Move((0.0, 0.0)),
                Step::Cubic((cx, 0.0), (w, cy), (w, h)),
            ]),
            P::CurvedConnector3 => {
                let x = w * self.adj(0, 0.5);
                Outline::open(vec![
                    Step::Move((0.0, 0.0)),
                    Step::Cubic((x / 2.0, 0.0), (x, h / 4.0), (x, cy)),
                    Step::Cubic((x, h * 0.75), (f64::midpoint(x, w), h), (w, h)),
                ])
            }
            _ => return None,
        })
    }
}

type FixedPolygon = (PrstGeom, &'static [(u8, u8)], [u8; 4]);

const FIXED_POLYGONS: &[FixedPolygon] = &[
    (
        PrstGeom::FlowChartMerge,
        &[(0, 0), (100, 0), (50, 100)],
        [25, 0, 25, 50],
    ),
    (
        PrstGeom::RtTriangle,
        &[(0, 0), (100, 100), (0, 100)],
        [8, 58, 42, 8],
    ),
    (
        PrstGeom::Diamond,
        &[(50, 0), (100, 50), (50, 100), (0, 50)],
        [25, 25, 25, 25],
    ),
    (
        PrstGeom::FlowChartDecision,
        &[(50, 0), (100, 50), (50, 100), (0, 50)],
        [25, 25, 25, 25],
    ),
    (
        PrstGeom::FlowChartManualOperation,
        &[(0, 0), (100, 0), (80, 100), (20, 100)],
        [20, 0, 20, 0],
    ),
    (
        PrstGeom::FlowChartManualInput,
        &[(0, 20), (100, 0), (100, 100), (0, 100)],
        [0, 20, 0, 0],
    ),
    (
        PrstGeom::FlowChartOffpageConnector,
        &[(0, 0), (100, 0), (100, 80), (50, 100), (0, 80)],
        [0, 0, 0, 20],
    ),
    (
        PrstGeom::MathMinus,
        &[(0, 38), (100, 38), (100, 62), (0, 62)],
        [0, 0, 0, 0],
    ),
];

const STAR_SPECS: &[(PrstGeom, usize, f64, [u8; 4])] = &[
    (PrstGeom::Star4, 4, 0.125, [0; 4]),
    (PrstGeom::Star5, 5, 0.190_98, [31, 38, 31, 24]),
    (PrstGeom::Star6, 6, 0.288_68, [0; 4]),
    (PrstGeom::Star8, 8, 0.375, [0; 4]),
    (PrstGeom::Star12, 12, 0.375, [0; 4]),
    (PrstGeom::Star16, 16, 0.375, [0; 4]),
];

#[inline(never)]
fn rounded(w: f64, h: f64, [tl, tr, br, bl]: [f64; 4]) -> Vec<Step> {
    let mut steps = vec![Step::Move((tl, 0.0))];
    for (line_to, center, r, start) in [
        ((w - tr, 0.0), (w - tr, tr), tr, -90.0),
        ((w, h - br), (w - br, h - br), br, 0.0),
        ((bl, h), (bl, h - bl), bl, 90.0),
        ((0.0, tl), (tl, tl), tl, 180.0),
    ] {
        steps.push(Step::Line(line_to));
        arc(&mut steps, center, (r, r), start, 90.0);
    }
    steps.push(Step::Close);
    steps
}

#[inline(never)]
fn snipped(w: f64, h: f64, [tl, tr, br, bl]: [f64; 4]) -> Vec<Step> {
    polygon(&[
        (tl, 0.0),
        (w - tr, 0.0),
        (w, tr),
        (w, h - br),
        (w - br, h),
        (bl, h),
        (0.0, h - bl),
        (0.0, tl),
    ])
}

fn star(points: usize, inner: f64, w: f64, h: f64) -> Vec<Point> {
    let count = points * 2;
    (0..count)
        .map(|index| {
            let angle = (index as f64 / count as f64)
                .mul_add(360.0, -90.0)
                .to_radians();
            let radius = if index % 2 == 0 { 0.5 } else { 0.5 * inner };
            (
                w * radius.mul_add(angle.cos(), 0.5),
                h * radius.mul_add(angle.sin(), 0.5),
            )
        })
        .collect()
}

fn arrow(shape: PrstGeom, body: f64, head: f64, w: f64, h: f64) -> Outline {
    use PrstGeom as P;
    let upright = matches!(shape, P::UpArrow | P::DownArrow);
    // The arrow points to the right in a box of this length and height.
    let (long, high) = if upright { (h, w) } else { (w, h) };
    let head = (head * long.min(high)).min(long);
    let side = high * (1.0 - body) / 2.0;
    let mid = high / 2.0;
    let notch = if shape == P::NotchedRightArrow {
        head * body
    } else {
        0.0
    };
    let mut points = vec![
        (0.0, side),
        (long - head, side),
        (long - head, 0.0),
        (long, mid),
        (long - head, high),
        (long - head, high - side),
        (0.0, high - side),
    ];
    if notch > 0.0 {
        points.push((notch, mid));
    }
    let tip = head * body;
    let (points, text): (Vec<Point>, _) = match shape {
        P::LeftArrow => (
            points.iter().map(|&(x, y)| (w - x, y)).collect(),
            [head - tip, side, 0.0, side],
        ),
        P::DownArrow => (
            points.iter().map(|&(x, y)| (y, x)).collect(),
            [side, 0.0, side, head - tip],
        ),
        P::UpArrow => (
            points.iter().map(|&(x, y)| (y, h - x)).collect(),
            [side, head - tip, side, 0.0],
        ),
        _ => (points, [notch, side, head - tip, side]),
    };
    Outline::polygon(&points).with_text(text)
}

/// The shapes with two angles as adjust values, in 60,000ths of a degree.
fn curved(shape: PrstGeom, adjust: &[Adjust], w: f64, h: f64) -> Outline {
    use PrstGeom as P;
    let (default_from, default_to) = match shape {
        P::Pie => (0.0, 270.0),
        P::Chord => (45.0, 270.0),
        P::Arc => (270.0, 0.0),
        _ => (180.0, 0.0),
    };
    let angle = |index: usize, default: f64| {
        let angle = adjust
            .get(index)
            .map_or(default, |adjust| adjust.value as f64 / 60_000.0);
        angle.rem_euclid(360.0)
    };
    let (from, to) = (angle(0, default_from), angle(1, default_to));
    let sweep = match (to - from).rem_euclid(360.0) {
        0.0 => 360.0,
        sweep => sweep,
    };
    let center = (w / 2.0, h / 2.0);
    let at = |radius: Point, angle: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        (center.0 + radius.0 * cos, center.1 + radius.1 * sin)
    };
    let mut steps = vec![Step::Move(at(center, from))];
    arc(&mut steps, center, center, from, sweep);
    match shape {
        P::Arc => {
            let mut fill = steps.clone();
            fill.extend([Step::Line(center), Step::Close]);
            let part = |steps, fill, line| Part { steps, fill, line };
            return Outline {
                parts: vec![
                    part(fill, PathFill::Normal, false),
                    part(steps, PathFill::None, true),
                ],
                text: [0.0; 4],
            };
        }
        P::Pie => steps.push(Step::Line(center)),
        P::BlockArc => {
            let ring = adjust
                .get(2)
                .map_or(0.25, |adjust| adjust.value as f64 / 100_000.0)
                .clamp(0.0, 0.5)
                * w.min(h);
            let inner = (center.0 - ring, center.1 - ring);
            steps.push(Step::Line(at(inner, to)));
            arc(&mut steps, center, inner, to, -sweep);
        }
        _ => {}
    }
    steps.push(Step::Close);
    Outline::closed(steps)
}

fn callout(shape: PrstGeom, (x, y): Point, w: f64, h: f64) -> Outline {
    let tip = (w * (0.5 + x), h * (0.5 + y));
    if shape == PrstGeom::WedgeEllipseCallout {
        let angle = (y * h).atan2(x * w).to_degrees();
        let center = (w / 2.0, h / 2.0);
        let mut steps = vec![Step::Move(tip)];
        let (sin, cos) = (angle + 11.0).to_radians().sin_cos();
        steps.push(Step::Line((center.0 * (1.0 + cos), center.1 * (1.0 + sin))));
        arc(&mut steps, center, center, angle + 11.0, 338.0);
        steps.push(Step::Close);
        return Outline::closed(steps).with_text([w * 0.146, h * 0.146, w * 0.146, h * 0.146]);
    }
    let r = if shape == PrstGeom::WedgeRoundRectCallout {
        w.min(h) * 0.166_67
    } else {
        0.0
    };
    // The point leaves the side that is nearest to it, in the half of the
    // side on its own side of the center.
    let along = |on_far_half: bool, size: f64| {
        if on_far_half {
            (size * 7.0 / 12.0, size * 10.0 / 12.0)
        } else {
            (size * 2.0 / 12.0, size * 5.0 / 12.0)
        }
    };
    let vertical = y.abs() * h >= x.abs() * w;
    let (x1, x2) = along(x > 0.0, w);
    let (y1, y2) = along(y > 0.0, h);
    let mut steps = vec![Step::Move((r, 0.0))];
    for (on, from, to, edge, center, start) in [
        (
            vertical && y < 0.0,
            (x1, 0.0),
            (x2, 0.0),
            (w - r, 0.0),
            (w - r, r),
            -90.0,
        ),
        (
            !vertical && x > 0.0,
            (w, y1),
            (w, y2),
            (w, h - r),
            (w - r, h - r),
            0.0,
        ),
        (
            vertical && y >= 0.0,
            (x2, h),
            (x1, h),
            (r, h),
            (r, h - r),
            90.0,
        ),
        (
            !vertical && x <= 0.0,
            (0.0, y2),
            (0.0, y1),
            (0.0, r),
            (r, r),
            180.0,
        ),
    ] {
        if on {
            steps.extend([Step::Line(from), Step::Line(tip), Step::Line(to)]);
        }
        steps.push(Step::Line(edge));
        if r > 0.0 {
            arc(&mut steps, center, (r, r), start, 90.0);
        }
    }
    steps.push(Step::Close);
    Outline::closed(steps)
}
