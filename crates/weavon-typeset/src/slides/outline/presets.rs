//! The outlines of the preset shapes (ECMA-376 part 1, 20.1.10.56).

use weavon_scene::{Adjust, PathFill, PrstGeom};

use super::{Outline, Part, Point, Step, arc, ellipse, polygon, rect};

/// A preset shape in a box of `w` by `h`.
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

    /// The adjust value at `index`, as a part of 1.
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

    /// The rectangles with round or cut corners.
    fn corners(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { w, h, .. } = self;
        let short = self.short();
        Some(match self.shape {
            P::RoundRect | P::FlowChartAlternateProcess => {
                let r = self.corner(0);
                Outline::closed(rounded(w, h, [r; 4])).with_text([r * 0.29; 4])
            }
            P::Round1Rect => Outline::closed(rounded(w, h, [0.0, self.corner(0), 0.0, 0.0])),
            P::Round2SameRect => {
                let bottom = self.part(1, 0.0, 0.5) * short;
                Outline::closed(rounded(
                    w,
                    h,
                    [self.corner(0), self.corner(0), bottom, bottom],
                ))
            }
            P::Round2DiagRect => {
                let other = self.part(1, 0.0, 0.5) * short;
                Outline::closed(rounded(
                    w,
                    h,
                    [self.corner(0), other, self.corner(0), other],
                ))
            }
            P::Snip1Rect => Outline::closed(snipped(w, h, [0.0, self.corner(0), 0.0, 0.0])),
            P::Snip2SameRect => {
                let bottom = self.part(1, 0.0, 0.5) * short;
                Outline::closed(snipped(
                    w,
                    h,
                    [self.corner(0), self.corner(0), bottom, bottom],
                ))
            }
            P::Snip2DiagRect => {
                let other = self.part(1, 0.166_67, 0.5) * short;
                let own = self.part(0, 0.0, 0.5) * short;
                Outline::closed(snipped(w, h, [own, other, own, other]))
            }
            P::FlowChartPunchedCard => {
                Outline::closed(snipped(w, h, [w.min(h) * 0.2, 0.0, 0.0, 0.0]))
            }
            P::FlowChartTerminator => Outline::closed(rounded(w, h, [short / 2.0; 4])),
            _ => return None,
        })
    }

    /// The ellipse, the polygons and the stars.
    fn polygons(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { shape, w, h, .. } = self;
        let short = self.short();
        let (cx, cy) = (w / 2.0, h / 2.0);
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
            P::FlowChartMerge => Outline::polygon(&[(0.0, 0.0), (w, 0.0), (cx, h)]).with_text([
                w * 0.25,
                0.0,
                w * 0.25,
                h * 0.5,
            ]),
            P::RtTriangle => Outline::polygon(&[(0.0, 0.0), (w, h), (0.0, h)]).with_text([
                w * 0.08,
                h * 0.58,
                w * 0.42,
                h * 0.08,
            ]),
            P::Diamond | P::FlowChartDecision => Outline::polygon(&[
                (cx, 0.0),
                (w, cy),
                (cx, h),
                (0.0, cy),
            ])
            .with_text([w * 0.25, h * 0.25, w * 0.25, h * 0.25]),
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
            P::FlowChartManualOperation => Outline::polygon(&[
                (0.0, 0.0),
                (w, 0.0),
                (w * 0.8, h),
                (w * 0.2, h),
            ])
            .with_text([w * 0.2, 0.0, w * 0.2, 0.0]),
            P::FlowChartManualInput => Outline::polygon(&[
                (0.0, h * 0.2),
                (w, 0.0),
                (w, h),
                (0.0, h),
            ])
            .with_text([0.0, h * 0.2, 0.0, 0.0]),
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
            P::Octagon => Outline::closed(snipped(w, h, [self.part(0, 0.292_89, 0.5) * short; 4])),
            P::Star4 => Outline::polygon(&star(4, self.part(0, 0.125, 0.5) * 2.0, w, h)),
            P::Star5 => Outline::polygon(&star(5, self.part(0, 0.190_98, 0.5) * 2.0, w, h))
                .with_text([w * 0.31, h * 0.38, w * 0.31, h * 0.24]),
            P::Star6 => Outline::polygon(&star(6, self.part(0, 0.288_68, 0.5) * 2.0, w, h)),
            P::Star8 => Outline::polygon(&star(8, self.part(0, 0.375, 0.5) * 2.0, w, h)),
            P::Star12 => Outline::polygon(&star(12, self.part(0, 0.375, 0.5) * 2.0, w, h)),
            P::Star16 => Outline::polygon(&star(16, self.part(0, 0.375, 0.5) * 2.0, w, h)),
            _ => return None,
        })
    }

    /// The block arrows.
    fn arrows(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { shape, w, h, .. } = self;
        let short = self.short();
        let (cx, cy) = (w / 2.0, h / 2.0);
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
            P::LeftRightArrow => {
                let head = (self.part(1, 0.5, 100.0) * short).min(cx);
                let side = h * (1.0 - self.part(0, 0.5, 1.0)) / 2.0;
                Outline::polygon(&[
                    (0.0, cy),
                    (head, 0.0),
                    (head, side),
                    (w - head, side),
                    (w - head, 0.0),
                    (w, cy),
                    (w - head, h),
                    (w - head, h - side),
                    (head, h - side),
                    (head, h),
                ])
                .with_text([head / 2.0, side, head / 2.0, side])
            }
            P::UpDownArrow => {
                let head = (self.part(1, 0.5, 100.0) * short).min(cy);
                let side = w * (1.0 - self.part(0, 0.5, 1.0)) / 2.0;
                Outline::polygon(&[
                    (cx, 0.0),
                    (w, head),
                    (w - side, head),
                    (w - side, h - head),
                    (w, h - head),
                    (cx, h),
                    (0.0, h - head),
                    (side, h - head),
                    (side, head),
                    (0.0, head),
                ])
                .with_text([side, head / 2.0, side, head / 2.0])
            }
            P::HomePlate => {
                let head = (self.part(0, 0.5, 100.0) * short).min(w);
                Outline::polygon(&[
                    (0.0, 0.0),
                    (w - head, 0.0),
                    (w, cy),
                    (w - head, h),
                    (0.0, h),
                ])
                .with_text([0.0, 0.0, head / 2.0, 0.0])
            }
            P::Chevron => {
                let head = (self.part(0, 0.5, 100.0) * short).min(w);
                Outline::polygon(&[
                    (0.0, 0.0),
                    (w - head, 0.0),
                    (w, cy),
                    (w - head, h),
                    (0.0, h),
                    (head, cy),
                ])
                .with_text([head, 0.0, head, 0.0])
            }
            _ => return None,
        })
    }

    /// The rings, frames and solid bodies.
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
            P::MathMinus => Outline::closed(polygon(&[
                (0.0, h * 0.38),
                (w, h * 0.38),
                (w, h * 0.62),
                (0.0, h * 0.62),
            ])),
            _ => return None,
        })
    }

    /// The flow chart symbols, callouts and brackets.
    fn symbols(&self) -> Option<Outline> {
        use PrstGeom as P;
        let &Self { shape, w, h, .. } = self;
        let short = self.short();
        let (cx, cy) = (w / 2.0, h / 2.0);
        Some(match self.shape {
            P::FlowChartDocument => {
                let mut steps = vec![
                    Step::Move((0.0, 0.0)),
                    Step::Line((w, 0.0)),
                    Step::Line((w, h * 0.8)),
                ];
                steps.push(Step::Cubic((cx, h * 0.8), (cx, h * 1.1), (0.0, h * 0.93)));
                steps.push(Step::Close);
                Outline::closed(steps).with_text([0.0, 0.0, 0.0, h * 0.2])
            }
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
            P::FlowChartOffpageConnector => {
                Outline::polygon(&[(0.0, 0.0), (w, 0.0), (w, h * 0.8), (cx, h), (0.0, h * 0.8)])
                    .with_text([0.0, 0.0, 0.0, h * 0.2])
            }
            P::Heart => {
                let steps = vec![
                    Step::Move((cx, h * 0.25)),
                    Step::Cubic((w * 0.708, h * -0.333), (w * 1.52, h * 0.25), (cx, h)),
                    Step::Cubic(
                        (w * -0.52, h * 0.25),
                        (w * 0.292, h * -0.333),
                        (cx, h * 0.25),
                    ),
                    Step::Close,
                ];
                Outline::closed(steps).with_text([w * 0.2, h * 0.25, w * 0.2, h * 0.33])
            }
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

    /// The lines and connectors.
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

/// A rectangle with a radius for each corner, clockwise from the top left
/// corner.
fn rounded(w: f64, h: f64, radius: [f64; 4]) -> Vec<Step> {
    let [tl, tr, br, bl] = radius;
    let mut steps = vec![Step::Move((tl, 0.0)), Step::Line((w - tr, 0.0))];
    arc(&mut steps, (w - tr, tr), (tr, tr), -90.0, 90.0);
    steps.push(Step::Line((w, h - br)));
    arc(&mut steps, (w - br, h - br), (br, br), 0.0, 90.0);
    steps.push(Step::Line((bl, h)));
    arc(&mut steps, (bl, h - bl), (bl, bl), 90.0, 90.0);
    steps.push(Step::Line((0.0, tl)));
    arc(&mut steps, (tl, tl), (tl, tl), 180.0, 90.0);
    steps.push(Step::Close);
    steps
}

/// A rectangle with a cut at each corner, clockwise from the top left corner.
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

/// A star, or a regular polygon when `inner` is 1.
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

/// A box with a point at `(x, y)`, in parts of the box from its center.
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
    let wedge = |steps: &mut Vec<Step>, on: bool, from: Point, to: Point| {
        if on {
            steps.extend([Step::Line(from), Step::Line(tip), Step::Line(to)]);
        }
    };
    wedge(&mut steps, vertical && y < 0.0, (x1, 0.0), (x2, 0.0));
    steps.push(Step::Line((w - r, 0.0)));
    if r > 0.0 {
        arc(&mut steps, (w - r, r), (r, r), -90.0, 90.0);
    }
    wedge(&mut steps, !vertical && x > 0.0, (w, y1), (w, y2));
    steps.push(Step::Line((w, h - r)));
    if r > 0.0 {
        arc(&mut steps, (w - r, h - r), (r, r), 0.0, 90.0);
    }
    wedge(&mut steps, vertical && y >= 0.0, (x2, h), (x1, h));
    steps.push(Step::Line((r, h)));
    if r > 0.0 {
        arc(&mut steps, (r, h - r), (r, r), 90.0, 90.0);
    }
    wedge(&mut steps, !vertical && x <= 0.0, (0.0, y2), (0.0, y1));
    steps.push(Step::Line((0.0, r)));
    if r > 0.0 {
        arc(&mut steps, (r, r), (r, r), 180.0, 90.0);
    }
    steps.push(Step::Close);
    Outline::closed(steps)
}
