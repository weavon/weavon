use core::f64::consts::TAU;
use weavon_base::{BoundedBuf, BoundedVec, BudgetError, Fuel, alloc_zeroed_bounded};

use crate::diff::charge_sort_steps;
use crate::error::{Error, Result, escape_control_chars};
use crate::exact_dec::ExactDec;
use crate::ids::{Bbox, Matrix2D, Point2D, normalize_zero};
use crate::model::{ClipRule, CoordOrigin, PageRasterMetrics, check_pos_finite};
use weavon_base::math::{atan2, cbrt, cos, exp, hypot, sin, sin_cos, sqrt, srgb8_to_linear};

/// PDF standard default miter limit (`10.0`, ISO 32000-1 section 8.4.3.5).
pub const DEFAULT_MITER_LIMIT: f64 = 10.0;

/// Maximum permitted absolute coordinate magnitude in pixel or user space during rasterization.
/// Coordinates beyond this bound fail with [`Error::RasterError`] instead of silently cancelling.
pub const MAX_RASTER_COORD: f64 = 1e9;

/// Vector path command in page coordinates (PDF points).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathCmd {
    MoveTo(Point2D),
    LineTo(Point2D),
    QuadTo(Point2D, Point2D),
    CubicTo(Point2D, Point2D, Point2D),
    Close,
}

/// Stroke endpoint cap style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

/// Stroke corner join style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineJoin {
    Miter,
    Bevel,
    Round,
}

/// Pure-Rust RGB raster buffer (`3 * width * height` bytes, row-major top-down).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbSurface {
    width: u32,
    height: u32,
    dpi: u32,
    data: Vec<u8>,
}

impl RgbSurface {
    /// Allocate an RGB surface filled with `background`, charging `Fuel` before allocation.
    pub fn new(
        width: u32,
        height: u32,
        dpi: u32,
        background: [u8; 3],
        fuel: &mut Fuel,
    ) -> Result<Self> {
        validate_surface_dims(width, height, dpi)?;
        let byte_len = checked_pixel_bytes(width, height, 3)?;
        let mut data = alloc_zeroed_bounded(byte_len, fuel)?;
        fuel.step(byte_len)?;
        if background != [0, 0, 0] {
            for px in data.as_chunks_mut::<3>().0 {
                *px = background;
            }
        }
        Ok(Self {
            width,
            height,
            dpi,
            data,
        })
    }

    /// Allocate an RGB surface sized for a PDF page in points at `dpi` using exact rational
    /// ceiling `ceil(pt * dpi / 72)`.
    pub fn from_page_pt(
        page_width_pt: f64,
        page_height_pt: f64,
        dpi: u32,
        background: [u8; 3],
        fuel: &mut Fuel,
    ) -> Result<Self> {
        let (w, h) = page_pt_to_pixels(page_width_pt, page_height_pt, dpi)?;
        Self::new(w, h, dpi, background, fuel)
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    pub const fn dpi(&self) -> u32 {
        self.dpi
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut [u8] {
        &mut self.data
    }

    /// Read one pixel at `(x, y)` or `None` when out of bounds.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 3]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let off = (y as usize * self.width as usize + x as usize) * 3;
        Some([self.data[off], self.data[off + 1], self.data[off + 2]])
    }

    /// Write one pixel at `(x, y)` if in bounds.
    pub fn set_pixel(&mut self, x: u32, y: u32, rgb: [u8; 3]) {
        if x < self.width && y < self.height {
            let off = (y as usize * self.width as usize + x as usize) * 3;
            self.data[off..off + 3].copy_from_slice(&rgb);
        }
    }
}

/// Multi-plate separation surface (e.g. CMYK or spot color plates, 1 byte per pixel per plate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlateSurface {
    width: u32,
    height: u32,
    dpi: u32,
    plate_names: Vec<String>,
    plates: Vec<Vec<u8>>,
}

impl PlateSurface {
    /// Allocate a multi-plate separation surface, charging `Fuel` before validating names or
    /// allocating plate buffers.
    pub fn new(
        width: u32,
        height: u32,
        dpi: u32,
        plate_names: Vec<String>,
        background: &[u8],
        fuel: &mut Fuel,
    ) -> Result<Self> {
        validate_surface_dims(width, height, dpi)?;
        if plate_names.is_empty() {
            return Err(Error::RasterError {
                detail: "plate_names must be non-empty".to_string(),
            });
        }
        fuel.step(plate_names.len())?;
        if background.len() != plate_names.len() {
            return Err(Error::RasterError {
                detail: format!(
                    "background length {} disagrees with plate count {}",
                    background.len(),
                    plate_names.len()
                ),
            });
        }

        let mut sorted_names: BoundedVec<&str> = BoundedVec::new();
        sorted_names.try_reserve_exact(plate_names.len(), fuel)?;
        for name in &plate_names {
            if name.is_empty() {
                return Err(Error::RasterError {
                    detail: "plate name must be non-empty".to_string(),
                });
            }
            sorted_names.push(name.as_str(), fuel)?;
        }
        charge_sort_steps(sorted_names.len(), fuel)?;
        sorted_names.sort_unstable();
        for pair in sorted_names.windows(2) {
            if pair[0] == pair[1] {
                return Err(Error::RasterError {
                    detail: format!("duplicate plate name '{}'", escape_control_chars(pair[0])),
                });
            }
        }

        let px_count = checked_pixel_bytes(width, height, 1)?;
        let _total = checked_pixel_bytes(width, height, plate_names.len())?;
        let mut plates: BoundedVec<Vec<u8>> = BoundedVec::new();
        plates.try_reserve_exact(plate_names.len(), fuel)?;
        for &bg in background {
            let mut buf = alloc_zeroed_bounded(px_count, fuel)?;
            fuel.step(px_count)?;
            if bg != 0 {
                buf.fill(bg);
            }
            plates.push(buf, fuel)?;
        }
        Ok(Self {
            width,
            height,
            dpi,
            plate_names,
            plates: plates.into_vec(),
        })
    }

    /// Allocate a plate surface sized for a PDF page in points at `dpi`.
    pub fn from_page_pt(
        page_width_pt: f64,
        page_height_pt: f64,
        dpi: u32,
        plate_names: Vec<String>,
        background: &[u8],
        fuel: &mut Fuel,
    ) -> Result<Self> {
        let (w, h) = page_pt_to_pixels(page_width_pt, page_height_pt, dpi)?;
        Self::new(w, h, dpi, plate_names, background, fuel)
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    pub const fn dpi(&self) -> u32 {
        self.dpi
    }

    pub fn plate_names(&self) -> &[String] {
        &self.plate_names
    }

    pub fn plate_data(&self, plate_idx: usize) -> Option<&[u8]> {
        self.plates.get(plate_idx).map(Vec::as_slice)
    }

    /// Set a single separation channel value at `(x, y)` when in bounds.
    pub fn set_plate_pixel(&mut self, plate_idx: usize, x: u32, y: u32, val: u8) {
        if plate_idx < self.plates.len() && x < self.width && y < self.height {
            let off = y as usize * self.width as usize + x as usize;
            self.plates[plate_idx][off] = val;
        }
    }
}

/// High-level drawing operation for the analytic rasterizer.
#[derive(Debug, Clone)]
pub enum SceneOp {
    FillPath {
        cmds: Vec<PathCmd>,
        rule: ClipRule,
        color: Vec<u8>,
        alpha: f64,
        transform: Matrix2D,
    },
    StrokePath {
        cmds: Vec<PathCmd>,
        stroke_width_pt: f64,
        line_cap: LineCap,
        line_join: LineJoin,
        miter_limit: f64,
        color: Vec<u8>,
        alpha: f64,
        transform: Matrix2D,
    },
    GlyphBox {
        bbox_pt: Bbox,
        color: Vec<u8>,
        alpha: f64,
        transform: Matrix2D,
    },
    RasterBlit {
        bbox_pt: Bbox,
        transform: Matrix2D,
        src_width: u32,
        src_height: u32,
        src_channels: usize,
        pixels: Vec<u8>,
    },
    PushClip {
        cmds: Vec<PathCmd>,
        rule: ClipRule,
        transform: Matrix2D,
    },
    PopClip,
}

/// Page viewport geometry used by [`render_scene_rgb`] and [`render_scene_plates`].
#[derive(Debug, Clone, Copy)]
pub struct PageViewport {
    pub page_width_pt: f64,
    pub page_height_pt: f64,
    pub dpi: u32,
    pub coord_origin: CoordOrigin,
}

impl PageViewport {
    /// Validate page dimensions and DPI.
    pub fn new(
        page_width_pt: f64,
        page_height_pt: f64,
        dpi: u32,
        coord_origin: CoordOrigin,
    ) -> Result<Self> {
        let w = check_pos_finite(page_width_pt, "page_width_pt")?;
        let h = check_pos_finite(page_height_pt, "page_height_pt")?;
        if !(36..=2400).contains(&dpi) {
            return Err(Error::RasterError {
                detail: format!("dpi must be in 36..=2400, got {dpi}"),
            });
        }
        Ok(Self {
            page_width_pt: w,
            page_height_pt: h,
            dpi,
            coord_origin,
        })
    }

    fn pt_to_px(&self, x_pt: f64, y_pt: f64) -> (f64, f64) {
        let dpi_f = f64::from(self.dpi);
        let px = (x_pt * dpi_f) / 72.0;
        let py = match self.coord_origin {
            CoordOrigin::TopLeft => (y_pt * dpi_f) / 72.0,
            CoordOrigin::BottomLeft => ((self.page_height_pt - y_pt) * dpi_f) / 72.0,
        };
        (px, py)
    }

