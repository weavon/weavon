use crate::color::Affine;
use crate::face::{Face, GlyphId, tag};
use crate::reader::{
    binary_search, find_range, i8_at, i16_at, offset32_at, slice, tag_at, tail, u8_at, u16_at,
    u32_at,
};

const MAX_STRIKES: usize = 256;

const MAX_IMAGE_SIDE: u32 = 4096;

/// A PNG image that shows a glyph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphBitmap<'a> {
    /// The bytes of the PNG file. Only the size in its header is checked.
    pub png: &'a [u8],
    /// The width of the image in pixels.
    pub width: u32,
    /// The height of the image in pixels.
    pub height: u32,
    /// The font size in pixels for which the font has the image.
    pub pixels_per_em: u16,
    /// The place of the image in font units.
    ///
    /// The transformation maps a square to the place of the image. The point
    /// (0, 0) is the bottom left corner of the image, and (1, 1) is the top
    /// right corner. `xx` is negative for an image that the font mirrors.
    pub placement: Affine,
}

struct SbixImage<'a> {
    png: &'a [u8],
    x: i16,
    y: i16,
    mirrored: bool,
}

impl<'a> Face<'a> {
    /// Returns true when the font draws glyphs in color layers or as PNG
    /// images.
    pub fn has_pictures(&self) -> bool {
        self.find_table(tag::COLR).is_some()
            || (self.has_bitmap_tables()
                && (0..self.num_glyphs())
                    .any(|glyph| self.glyph_bitmap(GlyphId(glyph), 0).is_some()))
    }

    /// Returns the PNG image of `glyph` for a font size in pixels.
    ///
    /// The result is the smallest image that is large enough, or else the
    /// largest image. The result is `None` when the font has no image for the
    /// glyph, or has only images that have other formats, are too large or
    /// have a damaged header.
    pub fn glyph_bitmap(&self, glyph: GlyphId, pixels_per_em: u16) -> Option<GlyphBitmap<'a>> {
        if glyph.0 >= self.num_glyphs() {
            return None;
        }
        let nearest = |bitmap: &GlyphBitmap<'_>| match bitmap.pixels_per_em {
            size if size >= pixels_per_em => (false, size),
            size => (true, u16::MAX - size),
        };
        let sbix = self.find_table(tag::SBIX).and_then(|sbix| {
            let strikes = offset32_at(sbix, 4)?.min(MAX_STRIKES);
            (0..strikes)
                .filter_map(|i| self.sbix_bitmap(tail(sbix, offset32_at(sbix, 8 + 4 * i)?)?, glyph))
                .min_by_key(nearest)
        });
        sbix.or_else(|| {
            let index = self.find_table(tag::CBLC)?;
            let data = self.find_table(tag::CBDT)?;
            let strikes = offset32_at(index, 4)?.min(MAX_STRIKES);
            (0..strikes)
                .filter_map(|i| self.cbdt_bitmap(index, data, slice(index, 8 + 48 * i, 48)?, glyph))
                .min_by_key(nearest)
        })
    }

    fn sbix_bitmap(&self, strike: &'a [u8], glyph: GlyphId) -> Option<GlyphBitmap<'a>> {
        let pixels_per_em = u16_at(strike, 0).filter(|&v| v > 0)?;
        let image = self.sbix_image(strike, glyph, true)?;
        let (width, height) = png_size(image.png)?;
        // The image starts at the corner of the outline, when there is one.
        let corner = self.bbox(glyph).unwrap_or_default();
        let scale = f32::from(self.units_per_em()) / f32::from(pixels_per_em);
        let left = f32::from(corner.x_min) + f32::from(image.x) * scale;
        let image_width = width as f32 * scale;
        Some(GlyphBitmap {
            png: image.png,
            width,
            height,
            pixels_per_em,
            placement: Affine {
                xx: if image.mirrored {
                    -image_width
                } else {
                    image_width
                },
                yx: 0.0,
                xy: 0.0,
                yy: height as f32 * scale,
                dx: if image.mirrored {
                    left + image_width
                } else {
                    left
                },
                dy: f32::from(corner.y_min) + f32::from(image.y) * scale,
            },
        })
    }

    /// Apple Color Emoji uses the kind `flip`, which mirrors the image of
    /// another glyph. The specification does not have this kind.
    fn sbix_image(&self, strike: &'a [u8], glyph: GlyphId, follow: bool) -> Option<SbixImage<'a>> {
        let entry = 4 + 4 * usize::from(glyph.0);
        let data = strike.get(offset32_at(strike, entry)?..offset32_at(strike, entry + 4)?)?;
        match &tag_at(data, 4)? {
            b"png " => Some(SbixImage {
                png: tail(data, 8)?,
                x: i16_at(data, 0)?,
                y: i16_at(data, 2)?,
                mirrored: false,
            }),
            kind @ (b"dupe" | b"flip") if follow => {
                let other = u16_at(data, 8).filter(|&g| g < self.num_glyphs())?;
                let image = self.sbix_image(strike, GlyphId(other), false)?;
                Some(SbixImage {
                    mirrored: kind == b"flip",
                    ..image
                })
            }
            _ => None,
        }
    }

    fn cbdt_bitmap(
        &self,
        index: &'a [u8],
        data: &'a [u8],
        strike: &[u8],
        glyph: GlyphId,
    ) -> Option<GlyphBitmap<'a>> {
        let (columns, rows) = (u8_at(strike, 44)?, u8_at(strike, 45)?);
        let vertical_only = u8_at(strike, 47)? & 3 == 2;
        if columns == 0 || rows == 0 || vertical_only {
            return None;
        }
        let ranges = tail(index, offset32_at(strike, 0)?)?;
        let record = find_range(ranges, 0, offset32_at(strike, 8)?, 8, glyph.0)?;
        let table = tail(ranges, offset32_at(ranges, record + 4)?)?;
        let image = cblc_image(table, glyph.0 - u16_at(ranges, record)?, glyph)?;
        let data = tail(data, offset32_at(table, 4)?)?.get(image.range)?;
        // The two kinds of metrics start with the same four fields.
        let (metrics, png) = match u16_at(table, 2)? {
            17 => (data, tail(data, 5)?),
            18 => (data, tail(data, 8)?),
            19 => (image.shared_metrics?, data),
            _ => return None,
        };
        let png = slice(png, 4, offset32_at(png, 0)?)?;
        let (width, height) = png_size(png)?;
        let units = f32::from(self.units_per_em());
        let (scale_x, scale_y) = (units / f32::from(columns), units / f32::from(rows));
        let image_height = f32::from(u8_at(metrics, 0)?) * scale_y;
        Some(GlyphBitmap {
            png,
            width,
            height,
            pixels_per_em: u16::from(rows),
            placement: Affine {
                xx: f32::from(u8_at(metrics, 1)?) * scale_x,
                yx: 0.0,
                xy: 0.0,
                yy: image_height,
                dx: f32::from(i8_at(metrics, 2)?) * scale_x,
                dy: f32::from(i8_at(metrics, 3)?) * scale_y - image_height,
            },
        })
    }
}

