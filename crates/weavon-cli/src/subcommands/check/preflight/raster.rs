use crate::Result;
use crate::lists::CollectVec as _;
use weavon::ast::slicing::{CopyExt as _, SliceExt as _};
use weavon_font::{Face, FontLimits};
use weavon_pages::{Color, GlyphRun, Page, PageItem, PathOp, Rect, VectorPath};
use weavon_vector::{self as v, Item, Paint, PathSeg, Rgba8, Scene, Transform};

use super::{DPI, Finding, UNSUPPORTED, limit};

fn paint(color: Color) -> Paint {
    Paint::Solid(match color {
        Color::Gray { level } => v::Color::rgb(level, level, level),
        Color::Rgba { r, g, b, a } => v::Color::rgba(r, g, b, a),
        Color::Cmyk { c, m, y, k } => {
            let rgb = |x: u8| 255 - x.saturating_add(k);
            v::Color::rgb(rgb(c), rgb(m), rgb(y))
        }
        _ => v::Color::rgba(0, 0, 0, 0),
    })
}

#[cold]
#[inline(never)]
fn path(path: &VectorPath, mask: bool) -> Item {
    let mut segs = Vec::with_capacity(path.ops.len());
    for op in &path.ops {
        segs.push(match *op {
            PathOp::MoveTo { to } => PathSeg::MoveTo(to.x().into(), to.y().into()),
            PathOp::LineTo { to } => PathSeg::LineTo(to.x().into(), to.y().into()),
            PathOp::CubicTo { c1, c2, to } => PathSeg::CubicTo(
                c1.x().into(),
                c1.y().into(),
                c2.x().into(),
                c2.y().into(),
                to.x().into(),
                to.y().into(),
            ),
            _ => PathSeg::Close,
        });
    }
    Item::Path {
        segs,
        fill: path.fill.map(|fill| v::Fill {
            paint: paint(fill.color),
            rule: if fill.rule == weavon_pages::FillRule::EvenOdd {
                v::FillRule::EvenOdd
            } else {
                v::FillRule::NonZero
            },
            opacity: if mask { 1. } else { fill.opacity.into() },
        }),
        stroke: path.stroke.as_ref().map(|s| v::Stroke {
            paint: paint(s.color),
            width: s.width.into(),
            opacity: if mask { 1. } else { s.opacity.into() },
            dash_array: s.dash.iter().copied().map(f64::from).collect_vec(),
            dash_offset: s.dash_phase.into(),
            ..Default::default()
        }),
        transform: Transform::identity(),
        clip: None,
        opacity: 1.,
    }
}

#[cold]
#[inline(never)]
fn text(
    label: &str,
    size: f64,
    transform: Transform,
    paint: Paint,
    opacity: f64,
    italic: bool,
) -> Item {
    Item::Text(v::TextItem {
        text: label.to_owned(),
        x: 0.,
        y: 0.,
        font_family: String::new(),
        font_size: size,
        italic,
        bold: false,
        anchor: v::TextAnchor::Start,
        fill: Some(v::Fill {
            paint,
            opacity,
            ..Default::default()
        }),
        stroke: None,
        transform,
        clip: None,
    })
}

fn ink(f: &Finding) -> [u8; 4] {
    if f.diagnostic.code == UNSUPPORTED {
        [128, 128, 128, 255]
    } else {
        [255, 0, 0, 255]
    }
}

fn needs_slant(run: &GlyphRun) -> bool {
    let [a, b, c, d, ..] = run.transform.coefficients();
    if (a * c + b * d).abs() > f32::EPSILON {
        return false;
    }
    let contains = |style: &[u8]| {
        run.font
            .as_bytes()
            .windows(style.len())
            .any(|part| part.eq_ignore_ascii_case(style))
    };
    contains(b"italic") || contains(b"oblique")
}

const ITALIC_SHEAR: f32 = 0.2125;

fn expand(rect: Rect, pad: f32) -> Rect {
    Rect::new(
        rect.x0() - pad,
        rect.y0() - pad,
        rect.x1() + pad,
        rect.y1() + pad,
    )
    .unwrap_or(rect)
}

pub(super) fn ink_bounds(item: &PageItem) -> Rect {
    match item {
        PageItem::GlyphRun(run) if needs_slant(run) => {
            expand(run.bbox, run.font_size * ITALIC_SHEAR)
        }
        PageItem::Path(path) => path
            .stroke
            .as_ref()
            .map_or(path.bbox, |stroke| expand(path.bbox, stroke.width / 2.)),
        _ => item.bbox(),
    }
}

