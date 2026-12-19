use crate::CliResult as Result;
use weavon::ast::slicing::{CopyExt as _, SliceExt as _};
use weavon_font::{Face, FontLimits};
use weavon_pages::{Color, Page, PageItem, PathOp, VectorPath};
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

fn path(path: &VectorPath) -> Item {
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
            opacity: fill.opacity.into(),
        }),
        stroke: path.stroke.as_ref().map(|s| v::Stroke {
            paint: paint(s.color),
            width: s.width.into(),
            opacity: s.opacity.into(),
            dash_array: s.dash.iter().copied().map(f64::from).collect(),
            dash_offset: s.dash_phase.into(),
            ..Default::default()
        }),
        transform: Transform::identity(),
        clip: None,
        opacity: 1.,
    }
}

fn text(label: &str, size: f64, transform: Transform, paint: Paint, opacity: f64) -> Item {
    Item::Text(v::TextItem {
        text: label.to_owned(),
        x: 0.,
        y: 0.,
        font_family: String::new(),
        font_size: size,
        italic: false,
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
            PageItem::Path(p) if render => scene.items.push(path(p)),
            PageItem::GlyphRun(run) if render => {
                if run.font_size == 0. {
                    continue;
                }
                let [a, b, c, d, ..] = run.transform.coefficients().map(f64::from);
                let length = c.hypot(d);
                if length == 0. {
                    continue;
                }
                for glyph in &run.glyphs {
                    let range = glyph.text_range.start as usize..glyph.text_range.end as usize;
                    let Some(s) = run.text.get(range).filter(|s| !s.trim().is_empty()) else {
                        continue;
                    };
                    if scene.items.len() >= limits.max_elements {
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
                        run.opacity.into(),
                    ));
                }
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
                        "The preview cannot decode this image.",
                        findings,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(scene)
}

pub(super) fn page(mut scene: Scene, findings: &[Finding]) -> Result<Rgba8> {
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
        ));
    }
    let font = Face::parse(weavon_data::fonts::arimo_regular(), &FontLimits::default())
        .map_err(|_| limit())?;
    let mut image = v::render(
        &scene,
        scale,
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
    for f in findings {
        border(&mut image, f);
    }
    Ok(image)
}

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

const MAX_SHEET: u64 = 64 << 20;

/// Returns the smallest whole factor that keeps a sheet of `count` tiles of
/// `tile` size within the pixel limit.
pub(super) fn sheet_scale(count: usize, tile: &Rgba8) -> Result<u32> {
    let cols = (count as f64).sqrt().ceil() as u64;
    let cells = cols * (count as u64).div_ceil(cols.max(1));
    (1..=tile.width.max(tile.height))
        .find(|&k| {
            cells * u64::from(tile.width.div_ceil(k)) * u64::from(tile.height.div_ceil(k))
                <= MAX_SHEET
        })
        .ok_or_else(limit)
}

/// Returns `tile` with each square of `k` by `k` pixels averaged to one pixel.
pub(super) fn shrink(tile: Rgba8, k: u32) -> Rgba8 {
    if k == 1 {
        return tile;
    }
    let (width, height) = (tile.width.div_ceil(k), tile.height.div_ceil(k));
    let mut sums = vec![[0u32; 5]; width as usize * height as usize];
    for (y, row) in tile.data.chunks_exact(4 * tile.width as usize).enumerate() {
        let line = y / k as usize * width as usize;
        for (x, px) in row.as_chunks::<4>().0.iter().enumerate() {
            let sum = sums.at_mut(line + x / k as usize);
            for (total, &channel) in sum.iter_mut().zip(px) {
                *total += u32::from(channel);
            }
            sum[4] += 1;
        }
    }
    let data = sums
        .iter()
        .flat_map(|sum| sum.at(..4).iter().map(|total| (total / sum[4]) as u8))
        .collect();
    Rgba8 {
        width,
        height,
        data,
    }
}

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