struct CblcImage<'a> {
    range: std::ops::Range<usize>,
    shared_metrics: Option<&'a [u8]>,
}

fn cblc_image(table: &[u8], index_in_range: u16, glyph: GlyphId) -> Option<CblcImage<'_>> {
    let index_in_range = usize::from(index_in_range);
    let find_glyph = |start: usize, count: usize, size: usize| {
        binary_search(table, start, count, size, |at| {
            Some(u16_at(table, at)?.cmp(&glyph.0))
        })
    };
    let own_size = |start: usize, end: usize| CblcImage {
        range: start..end,
        shared_metrics: None,
    };
    let same_size = |index: usize| {
        let size = offset32_at(table, 8)?;
        let start = index.checked_mul(size)?;
        Some(CblcImage {
            range: start..start.checked_add(size)?,
            shared_metrics: Some(slice(table, 12, 8)?),
        })
    };
    match u16_at(table, 0)? {
        1 => {
            let entry = 8 + 4 * index_in_range;
            Some(own_size(
                offset32_at(table, entry)?,
                offset32_at(table, entry + 4)?,
            ))
        }
        2 => same_size(index_in_range),
        3 => {
            let entry = 8 + 2 * index_in_range;
            Some(own_size(
                usize::from(u16_at(table, entry)?),
                usize::from(u16_at(table, entry + 2)?),
            ))
        }
        4 => {
            let entry = find_glyph(12, offset32_at(table, 8)?, 4)?;
            Some(own_size(
                usize::from(u16_at(table, entry + 2)?),
                usize::from(u16_at(table, entry + 6)?),
            ))
        }
        5 => same_size((find_glyph(24, offset32_at(table, 20)?, 2)? - 24) / 2),
        _ => None,
    }
}

fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || slice(png, 12, 4)? != b"IHDR" {
        return None;
    }
    let side = |at: usize| u32_at(png, at).filter(|side| (1..=MAX_IMAGE_SIDE).contains(side));
    Some((side(16)?, side(20)?))
}