    fn px_to_pt(&self, px: f64, py: f64) -> (f64, f64) {
        let dpi_f = f64::from(self.dpi);
        let x_pt = (px * 72.0) / dpi_f;
        let y_pt = match self.coord_origin {
            CoordOrigin::TopLeft => (py * 72.0) / dpi_f,
            CoordOrigin::BottomLeft => self.page_height_pt - (py * 72.0) / dpi_f,
        };
        (x_pt, y_pt)
    }
}

/// Render a sequence of [`SceneOp`]s onto an [`RgbSurface`] using analytic coverage and winding samples.
pub fn render_scene_rgb(
    viewport: PageViewport,
    background: [u8; 3],
    ops: &[SceneOp],
    fuel: &mut Fuel,
) -> Result<RgbSurface> {
    let mut surface = RgbSurface::from_page_pt(
        viewport.page_width_pt,
        viewport.page_height_pt,
        viewport.dpi,
        background,
        fuel,
    )?;
    let width = surface.width as usize;
    let height = surface.height as usize;
    let mut target = TargetKind::Rgb(&mut surface);
    render_ops_onto(viewport, width, height, ops, &mut target, fuel)?;
    Ok(surface)
}

/// Render a sequence of [`SceneOp`]s onto a multi-plate [`PlateSurface`] using analytic coverage and winding samples.
pub fn render_scene_plates(
    viewport: PageViewport,
    plate_names: Vec<String>,
    background: &[u8],
    ops: &[SceneOp],
    fuel: &mut Fuel,
) -> Result<PlateSurface> {
    let mut surface = PlateSurface::from_page_pt(
        viewport.page_width_pt,
        viewport.page_height_pt,
        viewport.dpi,
        plate_names,
        background,
        fuel,
    )?;
    let width = surface.width as usize;
    let height = surface.height as usize;
    let mut target = TargetKind::Plates(&mut surface);
    render_ops_onto(viewport, width, height, ops, &mut target, fuel)?;
    Ok(surface)
}

enum TargetKind<'a> {
    Rgb(&'a mut RgbSurface),
    Plates(&'a mut PlateSurface),
}

impl TargetKind<'_> {
    fn channels(&self) -> usize {
        match self {
            Self::Rgb(_) => 3,
            Self::Plates(p) => p.plates.len(),
        }
    }

    fn blend_pixel(&mut self, x: usize, y: usize, color: &[u8], cov: f64) {
        if cov <= 0.0 {
            return;
        }
        let a = cov.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        match self {
            Self::Rgb(s) => {
                let off = (y * s.width as usize + x) * 3;
                for (c, &value) in color[..3].iter().enumerate() {
                    let dst = f64::from(s.data[off + c]);
                    let src = f64::from(value);
                    s.data[off + c] = (dst * inv + src * a).round().clamp(0.0, 255.0) as u8;
                }
            }
            Self::Plates(s) => {
                let off = y * s.width as usize + x;
                for (p_idx, plate) in s.plates.iter_mut().enumerate() {
                    let dst = f64::from(plate[off]);
                    let src = f64::from(color[p_idx]);
                    plate[off] = (dst * inv + src * a).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

fn render_ops_onto(
    viewport: PageViewport,
    width: usize,
    height: usize,
    ops: &[SceneOp],
    target: &mut TargetKind<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let px_total = checked_pixel_bytes(width as u32, height as u32, 1)?;
    let mut clip_stack: BoundedVec<Vec<u8>> = BoundedVec::new();
    let channels = target.channels();

    for op in ops {
        fuel.step(1)?;
        match op {
            SceneOp::FillPath {
                cmds,
                rule,
                color,
                alpha,
                transform,
            } => {
                check_color_alpha(color, *alpha, channels)?;
                let edges = flatten_path_to_edges(cmds, *transform, viewport, fuel)?;
                let active_clip = clip_stack.last().map(Vec::as_slice);
                let paint = PaintStyle {
                    stroke: false,
                    rule: *rule,
                    clip_mask: active_clip,
                    color,
                    alpha: *alpha,
                };
                rasterize_edges_onto(&edges, width, height, paint, target, fuel)?;
            }
            SceneOp::StrokePath {
                cmds,
                stroke_width_pt,
                line_cap,
                line_join,
                miter_limit,
                color,
                alpha,
                transform,
            } => {
                check_color_alpha(color, *alpha, channels)?;
                if !stroke_width_pt.is_finite() || *stroke_width_pt < 0.0 {
                    return Err(Error::RasterError {
                        detail: "stroke_width_pt must be finite and >= 0.0".to_string(),
                    });
                }
                if !miter_limit.is_finite() || *miter_limit < 1.0 {
                    return Err(Error::RasterError {
                        detail: format!("miter_limit must be finite and >= 1.0, got {miter_limit}"),
                    });
                }
                let ribbon_edges = if *stroke_width_pt == 0.0 {
                    let subpaths = flatten_path_subpaths_mapped(
                        cmds,
                        FLATNESS_TOL_PX,
                        |p| map_pt_checked(p, *transform, viewport),
                        fuel,
                    )?;
                    let style = StrokeExpandStyle {
                        half_width: 0.5,
                        px_radius: 0.5,
                        line_cap: *line_cap,
                        line_join: *line_join,
                        miter_limit: *miter_limit,
                    };
                    expand_stroke_to_edges(&subpaths, style, check_coord_pair, fuel)?
                } else {
                    let [a, b, c, d] = transform.linear();
                    let max_scale = hypot(a, b).max(hypot(c, d)) * (f64::from(viewport.dpi) / 72.0);
                    let user_tol =
                        (FLATNESS_TOL_PX / max_scale.max(1e-6)).clamp(1e-6, FLATNESS_TOL_PX);
                    let subpaths = flatten_path_subpaths_mapped(
                        cmds,
                        user_tol,
                        |p| check_coord_pair((p.x(), p.y())),
                        fuel,
                    )?;
                    let hw = 0.5 * *stroke_width_pt;
                    let style = StrokeExpandStyle {
                        half_width: hw,
                        px_radius: hw * max_scale,
                        line_cap: *line_cap,
                        line_join: *line_join,
                        miter_limit: *miter_limit,
                    };
                    expand_stroke_to_edges(
                        &subpaths,
                        style,
                        |q| {
                            let (tx, ty) = transform.apply(q.0, q.1);
                            check_coord_pair(viewport.pt_to_px(tx, ty))
                        },
                        fuel,
                    )?
                };
                let active_clip = clip_stack.last().map(Vec::as_slice);
                let paint = PaintStyle {
                    stroke: true,
                    rule: ClipRule::NonZero,
                    clip_mask: active_clip,
                    color,
                    alpha: *alpha,
                };
                rasterize_edges_onto(&ribbon_edges, width, height, paint, target, fuel)?;
            }
            SceneOp::GlyphBox {
                bbox_pt,
                color,
                alpha,
                transform,
            } => {
                check_color_alpha(color, *alpha, channels)?;
                let cmds = bbox_to_rect_cmds(*bbox_pt)?;
                let edges = flatten_path_to_edges(&cmds, *transform, viewport, fuel)?;
                let active_clip = clip_stack.last().map(Vec::as_slice);
                let paint = PaintStyle {
                    stroke: false,
                    rule: ClipRule::NonZero,
                    clip_mask: active_clip,
                    color,
                    alpha: *alpha,
                };
                rasterize_edges_onto(&edges, width, height, paint, target, fuel)?;
            }
            SceneOp::RasterBlit {
                bbox_pt,
                transform,
                src_width,
                src_height,
                src_channels,
                pixels,
            } => {
                if *src_width == 0 || *src_height == 0 {
                    return Err(Error::RasterError {
                        detail: "source raster dimensions must be >= 1".to_string(),
                    });
                }
                if *src_channels != channels {
                    return Err(Error::RasterError {
                        detail: format!(
                            "source raster channels ({src_channels}) disagrees with target ({channels})"
                        ),
                    });
                }
                let expected_len = checked_pixel_bytes(*src_width, *src_height, *src_channels)?;
                if pixels.len() != expected_len {
                    return Err(Error::RasterError {
                        detail: format!(
                            "source raster byte length {} disagrees with expected {expected_len}",
                            pixels.len()
                        ),
                    });
                }
                let active_clip = clip_stack.last().map(Vec::as_slice);
                let blit = BlitRequest {
                    viewport,
                    width,
                    height,
                    bbox_pt: *bbox_pt,
                    transform: *transform,
                    src_w: *src_width,
                    src_h: *src_height,
                    channels: *src_channels,
                    src_pixels: pixels,
                    clip_mask: active_clip,
                };
                blit_raster_image(&blit, target, fuel)?;
            }
            SceneOp::PushClip {
                cmds,
                rule,
                transform,
            } => {
                let edges = flatten_path_to_edges(cmds, *transform, viewport, fuel)?;
                let mut mask = alloc_zeroed_bounded(px_total, fuel)?;
                let parent = clip_stack.last().map(Vec::as_slice);
                rasterize_edges_to_mask(&edges, width, height, *rule, parent, &mut mask, fuel)?;
                clip_stack.push(mask, fuel)?;
            }
            SceneOp::PopClip => {
                if clip_stack.pop().is_none() {
                    return Err(Error::RasterError {
                        detail: "PopClip called with empty clip stack".to_string(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn check_coord_pair(pt: (f64, f64)) -> Result<(f64, f64)> {
    if !pt.0.is_finite()
        || !pt.1.is_finite()
        || pt.0.abs() > MAX_RASTER_COORD
        || pt.1.abs() > MAX_RASTER_COORD
    {
        return Err(Error::RasterError {
            detail: format!(
                "coordinate ({}, {}) exceeds raster limit {MAX_RASTER_COORD}",
                pt.0, pt.1
            ),
        });
    }
    Ok(pt)
}

fn map_pt_checked(p: Point2D, transform: Matrix2D, viewport: PageViewport) -> Result<(f64, f64)> {
    check_coord_pair((p.x(), p.y()))?;
    let (tx, ty) = transform.apply(p.x(), p.y());
    check_coord_pair(viewport.pt_to_px(tx, ty))
}

fn check_color_alpha(color: &[u8], alpha: f64, expected_channels: usize) -> Result<()> {
    if color.len() != expected_channels {
        return Err(Error::RasterError {
            detail: format!(
                "color channel count {} disagrees with target channel count {expected_channels}",
                color.len()
            ),
        });
    }
    if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
        return Err(Error::RasterError {
            detail: format!("alpha must be finite in [0.0, 1.0], got {alpha}"),
        });
    }
    Ok(())
}

fn bbox_to_rect_cmds(b: Bbox) -> Result<[PathCmd; 5]> {
    Ok([
        PathCmd::MoveTo(Point2D::new(b.x0(), b.y0())?),
        PathCmd::LineTo(Point2D::new(b.x1(), b.y0())?),
        PathCmd::LineTo(Point2D::new(b.x1(), b.y1())?),
        PathCmd::LineTo(Point2D::new(b.x0(), b.y1())?),
        PathCmd::Close,
    ])
}

#[derive(Debug, Clone, Copy)]
struct Edge {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

struct Subpath {
    pts: Vec<(f64, f64)>,
    closed: bool,
}

const FLATNESS_TOL_PX: f64 = 0.05;
const MAX_BEZIER_DEPTH: u8 = 12;

fn flatten_path_subpaths_mapped<F>(
    cmds: &[PathCmd],
    flat_tol: f64,
    map_pt: F,
    fuel: &mut Fuel,
) -> Result<Vec<Subpath>>
where
    F: Fn(Point2D) -> Result<(f64, f64)>,
{
    let mut subpaths: BoundedVec<Subpath> = BoundedVec::new();
    let mut current: BoundedVec<(f64, f64)> = BoundedVec::new();
    let mut cur_pt: Option<(f64, f64)> = None;
    let mut start_pt: Option<(f64, f64)> = None;

    for &cmd in cmds {
        fuel.step(1)?;
        match cmd {
            PathCmd::MoveTo(p) => {
                if !current.is_empty() {
                    let pts = core::mem::take(&mut current).into_vec();
                    subpaths.push(Subpath { pts, closed: false }, fuel)?;
                }
                let q = map_pt(p)?;
                current.push(q, fuel)?;
                cur_pt = Some(q);
                start_pt = Some(q);
            }
            PathCmd::LineTo(p) => {
                let q = map_pt(p)?;
                if current.is_empty() {
                    if let Some(prev) = cur_pt {
                        current.push(prev, fuel)?;
                        start_pt = Some(prev);
                    } else {
                        start_pt = Some(q);
                    }
                }
                current.push(q, fuel)?;
                cur_pt = Some(q);
            }
            PathCmd::QuadTo(c, p) => {
                let p1 = map_pt(c)?;
                let p2 = map_pt(p)?;
                let p0 = cur_pt.unwrap_or(p1);
                if current.is_empty() {
                    current.push(p0, fuel)?;
                    start_pt = Some(p0);
                }
                flatten_quad(p0, p1, p2, 0, flat_tol, &mut current, fuel)?;
                cur_pt = Some(p2);
            }
            PathCmd::CubicTo(c1, c2, p) => {
                let p1 = map_pt(c1)?;
                let p2 = map_pt(c2)?;
                let p3 = map_pt(p)?;
                let p0 = cur_pt.unwrap_or(p1);
                if current.is_empty() {
                    current.push(p0, fuel)?;
                    start_pt = Some(p0);
                }
                flatten_cubic([p0, p1, p2, p3], 0, flat_tol, &mut current, fuel)?;
                cur_pt = Some(p3);
            }
            PathCmd::Close => {
                if !current.is_empty() {
                    if let (Some(first), Some(last)) = (start_pt, cur_pt)
                        && (first.0 != last.0 || first.1 != last.1)
                    {
                        current.push(first, fuel)?;
                    }
                    let pts = core::mem::take(&mut current).into_vec();
                    subpaths.push(Subpath { pts, closed: true }, fuel)?;
                }
                cur_pt = start_pt;
            }
        }
    }
    if !current.is_empty() {
        subpaths.push(
            Subpath {
                pts: current.into_vec(),
                closed: false,
            },
            fuel,
        )?;
    }
    Ok(subpaths.into_vec())
}

fn flatten_quad(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    depth: u8,
    flat_tol: f64,
    out: &mut BoundedVec<(f64, f64)>,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(1)?;
    let mx = 0.5 * (p0.0 + p2.0);
    let my = 0.5 * (p0.1 + p2.1);
    let err = hypot(p1.0 - mx, p1.1 - my);
    if err <= flat_tol || depth >= MAX_BEZIER_DEPTH {
        out.push(p2, fuel)?;
        return Ok(());
    }
    let q0 = (0.5 * (p0.0 + p1.0), 0.5 * (p0.1 + p1.1));
    let q1 = (0.5 * (p1.0 + p2.0), 0.5 * (p1.1 + p2.1));
    let mid = (0.5 * (q0.0 + q1.0), 0.5 * (q0.1 + q1.1));
    flatten_quad(p0, q0, mid, depth + 1, flat_tol, out, fuel)?;
    flatten_quad(mid, q1, p2, depth + 1, flat_tol, out, fuel)
}

fn dist_point_to_segment(q: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-24 {
        return hypot(q.0 - a.0, q.1 - a.1);
    }
    let t = (((q.0 - a.0) * dx + (q.1 - a.1) * dy) / len2).clamp(0.0, 1.0);
    let px = a.0 + t * dx;
    let py = a.1 + t * dy;
    hypot(q.0 - px, q.1 - py)
}

fn flatten_cubic(
    pts: [(f64, f64); 4],
    depth: u8,
    flat_tol: f64,
    out: &mut BoundedVec<(f64, f64)>,
    fuel: &mut Fuel,
) -> Result<()> {
    fuel.step(1)?;
    let [p0, p1, p2, p3] = pts;
    let d1 = dist_point_to_segment(p1, p0, p3);
    let d2 = dist_point_to_segment(p2, p0, p3);
    let flat = d1.max(d2);
    if flat <= flat_tol || depth >= MAX_BEZIER_DEPTH {
        out.push(p3, fuel)?;
        return Ok(());
    }
    let m01 = (0.5 * (p0.0 + p1.0), 0.5 * (p0.1 + p1.1));
    let m12 = (0.5 * (p1.0 + p2.0), 0.5 * (p1.1 + p2.1));
    let m23 = (0.5 * (p2.0 + p3.0), 0.5 * (p2.1 + p3.1));
    let m012 = (0.5 * (m01.0 + m12.0), 0.5 * (m01.1 + m12.1));
    let m123 = (0.5 * (m12.0 + m23.0), 0.5 * (m12.1 + m23.1));
    let mid = (0.5 * (m012.0 + m123.0), 0.5 * (m012.1 + m123.1));
    flatten_cubic([p0, m01, m012, mid], depth + 1, flat_tol, out, fuel)?;
    flatten_cubic([mid, m123, m23, p3], depth + 1, flat_tol, out, fuel)
}

fn flatten_path_to_edges(
    cmds: &[PathCmd],
    transform: Matrix2D,
    viewport: PageViewport,
    fuel: &mut Fuel,
) -> Result<Vec<Edge>> {
    let subpaths = flatten_path_subpaths_mapped(
        cmds,
        FLATNESS_TOL_PX,
        |p| map_pt_checked(p, transform, viewport),
        fuel,
    )?;
    let mut edges: BoundedVec<Edge> = BoundedVec::new();
    for sp in subpaths {
        if sp.pts.len() < 2 {
            continue;
        }
        for w in sp.pts.windows(2) {
            if w[0].1 != w[1].1 {
                edges.push(
                    Edge {
                        x0: w[0].0,
                        y0: w[0].1,
                        x1: w[1].0,
                        y1: w[1].1,
                    },
                    fuel,
                )?;
            }
        }
        let first = sp.pts[0];
        let last = sp.pts[sp.pts.len() - 1];
        if first.1 != last.1 {
            edges.push(
                Edge {
                    x0: last.0,
                    y0: last.1,
                    x1: first.0,
                    y1: first.1,
                },
                fuel,
            )?;
        }
    }
    Ok(edges.into_vec())
}

#[derive(Clone, Copy)]
struct StrokeExpandStyle {
    half_width: f64,
    px_radius: f64,
    line_cap: LineCap,
    line_join: LineJoin,
    miter_limit: f64,
}

fn round_sides_for_radius(px_radius: f64) -> usize {
    let r = px_radius.max(0.5);
    ((sqrt(r) * 16.0).ceil() as usize).clamp(16, 256)
}

fn expand_stroke_to_edges<F>(
    subpaths: &[Subpath],
    style: StrokeExpandStyle,
    map_out: F,
    fuel: &mut Fuel,
) -> Result<Vec<Edge>>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    let hw = style.half_width;
    let sides = round_sides_for_radius(style.px_radius);
    let mut edges: BoundedVec<Edge> = BoundedVec::new();

    for sp in subpaths {
        if sp.pts.is_empty() {
            continue;
        }
        let had_motion = sp.pts.len() >= 2 || sp.closed;

        let mut clean: BoundedVec<(f64, f64)> = BoundedVec::new();
        for &pt in &sp.pts {
            fuel.step(1)?;
            let keep = match clean.last() {
                None => true,
                Some(&prev) => hypot(pt.0 - prev.0, pt.1 - prev.1) > 1e-12,
            };
            if keep {
                clean.push(pt, fuel)?;
            }
        }
        if sp.closed && clean.len() > 1 {
            let first = clean[0];
            let last = clean[clean.len() - 1];
            if hypot(last.0 - first.0, last.1 - first.1) <= 1e-12 {
                let _ = clean.pop();
            }
        }

        if clean.len() == 1 {
            if had_motion {
                let c = clean[0];
                match style.line_cap {
                    LineCap::Round => {
                        push_disk_mapped(c, hw, sides, &map_out, &mut edges, fuel)?;
                    }
                    LineCap::Square => {
                        let sq = [
                            (c.0 - hw, c.1 - hw),
                            (c.0 + hw, c.1 - hw),
                            (c.0 + hw, c.1 + hw),
                            (c.0 - hw, c.1 + hw),
                        ];
                        push_ccw_polygon_mapped(&sq, &map_out, &mut edges, fuel)?;
                    }
                    LineCap::Butt => {}
                }
            }
            continue;
        }

        let seg_count = if sp.closed {
            clean.len()
        } else {
            clean.len() - 1
        };
        let mut tangents: BoundedVec<(f64, f64)> = BoundedVec::new();
        tangents.try_reserve_exact(seg_count, fuel)?;
        for i in 0..seg_count {
            let p0 = clean[i];
            let p1 = clean[(i + 1) % clean.len()];
            let dx = p1.0 - p0.0;
            let dy = p1.1 - p0.1;
            let len = hypot(dx, dy);
            tangents.push((dx / len, dy / len), fuel)?;
        }

        for i in 0..seg_count {
            fuel.step(1)?;
            let p0 = clean[i];
            let p1 = clean[(i + 1) % clean.len()];
            let (tx, ty) = tangents[i];
            let nx = -ty * hw;
            let ny = tx * hw;

            let mut a = p0;
            let mut b = p1;
            if !sp.closed && style.line_cap == LineCap::Square {
                if i == 0 {
                    a = (p0.0 - tx * hw, p0.1 - ty * hw);
                }
                if i + 1 == seg_count {
                    b = (p1.0 + tx * hw, p1.1 + ty * hw);
                }
            }

            let quad = [
                (a.0 + nx, a.1 + ny),
                (b.0 + nx, b.1 + ny),
                (b.0 - nx, b.1 - ny),
                (a.0 - nx, a.1 - ny),
            ];
            push_ccw_polygon_mapped(&quad, &map_out, &mut edges, fuel)?;

            if !sp.closed && style.line_cap == LineCap::Round {
                if i == 0 {
                    push_disk_mapped(p0, hw, sides, &map_out, &mut edges, fuel)?;
                }
                if i + 1 == seg_count {
                    push_disk_mapped(p1, hw, sides, &map_out, &mut edges, fuel)?;
                }
            }

            let has_join = i + 1 < seg_count || sp.closed;
            if has_join {
                let next_i = (i + 1) % seg_count;
                let t0 = tangents[i];
                let t1 = tangents[next_i];
                emit_join(
                    JoinCorner { vertex: p1, t0, t1 },
                    style,
                    sides,
                    &map_out,
                    &mut edges,
                    fuel,
                )?;
            }
        }
    }
    Ok(edges.into_vec())
}

#[derive(Debug, Clone, Copy)]
struct JoinCorner {
    vertex: (f64, f64),
    t0: (f64, f64),
    t1: (f64, f64),
}

fn emit_join<F>(
    corner: JoinCorner,
    style: StrokeExpandStyle,
    sides: usize,
    map_out: &F,
    edges: &mut BoundedVec<Edge>,
    fuel: &mut Fuel,
) -> Result<()>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    let JoinCorner { vertex: v, t0, t1 } = corner;
    let hw = style.half_width;
    let cross = t0.0 * t1.1 - t0.1 * t1.0;
    let dot = t0.0 * t1.0 + t0.1 * t1.1;

    if cross.abs() <= 1e-12 {
        if dot < 0.0 && style.line_join == LineJoin::Round {
            push_disk_mapped(v, hw, sides, map_out, edges, fuel)?;
        }
        return Ok(());
    }

    let sign = if cross > 0.0 { -1.0 } else { 1.0 };
    let o0 = (sign * (-t0.1) * hw, sign * t0.0 * hw);
    let o1 = (sign * (-t1.1) * hw, sign * t1.0 * hw);
    let p0 = (v.0 + o0.0, v.1 + o0.1);
    let p1 = (v.0 + o1.0, v.1 + o1.1);

    match style.line_join {
        LineJoin::Bevel => {
            push_ccw_polygon_mapped(&[v, p0, p1], map_out, edges, fuel)?;
        }
        LineJoin::Miter => {
            let s = ((o1.0 - o0.0) * t1.1 - (o1.1 - o0.1) * t1.0) / cross;
            let miter = (p0.0 + s * t0.0, p0.1 + s * t0.1);
            let miter_len = hypot(miter.0 - v.0, miter.1 - v.1);
            if miter_len.is_finite() && miter_len <= style.miter_limit * hw + 1e-9 {
                push_ccw_polygon_mapped(&[v, p0, miter, p1], map_out, edges, fuel)?;
            } else {
                push_ccw_polygon_mapped(&[v, p0, p1], map_out, edges, fuel)?;
            }
        }
        LineJoin::Round => {
            let ang0 = atan2(o0.1, o0.0);
            let ang1 = atan2(o1.1, o1.0);
            let mut delta = ang1 - ang0;
            if cross > 0.0 {
                while delta <= 0.0 {
                    delta += TAU;
                }
            } else {
                while delta >= 0.0 {
                    delta -= TAU;
                }
            }
            let arc_steps = ((delta.abs() / TAU) * sides as f64).ceil().max(2.0) as usize;
            let mut prev = p0;
            for step in 1..=arc_steps {
                fuel.step(1)?;
                let next = if step == arc_steps {
                    p1
                } else {
                    let ang = ang0 + delta * (step as f64 / arc_steps as f64);
                    let (sa, ca) = sin_cos(ang);
                    (v.0 + hw * ca, v.1 + hw * sa)
                };
                push_ccw_polygon_mapped(&[v, prev, next], map_out, edges, fuel)?;
                prev = next;
            }
        }
    }
    Ok(())
}

fn push_ccw_polygon_mapped<F>(
    pts: &[(f64, f64)],
    map_out: &F,
    edges: &mut BoundedVec<Edge>,
    fuel: &mut Fuel,
) -> Result<()>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    if pts.len() < 3 {
        return Ok(());
    }
    let mut mapped: BoundedVec<(f64, f64)> = BoundedVec::new();
    mapped.try_reserve_exact(pts.len(), fuel)?;
    for &p in pts {
        mapped.push(map_out(p)?, fuel)?;
    }

    let mut area2 = 0.0f64;
    for i in 0..mapped.len() {
        let a = mapped[i];
        let b = mapped[(i + 1) % mapped.len()];
        area2 += a.0 * b.1 - b.0 * a.1;
    }
    if area2.abs() <= 1e-18 {
        return Ok(());
    }
    let reverse = area2 < 0.0;
    for i in 0..mapped.len() {
        let (a, b) = if reverse {
            (mapped[(i + 1) % mapped.len()], mapped[i])
        } else {
            (mapped[i], mapped[(i + 1) % mapped.len()])
        };
        if a.1 != b.1 {
            edges.push(
                Edge {
                    x0: a.0,
                    y0: a.1,
                    x1: b.0,
                    y1: b.1,
                },
                fuel,
            )?;
        }
    }
    Ok(())
}

fn push_disk_mapped<F>(
    center: (f64, f64),
    radius: f64,
    sides: usize,
    map_out: &F,
    edges: &mut BoundedVec<Edge>,
    fuel: &mut Fuel,
) -> Result<()>
where
    F: Fn((f64, f64)) -> Result<(f64, f64)>,
{
    let n = sides.clamp(8, 256);
    let mut poly: BoundedVec<(f64, f64)> = BoundedVec::new();
    poly.try_reserve_exact(n, fuel)?;
    let step = TAU / n as f64;
    for i in 0..n {
        let ang = i as f64 * step;
        let (sa, ca) = sin_cos(ang);
        poly.push((center.0 + radius * ca, center.1 + radius * sa), fuel)?;
    }
    push_ccw_polygon_mapped(&poly, map_out, edges, fuel)
}

#[derive(Debug, Clone, Copy)]
struct RowSpanEdge {
    row: u32,
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
}

fn clip_edges_to_rows(
    edges: &[Edge],
    height: usize,
    fuel: &mut Fuel,
) -> Result<BoundedVec<RowSpanEdge>> {
    let h_f = height as f64;
    let mut spans: BoundedVec<RowSpanEdge> = BoundedVec::new();
    for &e in edges {
        fuel.step(1)?;
        let (top_x, top_y, bot_x, bot_y, downward) = if e.y1 >= e.y0 {
            (e.x0, e.y0, e.x1, e.y1, true)
        } else {
            (e.x1, e.y1, e.x0, e.y0, false)
        };
        let dy_full = bot_y - top_y;
        if bot_y <= 0.0 || top_y >= h_f || dy_full <= 1e-15 {
            continue;
        }
        let clipped_lo = top_y.max(0.0);
        let clipped_hi = bot_y.min(h_f);
        let first_row = clipped_lo.floor() as usize;
        let last_row = ((clipped_hi - 1e-12).floor().max(0.0) as usize).min(height - 1);
        let dx_full = bot_x - top_x;
        let is_vertical = dx_full == 0.0;

        for row in first_row..=last_row {
            let r0 = row as f64;
            let r1 = (row + 1) as f64;
            let ya = top_y.max(r0);
            let yb = bot_y.min(r1);
            if yb - ya <= 1e-15 {
                continue;
            }
            let (xa, xb) = if is_vertical {
                (top_x, top_x)
            } else {
                let ta = (ya - top_y) / dy_full;
                let tb = (yb - top_y) / dy_full;
                (top_x + dx_full * ta, top_x + dx_full * tb)
            };
            let (ax, ay, bx, by) = if downward {
                (xa, ya, xb, yb)
            } else {
                (xb, yb, xa, ya)
            };
            spans.push(
                RowSpanEdge {
                    row: row as u32,
                    ax,
                    ay,
                    bx,
                    by,
                },
                fuel,
            )?;
        }
    }
    if spans.len() > 1 {
        charge_sort_steps(spans.len(), fuel)?;
        spans.sort_unstable_by_key(|s| s.row);
    }
    Ok(spans)
}

#[inline]
fn winding_is_inside(w: i32, rule: ClipRule) -> bool {
    match rule {
        ClipRule::NonZero => w != 0,
        ClipRule::EvenOdd => (w & 1) != 0,
    }
}

fn charge_row_span_columns(row_spans: &[RowSpanEdge], width: usize, fuel: &mut Fuel) -> Result<()> {
    let w_f = width as f64;
    for &span in row_spans {
        let x_lo = span.ax.min(span.bx).max(0.0);
        let x_hi = span.ax.max(span.bx).min(w_f);
        if x_hi > x_lo {
            let first_col = (x_lo.floor() as usize).min(width - 1);
            let last_col = ((x_hi - 1e-12).floor().max(0.0) as usize).min(width - 1);
            fuel.step(last_col.saturating_sub(first_col) + 1)?;
        } else {
            fuel.step(1)?;
        }
    }
    Ok(())
}

struct RowScratch {
    cov: BoundedVec<f64>,
    diff: BoundedVec<f64>,
    area: BoundedVec<f64>,
    winding: BoundedVec<f64>,
    edge_hits: BoundedVec<u16>,
}

impl RowScratch {
    fn new(width: usize, fuel: &mut Fuel) -> Result<Self> {
        let mut cov = BoundedVec::new();
        cov.try_reserve_exact(width, fuel)?;
        let mut diff = BoundedVec::new();
        diff.try_reserve_exact(width + 1, fuel)?;
        let mut area = BoundedVec::new();
        area.try_reserve_exact(width, fuel)?;
        let mut winding = BoundedVec::new();
        winding.try_reserve_exact(width, fuel)?;
        let mut edge_hits = BoundedVec::new();
        edge_hits.try_reserve_exact(width, fuel)?;
        for _ in 0..width {
            cov.push(0.0, fuel)?;
            diff.push(0.0, fuel)?;
            area.push(0.0, fuel)?;
            winding.push(0.0, fuel)?;
            edge_hits.push(0, fuel)?;
        }
        diff.push(0.0, fuel)?;
        Ok(Self {
            cov,
            diff,
            area,
            winding,
            edge_hits,
        })
    }
}

fn try_fast_single_edge_row(
    row: usize,
    row_spans: &[RowSpanEdge],
    width: usize,
    rule: ClipRule,
    scratch: &mut RowScratch,
) -> bool {
    let row_f = row as f64;
    let w_f = width as f64;
    for &s in row_spans {
        let y_lo = s.ay.min(s.by);
        let y_hi = s.ay.max(s.by);
        if y_lo > row_f + 1e-12 || y_hi < row_f + 1.0 - 1e-12 {
            return false;
        }
    }

    scratch.area.fill(0.0);
    scratch.winding.fill(0.0);
    scratch.edge_hits.fill(0);

    for &span in row_spans {
        let dy = span.by - span.ay;
        let dx = span.bx - span.ax;
        if dx.abs() <= 1e-15 {
            if span.ax <= 0.0 {
                scratch.winding[0] += dy;
            } else if span.ax < w_f {
                let px = span.ax.floor() as usize;
                scratch.edge_hits[px] = scratch.edge_hits[px].saturating_add(1);
                if scratch.edge_hits[px] > 1 {
                    return false;
                }
                let frac = (span.ax - px as f64).clamp(0.0, 1.0);
                scratch.area[px] += dy * (1.0 - frac);
                if px + 1 < width {
                    scratch.winding[px + 1] += dy;
                }
            }
            continue;
        }
        if span.ax <= 0.0 && span.bx <= 0.0 {
            scratch.winding[0] += dy;
            continue;
        }
        if span.ax >= w_f && span.bx >= w_f {
            continue;
        }
        if span.ax < 0.0 && span.bx > 0.0 {
            let t_zero = -span.ax / dx;
            scratch.winding[0] += dy * t_zero;
        } else if span.ax > 0.0 && span.bx < 0.0 {
            let t_zero = -span.ax / dx;
            scratch.winding[0] += dy * (1.0 - t_zero);
        }
        let x_lo = span.ax.min(span.bx).max(0.0);
        let x_hi = span.ax.max(span.bx).min(w_f);
        if x_hi <= x_lo {
            continue;
        }
        let first_col = (x_lo.floor() as usize).min(width - 1);
        let last_col = ((x_hi - 1e-12).floor().max(0.0) as usize).min(width - 1);
        let inv_dx = 1.0 / dx;
        for col in first_col..=last_col {
            scratch.edge_hits[col] = scratch.edge_hits[col].saturating_add(1);
            if scratch.edge_hits[col] > 1 {
                return false;
            }
            let c0 = col as f64;
            let c1 = (col + 1) as f64;
            let t0 = ((c0 - span.ax) * inv_dx).clamp(0.0, 1.0);
            let t1 = ((c1 - span.ax) * inv_dx).clamp(0.0, 1.0);
            let (ta, tb) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
            let sdy = dy * (tb - ta);
            if sdy.abs() <= 1e-15 {
                continue;
            }
            let sx0 = span.ax + dx * ta;
            let sx1 = span.ax + dx * tb;
            let mid_x = (0.5 * (sx0 + sx1) - c0).clamp(0.0, 1.0);
            scratch.area[col] += sdy * (1.0 - mid_x);
            if col + 1 < width {
                scratch.winding[col + 1] += sdy;
            }
        }
    }

    let mut acc = 0.0f64;
    for x in 0..width {
        acc += scratch.winding[x];
        if scratch.edge_hits[x] == 0 {
            let w_int = acc.round() as i32;
            scratch.cov[x] = if winding_is_inside(w_int, rule) {
                1.0
            } else {
                0.0
            };
        } else {
            let val = acc + scratch.area[x];
            let next_acc = if x + 1 < width {
                acc + scratch.winding[x + 1]
            } else {
                acc
            };
            if acc.abs() > 1.0 + 1e-9 || next_acc.abs() > 1.0 + 1e-9 || acc * next_acc < -1e-9 {
                return false;
            }
            scratch.cov[x] = match rule {
                ClipRule::NonZero => val.abs().clamp(0.0, 1.0),
                ClipRule::EvenOdd => {
                    let w = val.abs();
                    let w = w - 2.0 * (w * 0.5).floor();
                    if w > 1.0 { 2.0 - w } else { w }.clamp(0.0, 1.0)
                }
            };
        }
    }
    true
}

fn compute_row_coverage(
    row: usize,
    row_spans: &[RowSpanEdge],
    width: usize,
    rule: ClipRule,
    scratch: &mut RowScratch,
    fuel: &mut Fuel,
) -> Result<()> {
    charge_row_span_columns(row_spans, width, fuel)?;
    fuel.step(width)?;

    if try_fast_single_edge_row(row, row_spans, width, rule, scratch) {
        return Ok(());
    }

    let row_f = row as f64;
    let w_f = width as f64;
    let mut y_breaks: BoundedVec<f64> = BoundedVec::new();
    y_breaks.push(row_f, fuel)?;
    y_breaks.push(row_f + 1.0, fuel)?;
    for &s in row_spans {
        y_breaks.push(s.ay.clamp(row_f, row_f + 1.0), fuel)?;
        y_breaks.push(s.by.clamp(row_f, row_f + 1.0), fuel)?;
    }
    charge_sort_steps(y_breaks.len(), fuel)?;
    y_breaks.sort_unstable_by(|a, b| a.total_cmp(b));

    let mut uniq_y: BoundedVec<f64> = BoundedVec::new();
    for &y in y_breaks.iter() {
        if uniq_y.last().is_none_or(|&prev| (y - prev) > 1e-12) {
            uniq_y.push(y, fuel)?;
        }
    }

    let mut sub_ys: BoundedVec<f64> = BoundedVec::new();
    let mut sub_ws: BoundedVec<f64> = BoundedVec::new();
    if uniq_y.len() <= 65 {
        let slab_count = uniq_y.len().saturating_sub(1).max(1);
        let sloped_sub = (64 / slab_count).clamp(4, 16);
        for w in uniq_y.windows(2) {
            let ya = w[0];
            let yb = w[1];
            let h = yb - ya;
            if h <= 1e-15 {
                continue;
            }
            let mid = 0.5 * (ya + yb);
            let has_sloped = row_spans.iter().any(|s| {
                let lo = s.ay.min(s.by);
                let hi = s.ay.max(s.by);
                lo < mid && mid < hi && (s.bx - s.ax).abs() > 1e-12
            });
            if !has_sloped {
                sub_ys.push(mid, fuel)?;
                sub_ws.push(h, fuel)?;
            } else {
                let step = h / sloped_sub as f64;
                for k in 0..sloped_sub {
                    sub_ys.push(ya + (k as f64 + 0.5) * step, fuel)?;
                    sub_ws.push(step, fuel)?;
                }
            }
        }
    } else {
        const UNIFORM_SUBS: usize = 64;
        let step = 1.0 / UNIFORM_SUBS as f64;
        for k in 0..UNIFORM_SUBS {
            sub_ys.push(row_f + (k as f64 + 0.5) * step, fuel)?;
            sub_ws.push(step, fuel)?;
        }
    }

    let mut crossings: BoundedVec<(u16, f64, i32)> = BoundedVec::new();
    for &sp in row_spans {
        let (y_min, y_max, dir) = if sp.by > sp.ay {
            (sp.ay, sp.by, 1i32)
        } else {
            (sp.by, sp.ay, -1i32)
        };
        let s_lo = sub_ys.partition_point(|&y| y <= y_min);
        let s_hi = sub_ys.partition_point(|&y| y < y_max);
        let dy = sp.by - sp.ay;
        let dx = sp.bx - sp.ax;
        for s in s_lo..s_hi {
            fuel.step(1)?;
            let y_s = sub_ys[s];
            let x_cross = if dx == 0.0 {
                sp.ax
            } else {
                sp.ax + dx * ((y_s - sp.ay) / dy)
            };
            crossings.push((s as u16, x_cross, dir), fuel)?;
        }
    }

    if crossings.len() > 1 {
        charge_sort_steps(crossings.len(), fuel)?;
        crossings.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    }

    scratch.cov.fill(0.0);
    scratch.diff.fill(0.0);

    let mut c_idx = 0usize;
    while c_idx < crossings.len() {
        let s = crossings[c_idx].0 as usize;
        let weight = sub_ws[s];
        let mut w_acc = 0i32;
        let mut prev_x = 0.0f64;

        while c_idx < crossings.len() && crossings[c_idx].0 as usize == s {
            let x_raw = crossings[c_idx].1;
            let dir = crossings[c_idx].2;
            c_idx += 1;
            let cx = x_raw.clamp(0.0, w_f);
            if cx > prev_x && winding_is_inside(w_acc, rule) {
                add_interval_coverage(
                    prev_x,
                    cx,
                    weight,
                    width,
                    &mut scratch.cov,
                    &mut scratch.diff,
                );
            }
            w_acc += dir;
            if cx > prev_x {
                prev_x = cx;
            }
        }
        if w_f > prev_x && winding_is_inside(w_acc, rule) {
            add_interval_coverage(
                prev_x,
                w_f,
                weight,
                width,
                &mut scratch.cov,
                &mut scratch.diff,
            );
        }
    }

    let mut running = 0.0f64;
    for x in 0..width {
        running += scratch.diff[x];
        scratch.cov[x] = (running + scratch.cov[x]).clamp(0.0, 1.0);
    }
    Ok(())
}

#[inline]
fn add_interval_coverage(
    xa: f64,
    xb: f64,
    weight: f64,
    width: usize,
    coverage: &mut [f64],
    cov_diff: &mut [f64],
) {
    let pa = (xa.floor() as usize).min(width);
    let pb = (xb.floor() as usize).min(width);
    if pa == pb {
        if pa < width {
            coverage[pa] += weight * (xb - xa);
        }
        return;
    }
    if pa < width {
        coverage[pa] += weight * ((pa + 1) as f64 - xa);
    }
    let full_start = pa + 1;
    let full_end = pb.min(width);
    if full_start < full_end {
        cov_diff[full_start] += weight;
        cov_diff[full_end] -= weight;
    }
    if pb < width {
        let frac = xb - pb as f64;
        if frac > 0.0 {
            coverage[pb] += weight * frac;
        }
    }
}

#[derive(Clone, Copy)]
struct PaintStyle<'a> {
    stroke: bool,
    rule: ClipRule,
    clip_mask: Option<&'a [u8]>,
    color: &'a [u8],
    alpha: f64,
}

fn rasterize_edges_onto(
    edges: &[Edge],
    width: usize,
    height: usize,
    paint: PaintStyle<'_>,
    target: &mut TargetKind<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    if edges.is_empty() || width == 0 || height == 0 || paint.alpha <= 0.0 {
        return Ok(());
    }
    let spans = clip_edges_to_rows(edges, height, fuel)?;
    if spans.is_empty() {
        return Ok(());
    }
    let mut scratch = RowScratch::new(width, fuel)?;

    let mut idx = 0usize;
    while idx < spans.len() {
        let row = spans[idx].row as usize;
        let row_start = idx;
        while idx < spans.len() && spans[idx].row as usize == row {
            idx += 1;
        }
        compute_row_coverage(
            row,
            &spans[row_start..idx],
            width,
            paint.rule,
            &mut scratch,
            fuel,
        )?;
        let row_off = row * width;
        for x in 0..width {
            let cov = scratch.cov[x];
            if cov > 0.0 {
                let clip_scale = match paint.clip_mask {
                    Some(m) => f64::from(m[row_off + x]) / 255.0,
                    None => 1.0,
                };
                let coverage = if paint.stroke && cov > 1e-12 {
                    cov.max(1.0 / 255.0)
                } else {
                    cov
                };
                let eff = coverage * paint.alpha * clip_scale;
                if eff > 0.0 {
                    target.blend_pixel(x, row, paint.color, eff);
                }
            }
        }
    }
    Ok(())
}

fn rasterize_edges_to_mask(
    edges: &[Edge],
    width: usize,
    height: usize,
    rule: ClipRule,
    parent_clip: Option<&[u8]>,
    out_mask: &mut [u8],
    fuel: &mut Fuel,
) -> Result<()> {
    if edges.is_empty() || width == 0 || height == 0 {
        return Ok(());
    }
    let spans = clip_edges_to_rows(edges, height, fuel)?;
    if spans.is_empty() {
        return Ok(());
    }
    let mut scratch = RowScratch::new(width, fuel)?;

    let mut idx = 0usize;
    while idx < spans.len() {
        let row = spans[idx].row as usize;
        let row_start = idx;
        while idx < spans.len() && spans[idx].row as usize == row {
            idx += 1;
        }
        compute_row_coverage(row, &spans[row_start..idx], width, rule, &mut scratch, fuel)?;
        let row_off = row * width;
        for x in 0..width {
            let cov = scratch.cov[x];
            let p_scale = match parent_clip {
                Some(pm) => f64::from(pm[row_off + x]) / 255.0,
                None => 1.0,
            };
            out_mask[row_off + x] = (cov * p_scale * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(())
}

struct BlitRequest<'a> {
    viewport: PageViewport,
    width: usize,
    height: usize,
    bbox_pt: Bbox,
    transform: Matrix2D,
    src_w: u32,
    src_h: u32,
    channels: usize,
    src_pixels: &'a [u8],
    clip_mask: Option<&'a [u8]>,
}

fn blit_raster_image(
    req: &BlitRequest<'_>,
    target: &mut TargetKind<'_>,
    fuel: &mut Fuel,
) -> Result<()> {
    let Some(inv_t) = req.transform.invert() else {
        return Ok(());
    };
    let bw = req.bbox_pt.width();
    let bh = req.bbox_pt.height();
    if bw <= 0.0 || bh <= 0.0 {
        return Ok(());
    }

    let corners = [
        (req.bbox_pt.x0(), req.bbox_pt.y0()),
        (req.bbox_pt.x1(), req.bbox_pt.y0()),
        (req.bbox_pt.x1(), req.bbox_pt.y1()),
        (req.bbox_pt.x0(), req.bbox_pt.y1()),
    ];
    let mut min_px = f64::INFINITY;
    let mut max_px = f64::NEG_INFINITY;
    let mut min_py = f64::INFINITY;
    let mut max_py = f64::NEG_INFINITY;
    for (cx, cy) in corners {
        check_coord_pair((cx, cy))?;
        let (tx, ty) = req.transform.apply(cx, cy);
        let (px, py) = check_coord_pair(req.viewport.pt_to_px(tx, ty))?;
        min_px = min_px.min(px);
        max_px = max_px.max(px);
        min_py = min_py.min(py);
        max_py = max_py.max(py);
    }
    let x_start = (min_px.floor().max(0.0) as usize).min(req.width);
    let x_end = (max_px.ceil().max(0.0) as usize).min(req.width);
    let y_start = (min_py.floor().max(0.0) as usize).min(req.height);
    let y_end = (max_py.ceil().max(0.0) as usize).min(req.height);
    if x_start >= x_end || y_start >= y_end {
        return Ok(());
    }

    let mut sample_buf = BoundedBuf::new();
    sample_buf.extend_zeroed(req.channels, fuel)?;
    let mut acc_ch: BoundedVec<f64> = BoundedVec::new();
    acc_ch.try_reserve_exact(req.channels, fuel)?;
    for _ in 0..req.channels {
        acc_ch.push(0.0, fuel)?;
    }

    let [_, b_lin, c_lin, _] = req.transform.linear();
    let axis_aligned = b_lin.abs() <= 1e-12 && c_lin.abs() <= 1e-12;
    let src_w_f = f64::from(req.src_w);
    let src_h_f = f64::from(req.src_h);

    let px_to_src = |px: f64, py: f64| -> (f64, f64) {
        let (page_x, page_y) = req.viewport.px_to_pt(px, py);
        let (lx, ly) = inv_t.apply(page_x, page_y);
        let u = (lx - req.bbox_pt.x0()) / bw;
        let v = match req.viewport.coord_origin {
            CoordOrigin::TopLeft => (ly - req.bbox_pt.y0()) / bh,
            CoordOrigin::BottomLeft => 1.0 - (ly - req.bbox_pt.y0()) / bh,
        };
        (u * src_w_f, v * src_h_f)
    };

    for py in y_start..y_end {
        fuel.step(x_end - x_start)?;
        for px in x_start..x_end {
            let pxf = px as f64;
            let pyf = py as f64;
            let c00 = px_to_src(pxf, pyf);
            let c10 = px_to_src(pxf + 1.0, pyf);
            let c11 = px_to_src(pxf + 1.0, pyf + 1.0);
            let c01 = px_to_src(pxf, pyf + 1.0);

            let su_min = c00.0.min(c10.0).min(c11.0).min(c01.0);
            let su_max = c00.0.max(c10.0).max(c11.0).max(c01.0);
            let sv_min = c00.1.min(c10.1).min(c11.1).min(c01.1);
            let sv_max = c00.1.max(c10.1).max(c11.1).max(c01.1);

            if su_max <= 0.0 || su_min >= src_w_f || sv_max <= 0.0 || sv_min >= src_h_f {
                continue;
            }

            acc_ch.fill(0.0);
            let mut cov = 0.0f64;

            if axis_aligned {
                let u0 = su_min.max(0.0);
                let u1 = su_max.min(src_w_f);
                let v0 = sv_min.max(0.0);
                let v1 = sv_max.min(src_h_f);
                let full_area = (su_max - su_min) * (sv_max - sv_min);
                let clipped_area = (u1 - u0) * (v1 - v0);
                if full_area > 0.0 && clipped_area > 0.0 {
                    cov = (clipped_area / full_area).clamp(0.0, 1.0);
                    let ix0 = (u0.floor() as usize).min(req.src_w as usize - 1);
                    let ix1 = ((u1 - 1e-12).floor().max(0.0) as usize).min(req.src_w as usize - 1);
                    let iy0 = (v0.floor() as usize).min(req.src_h as usize - 1);
                    let iy1 = ((v1 - 1e-12).floor().max(0.0) as usize).min(req.src_h as usize - 1);
                    let area_steps = (ix1 - ix0 + 1).saturating_mul(iy1 - iy0 + 1);
                    fuel.step(area_steps)?;
                    let mut total_w = 0.0f64;
                    for iy in iy0..=iy1 {
                        let wy = (v1.min((iy + 1) as f64) - v0.max(iy as f64)).max(0.0);
                        if wy <= 0.0 {
                            continue;
                        }
                        let row_off = iy * req.src_w as usize;
                        for ix in ix0..=ix1 {
                            let wx = (u1.min((ix + 1) as f64) - u0.max(ix as f64)).max(0.0);
                            let w = wx * wy;
                            if w <= 0.0 {
                                continue;
                            }
                            total_w += w;
                            let off = (row_off + ix) * req.channels;
                            for (c, slot) in acc_ch.iter_mut().enumerate() {
                                *slot += w * f64::from(req.src_pixels[off + c]);
                            }
                        }
                    }
                    if total_w > 0.0 {
                        for c in 0..req.channels {
                            sample_buf[c] = (acc_ch[c] / total_w).round().clamp(0.0, 255.0) as u8;
                        }
                    } else {
                        cov = 0.0;
                    }
                }
            } else {
                let span_u = su_max - su_min;
                let span_v = sv_max - sv_min;
                let mut total_w = 0.0f64;
                if span_u > 1.0 || span_v > 1.0 {
                    let ix0 = (su_min.floor().max(0.0) as usize).min(req.src_w as usize);
                    let ix1 = (su_max.ceil().max(0.0) as usize).min(req.src_w as usize);
                    let iy0 = (sv_min.floor().max(0.0) as usize).min(req.src_h as usize);
                    let iy1 = (sv_max.ceil().max(0.0) as usize).min(req.src_h as usize);
                    fuel.step((ix1 - ix0).saturating_mul(iy1 - iy0).max(1))?;
                    for iy in iy0..iy1 {
                        let v_norm = (iy as f64 + 0.5) / src_h_f;
                        let ly = match req.viewport.coord_origin {
                            CoordOrigin::TopLeft => req.bbox_pt.y0() + v_norm * bh,
                            CoordOrigin::BottomLeft => req.bbox_pt.y0() + (1.0 - v_norm) * bh,
                        };
                        let row_off = iy * req.src_w as usize;
                        for ix in ix0..ix1 {
                            let u_norm = (ix as f64 + 0.5) / src_w_f;
                            let lx = req.bbox_pt.x0() + u_norm * bw;
                            let (tx, ty) = req.transform.apply(lx, ly);
                            let (dpx, dpy) = req.viewport.pt_to_px(tx, ty);
                            if dpx >= pxf && dpx <= pxf + 1.0 && dpy >= pyf && dpy <= pyf + 1.0 {
                                total_w += 1.0;
                                let off = (row_off + ix) * req.channels;
                                for (c, slot) in acc_ch.iter_mut().enumerate() {
                                    *slot += f64::from(req.src_pixels[off + c]);
                                }
                            }
                        }
                    }
                }
                let mut sub_hits = 0u32;
                for sy in [0.25f64, 0.75] {
                    for sx in [0.25f64, 0.75] {
                        let (su, sv) = px_to_src(pxf + sx, pyf + sy);
                        if su >= 0.0 && su <= src_w_f && sv >= 0.0 && sv <= src_h_f {
                            sub_hits += 1;
                            if total_w == 0.0 {
                                let ix = (su.floor() as u32).min(req.src_w - 1);
                                let iy = (sv.floor() as u32).min(req.src_h - 1);
                                let off =
                                    (iy as usize * req.src_w as usize + ix as usize) * req.channels;
                                for (c, slot) in acc_ch.iter_mut().enumerate() {
                                    *slot += f64::from(req.src_pixels[off + c]);
                                }
                            }
                        }
                    }
                }
                if total_w > 0.0 {
                    cov = if sub_hits > 0 {
                        f64::from(sub_hits) * 0.25
                    } else {
                        1.0
                    };
                    for c in 0..req.channels {
                        sample_buf[c] = (acc_ch[c] / total_w).round().clamp(0.0, 255.0) as u8;
                    }
                } else if sub_hits > 0 {
                    cov = f64::from(sub_hits) * 0.25;
                    for c in 0..req.channels {
                        sample_buf[c] =
                            (acc_ch[c] / f64::from(sub_hits)).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }

            if cov > 0.0 {
                let clip_scale = match req.clip_mask {
                    Some(m) => f64::from(m[py * req.width + px]) / 255.0,
                    None => 1.0,
                };
                target.blend_pixel(px, py, &sample_buf, cov * clip_scale);
            }
        }
    }
    Ok(())
}

/// CIE L*a*b* color (D65 2-degree standard observer).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabColor {
    pub l: f64,
    pub a: f64,
    pub b: f64,
}

/// Convert 8-bit sRGB `[r, g, b]` to CIE Lab (D65) using deterministic pure-Rust math.
pub fn srgb_u8_to_lab(rgb: [u8; 3]) -> LabColor {
    let r = srgb8_to_linear(rgb[0]);
    let g = srgb8_to_linear(rgb[1]);
    let b = srgb8_to_linear(rgb[2]);

    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;

    let fx = lab_f(x / 0.95047);
    let fy = lab_f(y / 1.00000);
    let fz = lab_f(z / 1.08883);

    LabColor {
        l: 116.0 * fy - 16.0,
        a: 500.0 * (fx - fy),
        b: 200.0 * (fy - fz),
    }
}

#[inline]
fn lab_f(t: f64) -> f64 {
    const EPSILON: f64 = 216.0 / 24389.0;
    const KAPPA: f64 = 24389.0 / 27.0;
    if t > EPSILON {
        cbrt(t)
    } else {
        (KAPPA * t + 16.0) / 116.0
    }
}

#[inline]
fn c7_ratio_sqrt(c: f64) -> f64 {
    let seventh = |v: f64| {
        let square = v * v;
        square * square * square * v
    };
    const POW25_7: f64 = 6_103_515_625.0;
    if c <= 0.0 {
        0.0
    } else if c <= 1e10 {
        let c7 = seventh(c);
        sqrt(c7 / (c7 + POW25_7))
    } else {
        let inv = 25.0 / c;
        let inv7 = seventh(inv);
        sqrt(1.0 / (1.0 + inv7))
    }
}

/// Sharma-Wu-Dalal (2005) CIEDE2000 perceptual color difference (`kL = kC = kH = 1.0`)
/// using deterministic pure-Rust math.
///
/// Returns `f64::NAN` if any input component is non-finite (`NaN` or infinite).
pub fn ciede2000(c1: LabColor, c2: LabColor) -> f64 {
    if !c1.l.is_finite()
        || !c1.a.is_finite()
        || !c1.b.is_finite()
        || !c2.l.is_finite()
        || !c2.a.is_finite()
        || !c2.b.is_finite()
    {
        return f64::NAN;
    }

    let c1_ab = hypot(c1.a, c1.b);
    let c2_ab = hypot(c2.a, c2.b);
    let c_bar = 0.5 * (c1_ab + c2_ab);
    let g = 0.5 * (1.0 - c7_ratio_sqrt(c_bar));

    let a1p = (1.0 + g) * c1.a;
    let a2p = (1.0 + g) * c2.a;
    let c1p = hypot(a1p, c1.b);
    let c2p = hypot(a2p, c2.b);

    let hue = |a: f64, b: f64| {
        if a == 0.0 && b == 0.0 {
            return 0.0;
        }
        let degrees = atan2(b, a).to_degrees();
        if degrees < 0.0 {
            degrees + 360.0
        } else {
            degrees
        }
    };
    let h1p = hue(a1p, c1.b);
    let h2p = hue(a2p, c2.b);

    let d_lp = c2.l - c1.l;
    let d_cp = c2p - c1p;
    let d_hp_deg = if c1p == 0.0 || c2p == 0.0 {
        0.0
    } else {
        let diff = h2p - h1p;
        if diff.abs() <= 180.0 {
            diff
        } else if diff > 180.0 {
            diff - 360.0
        } else {
            diff + 360.0
        }
    };
    let c1p_c2p_sqrt = sqrt(c1p) * sqrt(c2p);
    let d_hp = 2.0 * c1p_c2p_sqrt * sin((0.5 * d_hp_deg).to_radians());

    let lp_bar = 0.5 * (c1.l + c2.l);
    let cp_bar = 0.5 * (c1p + c2p);
    let hp_bar = if c1p == 0.0 || c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        0.5 * (h1p + h2p)
    } else if h1p + h2p < 360.0 {
        0.5 * (h1p + h2p + 360.0)
    } else {
        0.5 * (h1p + h2p - 360.0)
    };

    let t = 1.0 - 0.17 * cos((hp_bar - 30.0).to_radians())
        + 0.24 * cos((2.0 * hp_bar).to_radians())
        + 0.32 * cos((3.0 * hp_bar + 6.0).to_radians())
        - 0.20 * cos((4.0 * hp_bar - 63.0).to_radians());

    let theta_arg = (hp_bar - 275.0) / 25.0;
    let d_theta = if theta_arg.abs() > 40.0 {
        0.0
    } else {
        30.0 * exp(-(theta_arg * theta_arg))
    };
    let r_c = 2.0 * c7_ratio_sqrt(cp_bar);
    let lp_delta = lp_bar - 50.0;
    let s_l = if lp_delta.abs() > 1e150 {
        1.0 + 0.015 * lp_delta.abs()
    } else {
        let lp50 = lp_delta * lp_delta;
        1.0 + (0.015 * lp50) / sqrt(20.0 + lp50)
    };
    let s_c = 1.0 + 0.045 * cp_bar;
    let s_h = 1.0 + 0.015 * cp_bar * t;
    let r_t = -sin((2.0 * d_theta).to_radians()) * r_c;

    let dl = d_lp / s_l;
    let dc = d_cp / s_c;
    let dh = d_hp / s_h;
    if !dl.is_finite() || !dc.is_finite() || !dh.is_finite() || !r_t.is_finite() {
        return f64::NAN;
    }
    let rad = dl * dl + dc * dc + dh * dh + r_t * dc * dh;
    if rad.is_nan() {
        return f64::NAN;
    }
    if !rad.is_finite() {
        return f64::NAN;
    }
    if rad <= 0.0 {
        0.0
    } else {
        normalize_zero(sqrt(rad))
    }
}

/// Convenience helper computing CIEDE2000 directly between two 8-bit sRGB pixels.
pub fn srgb_delta_e00(rgb1: [u8; 3], rgb2: [u8; 3]) -> f64 {
    if rgb1 == rgb2 {
        return 0.0;
    }
    ciede2000(srgb_u8_to_lab(rgb1), srgb_u8_to_lab(rgb2))
}

/// Summary of one differing tile returned by [`diff_tiles`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileDiff {
    pub tile_x: u32,
    pub tile_y: u32,
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
    pub different_pixels: u64,
    pub max_channel_delta: u8,
    pub max_delta_e00: Option<f64>,
}

/// Result of tile-based content-preservation diffing on two RGB surfaces.
#[derive(Debug, Clone, PartialEq)]
pub struct TileDiffReport {
    pub tile_size_px: u32,
    pub tiles_x: u32,
    pub tiles_y: u32,
    pub metrics: PageRasterMetrics,
    pub differing_tiles: Vec<TileDiff>,
}

/// Compare two RGB surfaces tile-by-tile, returning exact [`PageRasterMetrics`] and
/// every differing tile's pixel coordinates and color deltas.
pub fn diff_tiles(
    input: &RgbSurface,
    reference: &RgbSurface,
    tile_size_px: u32,
    compute_delta_e00: bool,
    fuel: &mut Fuel,
) -> Result<TileDiffReport> {
    if input.width != reference.width || input.height != reference.height {
        return Err(Error::RasterError {
            detail: format!(
                "surface dimension mismatch: {}x{} vs {}x{}",
                input.width, input.height, reference.width, reference.height
            ),
        });
    }
    if input.dpi != reference.dpi {
        return Err(Error::RasterError {
            detail: format!("surface DPI mismatch: {} vs {}", input.dpi, reference.dpi),
        });
    }
    if tile_size_px == 0 {
        return Err(Error::RasterError {
            detail: "tile_size_px must be >= 1".to_string(),
        });
    }

    let w = input.width;
    let h = input.height;
    let tiles_x = w.div_ceil(tile_size_px);
    let tiles_y = h.div_ceil(tile_size_px);

    let mut total_diff = 0u64;
    let mut global_max_delta = 0u8;
    let mut global_max_de = 0.0f64;
    let mut differing_tiles: BoundedVec<TileDiff> = BoundedVec::new();

    for ty in 0..tiles_y {
        let y0 = ty * tile_size_px;
        let y1 = (y0 + tile_size_px).min(h);
        for tx in 0..tiles_x {
            let x0 = tx * tile_size_px;
            let x1 = (x0 + tile_size_px).min(w);
            let tile_pixels = (x1 - x0) as usize * (y1 - y0) as usize;
            fuel.step(tile_pixels)?;

            let mut tile_diff = 0u64;
            let mut tile_max_delta = 0u8;
            let mut tile_max_de = 0.0f64;

            for y in y0..y1 {
                let row_start = y as usize * w as usize;
                for x in x0..x1 {
                    let off = (row_start + x as usize) * 3;
                    let p1 = [input.data[off], input.data[off + 1], input.data[off + 2]];
                    let p2 = [
                        reference.data[off],
                        reference.data[off + 1],
                        reference.data[off + 2],
                    ];
                    if p1 != p2 {
                        tile_diff += 1;
                        let d = p1[0]
                            .abs_diff(p2[0])
                            .max(p1[1].abs_diff(p2[1]))
                            .max(p1[2].abs_diff(p2[2]));
                        if d > tile_max_delta {
                            tile_max_delta = d;
                        }
                        if compute_delta_e00 {
                            let de = srgb_delta_e00(p1, p2);
                            if de > tile_max_de {
                                tile_max_de = de;
                            }
                        }
                    }
                }
            }

            if tile_diff > 0 {
                total_diff += tile_diff;
                if tile_max_delta > global_max_delta {
                    global_max_delta = tile_max_delta;
                }
                if compute_delta_e00 && tile_max_de > global_max_de {
                    global_max_de = tile_max_de;
                }
                differing_tiles.push(
                    TileDiff {
                        tile_x: tx,
                        tile_y: ty,
                        x0,
                        y0,
                        x1,
                        y1,
                        different_pixels: tile_diff,
                        max_channel_delta: tile_max_delta,
                        max_delta_e00: compute_delta_e00.then_some(normalize_zero(tile_max_de)),
                    },
                    fuel,
                )?;
            }
        }
    }

    let metrics = PageRasterMetrics {
        dpi: input.dpi,
        total_pixels: u64::from(w) * u64::from(h),
        different_pixels: total_diff,
        max_channel_delta: global_max_delta,
        max_delta_e00: compute_delta_e00.then_some(normalize_zero(global_max_de)),
        plate_mismatches: None,
    };
    metrics.validate("raster")?;

    Ok(TileDiffReport {
        tile_size_px,
        tiles_x,
        tiles_y,
        metrics,
        differing_tiles: differing_tiles.into_vec(),
    })
}

/// Per-separation-plate comparison result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlateChannelDiff {
    pub plate_name: String,
    pub different_pixels: u64,
    pub max_channel_delta: u8,
}

/// Complete multi-plate separation comparison report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlateDiffReport {
    pub total_pixels: u64,
    pub union_different_pixels: u64,
    pub max_channel_delta: u8,
    pub plate_mismatches: u64,
    pub per_plate: Vec<PlateChannelDiff>,
}

/// Compare two multi-plate separation buffers pixel-by-pixel under `Fuel`.
pub fn compare_plates(
    input: &PlateSurface,
    reference: &PlateSurface,
    fuel: &mut Fuel,
) -> Result<PlateDiffReport> {
    if input.width != reference.width || input.height != reference.height {
        return Err(Error::RasterError {
            detail: format!(
                "plate surface dimension mismatch: {}x{} vs {}x{}",
                input.width, input.height, reference.width, reference.height
            ),
        });
    }
    if input.dpi != reference.dpi {
        return Err(Error::RasterError {
            detail: format!(
                "plate surface DPI mismatch: {} vs {}",
                input.dpi, reference.dpi
            ),
        });
    }
    if input.plate_names != reference.plate_names {
        return Err(Error::RasterError {
            detail: format!(
                "plate set mismatch: {:?} vs {:?}",
                input.plate_names, reference.plate_names
            ),
        });
    }

    let px_count = checked_pixel_bytes(input.width, input.height, 1)?;
    let n_plates = input.plates.len();
    fuel.step(px_count.saturating_mul(n_plates))?;

    let mut per_plate_diff: BoundedVec<u64> = BoundedVec::new();
    per_plate_diff.try_reserve_exact(n_plates, fuel)?;
    let mut per_plate_max: BoundedVec<u8> = BoundedVec::new();
    per_plate_max.try_reserve_exact(n_plates, fuel)?;
    for _ in 0..n_plates {
        per_plate_diff.push(0, fuel)?;
        per_plate_max.push(0, fuel)?;
    }
    let mut union_diff = 0u64;
    let mut global_max = 0u8;

    for idx in 0..px_count {
        let mut any_diff = false;
        for p in 0..n_plates {
            let a = input.plates[p][idx];
            let b = reference.plates[p][idx];
            if a != b {
                any_diff = true;
                per_plate_diff[p] += 1;
                let d = a.abs_diff(b);
                if d > per_plate_max[p] {
                    per_plate_max[p] = d;
                }
                if d > global_max {
                    global_max = d;
                }
            }
        }
        if any_diff {
            union_diff += 1;
        }
    }

    let mut plate_mismatches = 0u64;
    let mut per_plate: BoundedVec<PlateChannelDiff> = BoundedVec::new();
    per_plate.try_reserve_exact(n_plates, fuel)?;
    for p in 0..n_plates {
        if per_plate_diff[p] > 0 {
            plate_mismatches += 1;
        }
        per_plate.push(
            PlateChannelDiff {
                plate_name: input.plate_names[p].clone(),
                different_pixels: per_plate_diff[p],
                max_channel_delta: per_plate_max[p],
            },
            fuel,
        )?;
    }

    Ok(PlateDiffReport {
        total_pixels: px_count as u64,
        union_different_pixels: union_diff,
        max_channel_delta: global_max,
        plate_mismatches,
        per_plate: per_plate.into_vec(),
    })
}

/// Combined RGB tile preservation + optional separation plate diff for one page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageRasterComparison {
    pub metrics: PageRasterMetrics,
    pub tile_report: TileDiffReport,
    pub plate_report: Option<PlateDiffReport>,
}

/// Compare two page renders (RGB tiles, optional CIEDE2000, and optional separation plates)
/// producing a validated RFC 6 [`PageRasterMetrics`] where `different_pixels` is the exact
/// pixelwise union of RGB and plate changes.
pub fn compare_pages_raster(
    input_rgb: &RgbSurface,
    reference_rgb: &RgbSurface,
    plates: Option<(&PlateSurface, &PlateSurface)>,
    tile_size_px: u32,
    compute_delta_e00: bool,
    fuel: &mut Fuel,
) -> Result<PageRasterComparison> {
    let tile_report = diff_tiles(
        input_rgb,
        reference_rgb,
        tile_size_px,
        compute_delta_e00,
        fuel,
    )?;
    let mut metrics = tile_report.metrics;

    let plate_report = if let Some((p_in, p_ref)) = plates {
        if p_in.width != input_rgb.width
            || p_in.height != input_rgb.height
            || p_in.dpi != input_rgb.dpi
        {
            return Err(Error::RasterError {
                detail: "plate surface dimensions or DPI disagree with RGB surface".to_string(),
            });
        }
        let pr = compare_plates(p_in, p_ref, fuel)?;
        metrics.plate_mismatches = Some(pr.plate_mismatches);

        let px_count = checked_pixel_bytes(input_rgb.width, input_rgb.height, 1)?;
        fuel.step(px_count)?;
        let n_plates = p_in.plates.len();
        let mut union_diff = 0u64;
        for idx in 0..px_count {
            let off = idx * 3;
            let rgb_diff = input_rgb.data[off] != reference_rgb.data[off]
                || input_rgb.data[off + 1] != reference_rgb.data[off + 1]
                || input_rgb.data[off + 2] != reference_rgb.data[off + 2];
            let differs =
                rgb_diff || (0..n_plates).any(|p| p_in.plates[p][idx] != p_ref.plates[p][idx]);
            if differs {
                union_diff += 1;
            }
        }
        metrics.different_pixels = union_diff;
        if pr.max_channel_delta > metrics.max_channel_delta {
            metrics.max_channel_delta = pr.max_channel_delta;
        }
        Some(pr)
    } else {
        None
    };

    metrics.validate("raster")?;
    Ok(PageRasterComparison {
        metrics,
        tile_report,
        plate_report,
    })
}

fn validate_surface_dims(width: u32, height: u32, dpi: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(Error::RasterError {
            detail: format!("surface dimensions must be >= 1, got {width}x{height}"),
        });
    }
    if !(36..=2400).contains(&dpi) {
        return Err(Error::RasterError {
            detail: format!("dpi must be in 36..=2400, got {dpi}"),
        });
    }
    Ok(())
}

fn page_pt_to_pixels(page_width_pt: f64, page_height_pt: f64, dpi: u32) -> Result<(u32, u32)> {
    let w_pt = check_pos_finite(page_width_pt, "page_width_pt")?;
    let h_pt = check_pos_finite(page_height_pt, "page_height_pt")?;
    if !(36..=2400).contains(&dpi) {
        return Err(Error::RasterError {
            detail: format!("dpi must be in 36..=2400, got {dpi}"),
        });
    }
    let dpi_dec = ExactDec::from_u64(u64::from(dpi));
    let w_px = ExactDec::from_wire_f64(w_pt)
        .mul(&dpi_dec)
        .ceil_div_u64(72)
        .and_then(|v| u32::try_from(v.max(1)).ok())
        .ok_or(Error::Budget(BudgetError::Overflow))?;
    let h_px = ExactDec::from_wire_f64(h_pt)
        .mul(&dpi_dec)
        .ceil_div_u64(72)
        .and_then(|v| u32::try_from(v.max(1)).ok())
        .ok_or(Error::Budget(BudgetError::Overflow))?;
    Ok((w_px, h_px))
}

fn checked_pixel_bytes(width: u32, height: u32, channels: usize) -> Result<usize> {
    let px = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Budget(BudgetError::Overflow))?;
    px.checked_mul(channels)
        .ok_or(Error::Budget(BudgetError::Overflow))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::f64::consts::{FRAC_PI_2, FRAC_PI_6};

    #[test]
    fn math_matches_exact_identities() {
        assert_eq!(hypot(3.0, 4.0), 5.0);
        assert_eq!(hypot(0.0, 0.0), 0.0);
        assert!((hypot(1e200, 1e200) - 1e200 * core::f64::consts::SQRT_2).abs() < 1e186);
        assert!((hypot(1e-200, 1e-200) - 1e-200 * core::f64::consts::SQRT_2).abs() < 1e-214);

        assert!((cbrt(27.0) - 3.0).abs() < 1e-15);
        assert!((cbrt(-8.0) + 2.0).abs() < 1e-15);
        assert!((cbrt(0.008) - 0.2).abs() < 1e-15);

        assert!((weavon_base::math::powf(0.5, 2.4) - 0.189_464_570_813_799_78).abs() < 1e-15);
        assert!((weavon_base::math::powf(1.0, 2.4) - 1.0).abs() < 1e-15);

        assert!((exp(0.0) - 1.0).abs() < 1e-15);
        assert!((exp(1.0) - core::f64::consts::E).abs() < 1e-15);
        assert!((exp(-5.0) - 0.006_737_946_999_085_467).abs() < 1e-15);

        let (s, c) = sin_cos(FRAC_PI_6);
        assert!((s - 0.5).abs() < 1e-15);
        assert!((c - 0.866_025_403_784_438_6).abs() < 1e-15);

        assert!((atan2(1.0, 1.0) - core::f64::consts::FRAC_PI_4).abs() < 1e-15);
        assert!((atan2(-1.0, -1.0) + 3.0 * core::f64::consts::FRAC_PI_4).abs() < 1e-15);
        assert!((atan2(1.0, 0.0) - FRAC_PI_2).abs() < 1e-15);
    }
}
