use std::borrow::Cow;
use std::io::Read;

use flate2::read::ZlibDecoder;
use weavon_ast::slicing::SliceExt as _;

use super::filter::{FilterError, decode};
use super::lex::{Dict, Object};
use super::{Document, Message, Sink, Site};

/// The scan reads this many bytes to find the images with one color, and more
/// for a large file, because each page of a long scan has empty margins.
const MIN_IMAGE_BYTES: u64 = 1 << 29;

/// The scan reads the last Flate filter of an image in small parts. It keeps
/// the data of each other filter, up to the most that a run-length filter can
/// give, because real images do not need more.
const BUFFER_RATIO: u64 = 64;
const MIN_BUFFER: u64 = 1 << 20;

pub(super) fn byte_limit(file: &[u8]) -> u64 {
    MIN_IMAGE_BYTES + 16 * file.len() as u64
}

impl Document<'_> {
    /// Returns an image and its masks. A mask can hold the shape of the text
    /// when the image has one color.
    fn image_parts(&self, number: u32) -> impl Iterator<Item = &Object> {
        let image = self
            .current
            .get(&(number as usize))
            .map(|&index| self.resolve(&self.revisions.at(index).object));
        let masks = ["SMask", "Mask"]
            .into_iter()
            .filter_map(move |key| self.value(image?.dict()?, key))
            .filter(|mask| matches!(mask, Object::Stream(..)));
        image.into_iter().chain(masks)
    }

    /// Returns the width and the height of the largest part of an image.
    pub(super) fn image_pixels(&self, number: u32) -> Option<(f64, f64)> {
        self.image_parts(number)
            .filter_map(|part| {
                let size = |key| self.value(part.dict()?, key)?.number();
                Some((size("Width")?, size("Height")?))
            })
            .reduce(|first, second| {
                if second.0 * second.1 > first.0 * first.1 {
                    second
                } else {
                    first
                }
            })
    }

    /// Tells if the image object `number` has no data or one color, so it
    /// cannot be the picture of a page with text. The scan does not decode the
    /// filters of photographs and fax pages, so it takes such an image as a
    /// picture.
    pub(super) fn is_blank_image(&self, sink: &mut Sink<'_>, number: u32, site: &Site) -> bool {
        if let Some(&blank) = self.blank_images.borrow().get(&number) {
            return blank;
        }
        let blank = self
            .image_parts(number)
            .all(|part| match self.has_one_color(part) {
                Ok(blank) => blank,
                Err(FilterError::Corrupt(_)) => true,
                Err(FilterError::Unsupported(_)) => false,
                Err(FilterError::TooLarge) => {
                    sink.note(site, Message::StreamLimit);
                    false
                }
            });
        self.blank_images.borrow_mut().insert(number, blank);
        blank
    }

    fn has_one_color(&self, image: &Object) -> Result<bool, FilterError> {
        let Object::Stream(dict, start, end) = image else {
            return Ok(true);
        };
        let filters: Vec<&str> = self
            .items(dict, "Filter")
            .iter()
            .filter_map(|item| self.resolve(item).name())
            .collect();
        let (last, first) = match filters.split_last() {
            Some((&("FlateDecode" | "Fl"), first)) => (true, first),
            _ => (false, &filters[..]),
        };
        let mut data = Cow::Borrowed(self.bytes.get(*start..*end).unwrap_or(&[]));
        let buffer = MIN_BUFFER + BUFFER_RATIO * data.len() as u64;
        for name in first {
            let left = self.image_budget.get();
            let limit = buffer.min(self.max_stream).min(left);
            let decoded = decode(name, &data, limit);
            let read = match &decoded {
                Ok(decoded) => decoded.len() as u64,
                Err(FilterError::Unsupported(_)) => 0,
                Err(_) => limit,
            };
            self.image_budget.set(left - read);
            data = decoded?.into();
        }
        if last {
            self.compare(&mut ZlibDecoder::new(&*data), &self.rows(dict))
        } else {
            self.compare(&mut &*data, &self.rows(dict))
        }
    }

    fn rows(&self, dict: &Dict) -> Rows {
        let whole = |dict, key, default| self.whole(dict, key).unwrap_or(default);
        let parameters = match self.value(dict, "DecodeParms") {
            Some(Object::Array(items)) => items.last().map(|item| self.resolve(item)),
            other => other,
        }
        .and_then(Object::dict);
        let predictor = parameters.map_or(1, |parameters| whole(parameters, "Predictor", 1));
        let (dict, columns) = match parameters {
            Some(parameters) if predictor > 1 => (parameters, whole(parameters, "Columns", 1)),
            _ => (dict, whole(dict, "Width", 1)),
        };
        let bits = whole(dict, "BitsPerComponent", 8);
        let pixel = whole(dict, "Colors", 1).saturating_mul(bits);
        let tag = usize::from(predictor >= 10);
        Rows {
            length: pixel
                .saturating_mul(columns)
                .div_ceil(8)
                .saturating_add(tag),
            start: if predictor > 1 {
                pixel.div_ceil(8).saturating_add(tag)
            } else {
                0
            },
            end: usize::from(bits < 8),
        }
    }

    /// Tells if the bytes of `reader` repeat. The test charges the bytes that
    /// it reads to the limit for images.
    fn compare(&self, reader: &mut dyn Read, rows: &Rows) -> Result<bool, FilterError> {
        let mut different = 0;
        let mut buffer = [0; 1 << 14];
        let (mut at, mut kept) = (0, 0);
        while let Ok(read @ 1..) = reader.read(buffer.get_mut(kept..).unwrap_or(&mut [])) {
            let left = self.image_budget.get().checked_sub(read as u64);
            self.image_budget.set(left.unwrap_or(0));
            left.ok_or(FilterError::TooLarge)?;
            let end = kept + read;
            let bytes = buffer.get(..end).unwrap_or(&[]);
            let later = bytes.get(PIXEL_STEP..).unwrap_or(&[]);
            different += (at..)
                .zip(bytes.iter().zip(later))
                .filter(|&(at, (a, b))| a != b && !rows.skip(at) && !rows.skip(at + PIXEL_STEP))
                .count();
            if different > PIXEL_STEP {
                return Ok(false);
            }
            kept = end.min(PIXEL_STEP);
            buffer.copy_within(end - kept..end, 0);
            at += end - kept;
        }
        Ok(true)
    }
}

/// A multiple of the bytes of one pixel in the usual image formats.
const PIXEL_STEP: usize = 168;

/// The rows of the image data. The first bytes of a row can hold the predictor
/// and a pixel that is not a difference, and the last byte can have padding.
struct Rows {
    length: usize,
    start: usize,
    end: usize,
}

impl Rows {
    fn skip(&self, at: usize) -> bool {
        let at = at % self.length.max(1);
        at < self.start || at + self.end >= self.length
    }
}