#[cold]
#[inline(never)]
fn glyphs(
    scene: &mut Scene,
    run: &GlyphRun,
    crop: Option<Rect>,
    max_elements: usize,
) -> Result<()> {
    if run.font_size == 0. {
        return Ok(());
    }
    let [a, b, c, d, ..] = run.transform.coefficients().map(f64::from);
    let length = c.hypot(d);
    if length == 0. {
        return Ok(());
    }
    let italic = needs_slant(run);
    for glyph in &run.glyphs {
        if crop.is_some_and(|rect| {
            rect.intersect(if italic {
                expand(glyph.bbox, run.font_size * ITALIC_SHEAR)
            } else {
                glyph.bbox
            })
            .is_none()
        }) {
            continue;
        }
        let range = glyph.text_range.start as usize..glyph.text_range.end as usize;
        let Some(s) = run.text.get(range).filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        if scene.items.len() >= max_elements {
            return Err(limit());
        }
        let at = glyph.origin;
        let transform = Transform([
            a / length,
            b / length,
            -c / length,
            -d / length,
            at.x().into(),
            at.y().into(),
        ]);
        scene.items.push(text(
            s,
            run.font_size.into(),
            transform,
            paint(run.color),
            if crop.is_some() {
                1.
            } else {
                run.opacity.into()
            },
            italic,
        ));
    }
    Ok(())
}

pub(super) struct Ink {
    remaining: usize,
    fonts: [Option<v::FontOutliner<'static>>; 3],
}

impl Ink {
    pub(super) fn new() -> Self {
        Self {
            remaining: 64 << 20,
            fonts: [None, None, None],
        }
    }

    #[cold]
    #[inline(never)]
    fn mask(&mut self, item: &PageItem, rect: Rect, scale: f64) -> Result<Option<Rgba8>> {
        let width = f64::from(rect.width());
        let height = f64::from(rect.height());
        let mut scene = Scene {
            width,
            height,
            view_box: Some([rect.x0().into(), rect.y0().into(), width, height]),
            ..Default::default()
        };
        let limits = v::SvgLimits::default();
        let font = match item {
            PageItem::GlyphRun(run) => {
                self.remaining = self
                    .remaining
                    .checked_sub(run.glyphs.len())
                    .ok_or_else(limit)?;
                glyphs(&mut scene, run, Some(rect), limits.max_elements)?;
                let (slot, bytes) = if run.font.contains("Cousine") || run.font.contains("Courier")
                {
                    (2, weavon_data::fonts::cousine_regular())
                } else if run.font.contains("Bold") {
                    (1, weavon_data::fonts::arimo_bold())
                } else {
                    (0, weavon_data::fonts::arimo_regular())
                };
                if self.fonts[slot].is_none() {
                    let face = Face::parse(bytes, &FontLimits::default()).map_err(|_| limit())?;
                    self.fonts[slot] = Some(v::FontOutliner::from_face(face));
                }
                self.fonts[slot]
                    .as_ref()
                    .map(|f| f as &dyn v::GlyphOutliner)
            }
            PageItem::Path(p) => {
                self.remaining = self.remaining.checked_sub(p.ops.len()).ok_or_else(limit)?;
                scene.items.push(path(p, true));
                None
            }
            _ => return Ok(None),
        };
        v::render(&scene, scale, &limits, font)
            .map(Some)
            .map_err(|_| limit())
    }

