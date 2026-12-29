use crate::Result;
use weavon::ast::slicing::{CopyExt as _, SliceExt as _};
use weavon_pdf::raster::text;
use weavon_vector::{self as v, Paint, Rgba8, Scene, Transform};

use super::{DPI, Finding, UNSUPPORTED, limit};

fn ink(f: &Finding) -> [u8; 4] {
    if f.diagnostic.code == UNSUPPORTED {
        [128, 128, 128, 255]
    } else {
        [255, 0, 0, 255]
    }
}

pub(super) fn page(mut scene: Scene, findings: &[Finding], k: u32) -> Result<Rgba8> {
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
    let mut image = weavon_pdf::raster::render(&scene, scale / f64::from(k))?;
    for f in findings.iter().filter(|_| k == 1) {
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

use weavon::pdf_tools::MAX_SHEET;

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
