use crate::{
    BoundedVec, Color, Fuel, Result,
    effects::PaintItem,
    units::{Point, Rect},
    wrap_poly::outline,
};
use alloc::string::String;
use weavon_base::hash::{Digest32, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathOp {
    MoveTo(i64, i64),
    LineTo(i64, i64),
    QuadTo(i64, i64, i64, i64),
    CubicTo(i64, i64, i64, i64, i64, i64),
    Close,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillMode {
    Normal,
    None,
    Darken,
    DarkenLess,
    Lighten,
    LightenLess,
}
#[derive(Debug, PartialEq, Eq)]
pub struct EvaluatedPath {
    pub ops: BoundedVec<PathOp>,
    pub fill: Option<Color>,
    pub stroke: Option<Color>,
    pub fill_mode: FillMode,
    pub stroke_width_emu: i64,
    pub crop_uv: Option<[i64; 4]>,
}
impl EvaluatedPath {
    pub(crate) fn new(fill: Option<Color>, stroke: Option<Color>) -> Self {
        Self {
            ops: BoundedVec::new(),
            fill,
            stroke,
            fill_mode: if fill.is_none() {
                FillMode::None
            } else {
                FillMode::Normal
            },
            stroke_width_emu: 0,
            crop_uv: None,
        }
    }
    pub(crate) fn push(&mut self, op: PathOp, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        self.ops.push(op, f)?;
        Ok(())
    }
    pub(crate) fn polygon(&mut self, points: &[Point], f: &mut Fuel) -> Result<()> {
        for (i, &(x, y)) in points.iter().enumerate() {
            self.push(
                if i == 0 {
                    PathOp::MoveTo(x, y)
                } else {
                    PathOp::LineTo(x, y)
                },
                f,
            )?
        }
        self.push(PathOp::Close, f)
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct EvaluatedLabel {
    pub text: String,
    pub rect_emu: Rect,
    pub size_hundredths_pt: i32,
    pub rotation_60k: i32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartBoxRole {
    ChartArea,
    PlotArea,
    Legend,
    Title,
    AxisLine,
    AxisLabel,
    AxisTitle,
    DataMark,
    DataLabel,
    ErrorBar,
}
#[derive(Debug, PartialEq, Eq)]
pub struct ChartBox {
    pub role: ChartBoxRole,
    pub id: String,
    pub rect_emu: Rect,
    pub text: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct EvaluatedDrawing {
    pub bounds_emu: Rect,
    pub text_rect_emu: Option<Rect>,
    pub paths: BoundedVec<EvaluatedPath>,
    pub labels: BoundedVec<EvaluatedLabel>,
    pub chart_boxes: BoundedVec<ChartBox>,
    pub wrap_polygon_21600: BoundedVec<Point>,
    pub used_smartart_cache: bool,
    pub geometry_digest: Digest32,
    pub effects: BoundedVec<PaintItem>,
}
impl EvaluatedDrawing {
    pub(crate) fn new(bounds_emu: Rect) -> Self {
        Self {
            bounds_emu,
            text_rect_emu: None,
            paths: BoundedVec::new(),
            labels: BoundedVec::new(),
            chart_boxes: BoundedVec::new(),
            wrap_polygon_21600: BoundedVec::new(),
            used_smartart_cache: false,
            geometry_digest: Digest32::from_bytes([0; 32]),
            effects: BoundedVec::new(),
        }
    }
    pub(crate) fn finish(mut self, f: &mut Fuel) -> Result<Self> {
        if self.chart_boxes.is_empty() {
            self.wrap_polygon_21600 = outline(&self.paths, self.bounds_emu, &self.effects, f)?;
        } else {
            self.wrap_polygon_21600
                .extend_from_slice(&[(0, 0), (21600, 0), (21600, 21600), (0, 21600), (0, 0)], f)?;
        }
        self.geometry_digest = self.digest(f)?;
        Ok(self)
    }
    fn digest(&self, f: &mut Fuel) -> Result<Digest32> {
        let mut h = Sha256::new();
        h.update(b"DML1");
        h.nums(&self.bounds_emu);
        h.update(&[
            self.used_smartart_cache as u8,
            self.text_rect_emu.is_some() as u8,
        ]);
        if let Some(r) = self.text_rect_emu {
            h.nums(&r)
        }
        h.nums(&[
            self.paths.len() as i64,
            self.labels.len() as i64,
            self.chart_boxes.len() as i64,
            self.effects.len() as i64,
            self.wrap_polygon_21600.len() as i64,
        ]);
        for p in self.paths.iter() {
            f.step(1 + p.ops.len())?;
            h.nums(&[
                p.ops.len() as i64,
                p.stroke_width_emu,
                p.fill_mode as i64,
                p.crop_uv.is_some() as i64,
            ]);
            if let Some(uv) = p.crop_uv {
                h.nums(&uv)
            }
            h.color(p.fill);
            h.color(p.stroke);
            for &op in p.ops.iter() {
                match op {
                    PathOp::MoveTo(x, y) => h.nums(&[0, x, y]),
                    PathOp::LineTo(x, y) => h.nums(&[1, x, y]),
                    PathOp::QuadTo(a, b, x, y) => h.nums(&[2, a, b, x, y]),
                    PathOp::CubicTo(a, b, c, d, x, y) => h.nums(&[3, a, b, c, d, x, y]),
                    PathOp::Close => h.nums(&[4]),
                }
            }
        }
        for l in self.labels.iter() {
            f.step(1 + l.text.len())?;
            h.text(&l.text);
            h.nums(&l.rect_emu);
            h.nums(&[l.size_hundredths_pt as i64, l.rotation_60k as i64])
        }
        for b in self.chart_boxes.iter() {
            f.step(1 + b.id.len() + b.text.as_ref().map_or(0, String::len))?;
            h.nums(&[b.role as i64, b.text.is_some() as i64]);
            h.text(&b.id);
            h.nums(&b.rect_emu);
            if let Some(t) = &b.text {
                h.text(t)
            }
        }
        for e in self.effects.iter() {
            f.step(1)?;
            h.nums(&[
                e.path_range.start as i64,
                e.path_range.end as i64,
                e.kind as i64,
                e.radius,
                e.offset.0,
                e.offset.1,
            ]);
            h.color(e.color);
            h.nums(&e.bounds_emu)
        }
        f.step(self.wrap_polygon_21600.len())?;
        for &(x, y) in self.wrap_polygon_21600.iter() {
            h.nums(&[x, y])
        }
        Ok(h.finalize())
    }
}
trait Canonical {
    fn nums(&mut self, v: &[i64]);
    fn color(&mut self, c: Option<Color>);
    fn text(&mut self, t: &str);
}
impl Canonical for Sha256 {
    fn nums(&mut self, v: &[i64]) {
        for n in v {
            self.update(&n.to_le_bytes())
        }
    }
    fn color(&mut self, c: Option<Color>) {
        self.update(&[c.is_some() as u8]);
        if let Some(c) = c {
            self.update(&c.rgb);
            self.update(&c.alpha.to_le_bytes())
        }
    }
    fn text(&mut self, t: &str) {
        self.nums(&[t.len() as i64]);
        self.update(t.as_bytes())
    }
}