    #[cold]
    #[inline(never)]
    pub(super) fn intersects(&mut self, a: &PageItem, b: &PageItem, rect: Rect) -> Result<bool> {
        if !matches!(a, PageItem::GlyphRun(_)) && !matches!(b, PageItem::GlyphRun(_)) {
            return Ok(true);
        }
        let scale = 8f64.min(1024. / f64::from(rect.width().max(rect.height())));
        let pixels =
            (f64::from(rect.width()) * scale).ceil() * (f64::from(rect.height()) * scale).ceil();
        self.remaining = self
            .remaining
            .checked_sub(pixels as usize)
            .ok_or_else(limit)?;
        let Some(left) = self.mask(a, rect, scale)? else {
            return Ok(true);
        };
        let Some(right) = self.mask(b, rect, scale)? else {
            return Ok(true);
        };
        Ok(left
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .zip(right.data.as_chunks::<4>().0)
            .any(|(x, y)| x[3] >= 128 && y[3] >= 128))
    }
}

#[cold]
#[inline(never)]
pub(super) fn scene(
    page: &Page,
    pages: &mut weavon_pdf::PdfPages<'_>,
    render: bool,
    findings: &mut Vec<Finding>,
) -> Result<Scene> {
    let mut remaining = 64usize << 20;
    let (width, height) = page.boxes.display_size();
    let mut scene = Scene {
        width: width.into(),
        height: height.into(),
        ..Default::default()
    };
    let limits = v::SvgLimits::default();
    for (index, item) in page.items.iter().enumerate() {
        if !item.is_ink() {
            continue;
        }
        if render && scene.items.len() >= limits.max_elements {
            return Err(limit());
        }
        match item {
            PageItem::Path(p) if render => scene.items.push(path(p, false)),
            PageItem::GlyphRun(run) if render => {
                glyphs(&mut scene, run, None, limits.max_elements)?;
            }
            PageItem::Image(image) => {
                let pixels = pages.image_pixels(image, remaining)?;
                if let Some(rgba) = pixels {
                    remaining -= rgba.data.len();
                    if !render {
                        continue;
                    }
                    let matrix = Transform(image.transform.coefficients().map(f64::from));
                    scene.items.push(Item::Image {
                        x: 0.,
                        y: 0.,
                        width: 1.,
                        height: 1.,
                        rgba_width: rgba.width,
                        rgba_height: rgba.height,
                        rgba: rgba.data,
                        transform: matrix.multiply(Transform([1., 0., 0., -1., 0., 1.])),
                        opacity: 1.,
                    });
                } else if image.width != 0 && image.height != 0 {
                    super::inspect::mark(
                        page,
                        index,
                        image.bbox,
                        UNSUPPORTED,
                        cold!("The preview cannot decode this image."),
                        findings,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(scene)
}

#[cold]
#[inline(never)]
pub(super) fn page(mut scene: Scene, findings: &[Finding], k: u32) -> Result<Rgba8> {
    let limits = v::SvgLimits::default();
    let scale = f64::from(DPI / 72.);
    for f in findings {
        let [r, g, b, a] = ink(f);
        let [x, y, _, h] = f.px();
        let baseline = if y >= 15 {
            y - 3
        } else {
            (y + h + 12).min(((scene.height * scale) as u32).saturating_sub(1))
        };
        let x = f64::from(x).min((scene.width * scale - 7. * f.address.len() as f64).max(0.));
        let at = Transform::translate(x / scale, f64::from(baseline) / scale);
        scene.items.push(text(
            &f.address,
            12. / scale,
            at,
            Paint::Solid(v::Color::rgba(r, g, b, a)),
            1.,
            false,
        ));
    }
    let font = Face::parse(weavon_data::fonts::arimo_regular(), &FontLimits::default())
        .map_err(|_| limit())?;
    let mut image = v::render(
        &scene,
        scale / f64::from(k),
        &limits,
        Some(&v::FontOutliner::from_face(font)),
    )
    .map_err(|_| limit())?;
    for px in image.data.as_chunks_mut::<4>().0 {
        let alpha = u16::from(px[3]);
        for channel in &mut px[..3] {
            *channel = (255 - (255 - u16::from(*channel)) * alpha / 255) as u8;
        }
        px[3] = 255;
    }
    for f in findings.iter().filter(|_| k == 1) {
        border(&mut image, f);
    }
    Ok(image)
}

#[cold]
#[inline(never)]
fn border(image: &mut Rgba8, f: &Finding) {
    let [x, y, w, h] = f.px();
    let color = ink(f);
    let pixels = image.data.as_chunks_mut::<4>().0;
    for (i, row) in pixels
        .chunks_exact_mut(image.width as usize)
        .skip(y as usize)
        .take(h as usize)
        .enumerate()
    {
        let stripe = row.at_mut(x as usize..(x + w) as usize);
        if i == 0 || i + 1 == h as usize {
            stripe.fill(color);
        } else {
            *stripe.at_mut(0) = color;
            *stripe.at_mut(w as usize - 1) = color;
        }
    }
}

use weavon::pdf_tools::MAX_SHEET;

#[cold]
#[inline(never)]
pub(super) fn sheet(
    tiles: Vec<Rgba8>,
    findings: &mut [Finding],
    k: u32,
    marks: bool,
) -> Result<Rgba8> {
    let count = tiles.len() as u32;
    let cols = f64::from(count).sqrt().ceil() as u32;
    let w = tiles.iter().map(|t| t.width).max().ok_or_else(limit)?;
    let h = tiles.iter().map(|t| t.height).max().ok_or_else(limit)?;
    let width = cols.checked_mul(w).ok_or_else(limit)?;
    let height = count.div_ceil(cols).checked_mul(h).ok_or_else(limit)?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_SHEET {
        return Err(limit());
    }
    let mut image = Rgba8 {
        width,
        height,
        data: vec![255; 4 * pixels as usize],
    };
    let offset = |i| (i % cols * w, i / cols * h);
    for (i, tile) in tiles.into_iter().enumerate() {
        let (x, y) = offset(i as u32);
        for (row, src) in tile.data.chunks_exact(4 * tile.width as usize).enumerate() {
            let start = 4 * ((row + y as usize) * width as usize + x as usize);
            image.data.at_mut(start..start + src.len()).copy_all(src);
        }
    }
    for f in findings {
        let (x, y) = offset(f.page - 1);
        let px = &mut f.pixels;
        let (left, top) = (px.x / k, px.y / k);
        px.width = (px.x + px.width).div_ceil(k) - left;
        px.height = (px.y + px.height).div_ceil(k) - top;
        px.x = left + x;
        px.y = top + y;
        if marks {
            border(&mut image, f);
        }
    }
    Ok(image)
}
