//! The files of `\pdfximage` and of the special `psfile`. The engine reads the
//! size of a picture and not its contents.

use std::rc::Rc;

use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::files::BYTES_PER_STEP;
use crate::node::{RUNNING, Rule};
use crate::pdf::pages::{PageBoxes, PdfFile};
use crate::postscript::Picture;
use crate::primitives::IntParam;
use crate::scaled::{Scaled, rounded_quotient};

/// The number of scaled points in a point of PDF, which is 1/72 inch.
pub(crate) const BIG_POINT: f64 = 7227.0 * 65_536.0 / 7200.0;

/// The format of the file of an [`Image`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    /// A PNG file.
    Png,
    /// A JPEG file.
    Jpeg,
    /// One page of a PDF file.
    Pdf,
    /// An encapsulated PostScript file. Only the DVI mode has it.
    PostScript,
}

/// A picture file, from `\pdfximage` or from the special `psfile` of dvips.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    /// The name with which the [`Host`](weavon_core::Host) found the file.
    pub path: Rc<str>,
    /// The format.
    pub kind: ImageKind,
    /// The number of the page. The first page is 1.
    pub page: u32,
    /// The number of pages in the file.
    pub pages: u32,
    /// The natural width.
    pub width: Scaled,
    /// The natural height.
    pub height: Scaled,
    /// The left, lower, right and upper side of the part that the image shows.
    /// The unit is a pixel, or a point of PDF for a page of a PDF file and for
    /// a PostScript file.
    pub bounds: [f64; 4],
    /// The clockwise turn of the page in degrees, which is 0, 90, 180 or 270.
    pub rotation: u16,
    /// The entries that the program adds to the image dictionary.
    pub attributes: Rc<str>,
    pub(super) color_depth: u8,
}

/// Rounds a size. As in pdfTeX, a picture can be larger than the largest
/// dimension of a program.
fn natural(size: f64) -> Scaled {
    Scaled(size.round() as i32)
}

impl Image {
    /// The bounds of a page of a PDF file. A bitmap has none.
    pub(super) fn page_bounds(&self) -> [Scaled; 4] {
        let [left, bottom, right, top] = self.bounds;
        match self.kind {
            ImageKind::Pdf => {
                let [x, y, width, height] = [left, bottom, right - left, top - bottom]
                    .map(|side| natural(side * BIG_POINT));
                [x, y, x + width, y + height]
            }
            _ => [Scaled::ZERO; 4],
        }
    }

    /// The numbers whose ratio a size keeps. As in pdfTeX, the size of a bitmap
    /// in pixels is the ratio, also when the pixels are not square.
    fn ratio(&self) -> (i64, i64) {
        let [_, _, columns, rows] = self.bounds;
        match self.kind {
            ImageKind::Png | ImageKind::Jpeg => (columns as i64, rows as i64),
            _ => (self.width.0.into(), self.height.0.into()),
        }
    }

