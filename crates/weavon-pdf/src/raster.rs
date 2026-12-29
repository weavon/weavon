//! PDF page scenes and raster images for preflight and document readers.
use weavon_core::{Error, Result};
use weavon_font::{Face, FontLimits};
use weavon_pages::{Color, Page, PageItem, PathOp, VectorPath};
use weavon_vector::{self as v, Item, Paint, PathSeg, Rgba8, Scene, Transform};

fn limit() -> Error {
    Error::Option("The page or the preflight output exceeds the size limit.".into())
}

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

/// Makes a label in page coordinates.
pub fn text(label: &str, size: f64, transform: Transform, paint: Paint, opacity: f64) -> Item {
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

/// Builds one page scene and reports images without a decoder.
pub fn scene(
    page: &Page,
    pages: &mut crate::PdfPages<'_>,
    render: bool,
    unsupported: &mut Vec<(usize, weavon_pages::Rect)>,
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
                    unsupported.push((index, image.bbox));
                }
            }
            _ => {}
        }
    }
    Ok(scene)
}

/// Renders a page over an opaque white background.
pub fn render(scene: &Scene, scale: f64) -> Result<Rgba8> {
    let limits = v::SvgLimits::default();
    let font = Face::parse(weavon_data::fonts::arimo_regular(), &FontLimits::default())
        .map_err(|_| limit())?;
    let mut image = v::render(
        scene,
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
    Ok(image)
}

/// Returns a single page as a PNG, with the same scale as a preflight preview.
pub fn png(bytes: &[u8], page: u32, dpi: f32, cx: &weavon_core::Context) -> Result<Vec<u8>> {
    let number = weavon_pages::PageNumber::new(page).ok_or_else(limit)?;
    let mut pages = crate::extract_pdf_pages(bytes, cx)?;
    pages.select(&[number])?;
    let (page, _) = pages.next_for_preflight()?.ok_or_else(limit)?;
    let scene = scene(&page, &mut pages, true, &mut Vec::new())?;
    let image = render(&scene, f64::from(dpi / 72.))?;
    let png = v::encode_png(&image).map_err(|_| limit())?;
    if png.len() as u64 > cx.limits.max_output_size {
        return Err(limit());
    }
    Ok(png)
}
