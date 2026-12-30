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

/// Multi-plate separation surface (e.g. CMYK or spot color plates, an octet per pixel per plate).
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
        weavon_base::sort::sort_unstable(&mut sorted_names);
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
                for (c, &component) in color.iter().take(3).enumerate() {
                    let dst = f64::from(s.data[off + c]);
                    let src = f64::from(component);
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

fn pixel_range(req: &BlitRequest<'_>) -> Result<[usize; 4]> {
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
    Ok([x_start, x_end, y_start, y_end])
}

mod paths;
use paths::*;
mod scan;
use scan::*;
mod color;
pub use color::{
    LabColor, PageRasterComparison, PlateChannelDiff, PlateDiffReport, TileDiff, TileDiffReport,
    ciede2000, compare_pages_raster, compare_plates, diff_tiles, srgb_delta_e00, srgb_u8_to_lab,
};