    /// The size on a page. A size that the program does not give comes from the
    /// ratio of the image.
    pub(super) fn scaled_size(&self, asked: Rule) -> Rule {
        let (columns, rows) = self.ratio();
        let ratio = |size: Scaled, one: i64, other: i64| {
            let scaled = rounded_quotient(i64::from(size.0) * one, other).unwrap_or(0);
            Scaled(scaled.clamp(0, i64::from(i32::MAX)) as i32)
        };
        let has = |size: Scaled| size != RUNNING;
        let depth = if has(asked.depth) {
            asked.depth
        } else {
            Scaled::ZERO
        };
        match (has(asked.width), has(asked.height)) {
            (true, true) => Rule { depth, ..asked },
            (true, false) => Rule {
                width: asked.width,
                height: ratio(asked.width, rows, columns) - depth,
                depth,
            },
            (false, true) => Rule {
                width: ratio(asked.height + depth, columns, rows),
                height: asked.height,
                depth,
            },
            (false, false) => Rule {
                width: self.width,
                height: self.height - depth,
                depth,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ImageBox {
    Media,
    Crop,
    Bleed,
    Trim,
    Art,
}

impl ImageBox {
    pub(super) const WORDS: [(&str, ImageBox); 5] = [
        ("mediabox", ImageBox::Media),
        ("cropbox", ImageBox::Crop),
        ("bleedbox", ImageBox::Bleed),
        ("trimbox", ImageBox::Trim),
        ("artbox", ImageBox::Art),
    ];

    /// `\pdfpagebox` counts the boxes from 1.
    fn of_number(number: i32) -> Option<ImageBox> {
        let index = usize::try_from(number).ok()?.checked_sub(1)?;
        Self::WORDS.get(index).map(|(_, kind)| *kind)
    }
}

pub(super) enum PageChoice {
    Number(i32),
    /// The name of a destination, which the reader does not know.
    Named,
}

pub(super) struct ImageRequest {
    pub(super) path: Rc<str>,
    pub(super) page: PageChoice,
    pub(super) page_box: Option<ImageBox>,
    pub(super) attributes: Rc<str>,
}

/// The size of a bitmap in pixels, and its pixels in one inch when the file
/// has them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bitmap {
    kind: ImageKind,
    size: [u32; 2],
    density: Option<[f64; 2]>,
    color_depth: u8,
}

const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The start of a PostScript file, and of one that has a picture for the screen.
const POSTSCRIPT_STARTS: [&[u8]; 2] = [b"%!", b"\xc5\xd0\xd3\xc6"];

fn number_at<const N: usize>(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes: &[u8; N] = bytes.get(at..)?.first_chunk()?;
    Some(
        bytes
            .iter()
            .fold(0, |sum, byte| sum << 8 | u32::from(*byte)),
    )
}

/// Reads the chunks of a PNG file up to its first data.
fn read_png(bytes: &[u8]) -> Option<Bitmap> {
    const METER: f64 = 0.0254;
    let mut at = PNG_START.len();
    let mut bitmap = None;
    while let Some(size) = number_at::<4>(bytes, at) {
        let kind = bytes.get(at + 4..at + 8)?;
        let data = at + 8;
        match kind {
            b"IHDR" => {
                bitmap = Some(Bitmap {
                    kind: ImageKind::Png,
                    size: [
                        number_at::<4>(bytes, data)?,
                        number_at::<4>(bytes, data + 4)?,
                    ],
                    density: None,
                    color_depth: *bytes.get(data + 8)?,
                });
            }
            b"pHYs" if bytes.get(data + 8) == Some(&1) => {
                let density = [
                    number_at::<4>(bytes, data)?,
                    number_at::<4>(bytes, data + 4)?,
                ];
                let density = density.map(|count| (f64::from(count) * METER).round());
                bitmap.as_mut()?.density = Some(density);
            }
            b"IDAT" | b"IEND" => break,
            _ => {}
        }
        at = data.checked_add(size as usize)?.checked_add(4)?;
    }
    bitmap
}

/// Reads the segments of a JPEG file up to its frame.
fn read_jpeg(bytes: &[u8]) -> Option<Bitmap> {
    const INCH: f64 = 2.54;
    let mut density = None;
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        let data = at + 4;
        match marker {
            // A marker can have more than one byte 255 before it.
            0xff => {
                at += 1;
                continue;
            }
            0x01 | 0xd0..=0xd7 => {
                at += 2;
                continue;
            }
            0xc0..=0xcf if ![0xc4, 0xc8, 0xcc].contains(&marker) => {
                return Some(Bitmap {
                    kind: ImageKind::Jpeg,
                    size: [
                        number_at::<2>(bytes, data + 3)?,
                        number_at::<2>(bytes, data + 1)?,
                    ],
                    density,
                    color_depth: *bytes.get(data)?,
                });
            }
            0xe0 if bytes.get(data..)?.starts_with(b"JFIF\0") => {
                let counts = [
                    number_at::<2>(bytes, data + 8)?,
                    number_at::<2>(bytes, data + 10)?,
                ];
                density = match bytes.get(data + 7)? {
                    1 => Some(counts.map(f64::from)),
                    2 => Some(counts.map(|count| f64::from(count) * INCH)),
                    _ => None,
                };
            }
            _ => {}
        }
        at = at + 2 + number_at::<2>(bytes, at + 2)? as usize;
    }
}

/// The natural size of a bitmap. A file with no density has the density of
/// `\pdfimageresolution`.
fn natural_size(bitmap: &Bitmap, resolution: i32) -> [f64; 2] {
    let default = match resolution {
        1..=65_535 => f64::from(resolution),
        _ => 72.0,
    };
    let density = bitmap
        .density
        .filter(|density| density.iter().all(|count| *count > 0.0));
    let density = density.unwrap_or([default; 2]);
    let size = |axis: usize| f64::from(bitmap.size[axis]) * 72.0 / density[axis] * BIG_POINT;
    [size(0), size(1)]
}

impl Engine<'_> {
    /// Reads the size of a picture. Returns `None` after a problem.
    pub(super) fn read_image(&mut self, request: ImageRequest) -> Run<Option<Image>> {
        let name = request.path.replace('"', "");
        let Some((path, bytes)) = self.read_host_file(&name, "")? else {
            self.report(Problem::FileNotFound, name)?;
            return Ok(None);
        };
        let image = self.image_of(path, &bytes, &request)?;
        if image.is_none() {
            self.report(Problem::BadImage, name)?;
        }
        Ok(image)
    }

    fn image_of(
        &mut self,
        path: String,
        bytes: &[u8],
        request: &ImageRequest,
    ) -> Run<Option<Image>> {
        self.add_output(path.len() + size_of::<Image>())?;
        let image = if let Some(start) = pdf_start(bytes) {
            self.read_pdf_page(&bytes[start..], request, path.into())?
        } else {
            self.read_bitmap(bytes, request, path.into())
        };
        let is_usable = |image: &Image| {
            let sizes = [image.width, image.height];
            sizes.iter().all(|size| Scaled::ZERO < *size)
        };
        Ok(image.filter(is_usable))
    }

    /// Reads the file of the special `psfile`. The special gives the part of the
    /// picture, because a PostScript file has no size that is always correct.
    pub(crate) fn read_picture(&mut self, picture: &Picture) -> Run<Option<Image>> {
        let Some((path, bytes)) = self.read_host_file(&picture.path, "")? else {
            return Ok(None);
        };
        let [left, lower, right, upper] = picture.bounds;
        let [width, height] = [right - left, upper - lower].map(|size| natural(size * BIG_POINT));
        if POSTSCRIPT_STARTS
            .iter()
            .any(|start| bytes.starts_with(start))
        {
            self.add_output(path.len() + size_of::<Image>())?;
            return Ok(Some(Image {
                path: path.into(),
                kind: ImageKind::PostScript,
                page: 1,
                pages: 1,
                width,
                height,
                bounds: picture.bounds,
                rotation: 0,
                attributes: "".into(),
                color_depth: 0,
            }));
        }
        let request = ImageRequest {
            path: picture.path.clone(),
            page: PageChoice::Number(1),
            page_box: None,
            attributes: "".into(),
        };
        let image = self.image_of(path, &bytes, &request)?;
        Ok(image.map(|image| {
            let [_, _, columns, rows] = image.bounds;
            let in_pixels = |size: Scaled, count: f64| count * BIG_POINT / f64::from(size.0);
            let (x, y) = match image.kind {
                ImageKind::Pdf | ImageKind::PostScript => (1.0, 1.0),
                ImageKind::Png | ImageKind::Jpeg => (
                    in_pixels(image.width, columns),
                    in_pixels(image.height, rows),
                ),
            };
            Image {
                width,
                height,
                bounds: [left * x, lower * y, right * x, upper * y],
                ..image
            }
        }))
    }

    fn read_bitmap(
        &mut self,
        bytes: &[u8],
        request: &ImageRequest,
        path: Rc<str>,
    ) -> Option<Image> {
        let bitmap = if bytes.starts_with(PNG_START) {
            read_png(bytes)?
        } else if bytes.starts_with(b"\xff\xd8") {
            read_jpeg(bytes)?
        } else {
            return None;
        };
        let resolution = self.vars.int(IntParam::PdfImageResolution);
        let [width, height] = natural_size(&bitmap, resolution).map(natural);
        let [right, top] = bitmap.size.map(f64::from);
        Some(Image {
            path,
            kind: bitmap.kind,
            page: 1,
            pages: 1,
            width,
            height,
            bounds: [0.0, 0.0, right, top],
            rotation: 0,
            attributes: request.attributes.clone(),
            color_depth: bitmap.color_depth,
        })
    }

    fn read_pdf_page(
        &mut self,
        bytes: &[u8],
        request: &ImageRequest,
        path: Rc<str>,
    ) -> Run<Option<Image>> {
        let PageChoice::Number(page) = request.page else {
            return Ok(None);
        };
        let Ok(page) = u32::try_from(page) else {
            return Ok(None);
        };
        self.charge(bytes.len() / BYTES_PER_STEP)?;
        let Some(file) = PdfFile::open(self, bytes)? else {
            return Ok(None);
        };
        let Some((boxes, pages)) = file.find_page(self, page)? else {
            return Ok(None);
        };
        let [left, bottom, right, top] = self.page_box(&boxes, request.page_box);
        let sizes = [right - left, top - bottom].map(|size| natural(size * BIG_POINT));
        let [width, height] = match boxes.rotation {
            90 | 270 => [sizes[1], sizes[0]],
            _ => sizes,
        };
        Ok(Some(Image {
            path,
            kind: ImageKind::Pdf,
            page,
            pages,
            width,
            height,
            bounds: [left, bottom, right, top],
            rotation: boxes.rotation,
            attributes: request.attributes.clone(),
            color_depth: 0,
        }))
    }

    /// Selects a box as pdfTeX does. The old parameters are stronger than the
    /// word in the command, and that word is stronger than `\pdfpagebox`.
    fn page_box(&self, boxes: &PageBoxes, asked: Option<ImageBox>) -> [f64; 4] {
        let param = |param| ImageBox::of_number(self.vars.int(param));
        let kind = param(IntParam::PdfAlwaysUsePageBox)
            .or_else(|| param(IntParam::PdfForcePageBox))
            .or(asked)
            .or_else(|| param(IntParam::PdfPageBox))
            .unwrap_or(ImageBox::Crop);
        let crop = boxes.crop.unwrap_or(boxes.media);
        let page_box = match kind {
            ImageBox::Media => boxes.media,
            ImageBox::Crop => crop,
            ImageBox::Bleed => boxes.bleed.unwrap_or(crop),
            ImageBox::Trim => boxes.trim.unwrap_or(crop),
            ImageBox::Art => boxes.art.unwrap_or(crop),
        };
        let [left, bottom, right, top] = page_box;
        let media = boxes.media;
        [
            left.max(media[0]),
            bottom.max(media[1]),
            right.min(media[2]),
            top.min(media[3]),
        ]
    }
}

/// Finds the start of a PDF file, which can have other bytes before it.
fn pdf_start(bytes: &[u8]) -> Option<usize> {
    const SEARCHED: usize = 1024;
    let start = &bytes[..bytes.len().min(SEARCHED)];
    start.windows(5).position(|window| window == b"%PDF-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scaled::MAX_DIMEN;

    fn png(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut bytes = PNG_START.to_vec();
        for (kind, data) in chunks {
            bytes.extend((data.len() as u32).to_be_bytes());
            bytes.extend(*kind);
            bytes.extend(*data);
            bytes.extend([0; 4]);
        }
        bytes
    }

    const HEADER: &[u8] = &[0, 0, 0, 30, 0, 0, 0, 20, 8, 2, 0, 0, 0];

    #[test]
    fn a_png_file_has_its_size_and_its_density() {
        let density = |x: u32, unit| {
            let mut data = [x.to_be_bytes(), 11_811_u32.to_be_bytes()].concat();
            data.push(unit);
            let file = png(&[(b"IHDR", HEADER), (b"pHYs", &data), (b"IDAT", b"")]);
            read_png(&file).map(|bitmap| (bitmap.size, bitmap.density))
        };
        assert_eq!(density(5_906, 1), Some(([30, 20], Some([150.0, 300.0]))));
        assert_eq!(density(5_906, 0), Some(([30, 20], None)));
        let late = png(&[(b"IHDR", HEADER), (b"IDAT", b""), (b"pHYs", &[0; 9])]);
        assert_eq!(read_png(&late).map(|bitmap| bitmap.density), Some(None));
    }

    #[test]
    fn a_file_that_ends_early_has_no_size() {
        let file = png(&[(b"IHDR", HEADER), (b"IDAT", b"")]);
        assert!(read_png(&file).is_some());
        assert_eq!(read_png(&file[..PNG_START.len() + 12]), None);
        let huge = [PNG_START, &[0xff; 8]].concat();
        assert_eq!(read_png(&huge), None);

        let jpeg = b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\x01\0\x48\0\x90\0\0\
                     \xff\xff\xc0\0\x0b\x08\0\x14\0\x1e\x01\0\0\0";
        let bitmap = read_jpeg(jpeg).expect("the file has a frame");
        assert_eq!(bitmap.size, [30, 20]);
        assert_eq!(bitmap.density, Some([72.0, 144.0]));
        for end in 0..jpeg.len() - 4 {
            let whole = read_jpeg(&jpeg[..end]);
            assert!(whole.is_none() || end >= 32, "{end}");
        }
    }

    #[test]
    fn a_size_that_is_not_given_keeps_the_ratio() {
        let image = |kind, pixels: [f64; 2]| Image {
            path: "".into(),
            kind,
            page: 1,
            pages: 1,
            width: Scaled(3_000),
            height: Scaled(2_000),
            bounds: [0.0, 0.0, pixels[0], pixels[1]],
            rotation: 0,
            attributes: "".into(),
            color_depth: 8,
        };
        let page = image(ImageKind::Pdf, [1.0, 1.0]);
        let size = |width: Option<i32>, height: Option<i32>, depth: Option<i32>| {
            let or_running = |size: Option<i32>| size.map_or(RUNNING, Scaled);
            let asked = Rule {
                width: or_running(width),
                height: or_running(height),
                depth: or_running(depth),
            };
            let size = page.scaled_size(asked);
            (size.width.0, size.height.0, size.depth.0)
        };
        assert_eq!(size(None, None, None), (3_000, 2_000, 0));
        assert_eq!(size(Some(6_000), None, None), (6_000, 4_000, 0));
        assert_eq!(size(Some(6_000), None, Some(500)), (6_000, 3_500, 500));
        assert_eq!(size(None, Some(1_000), Some(1_000)), (3_000, 1_000, 1_000));
        assert_eq!(size(None, None, Some(500)), (3_000, 1_500, 500));
        assert_eq!(size(Some(1), Some(2), Some(3)), (1, 2, 3));
        assert_eq!(size(Some(0), None, None), (0, 0, 0));
        assert_eq!(size(Some(-5), None, None), (-5, 0, 0));
        assert_eq!(size(Some(MAX_DIMEN), None, None).1, 715_827_882);

        let bitmap = image(ImageKind::Png, [10.0, 40.0]);
        let asked = Rule {
            width: Scaled(100),
            height: RUNNING,
            depth: RUNNING,
        };
        assert_eq!(bitmap.scaled_size(asked).height, Scaled(400));
    }
}
