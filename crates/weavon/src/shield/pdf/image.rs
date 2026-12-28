use std::borrow::Cow;
use std::io::Read;

use flate2::read::ZlibDecoder;
use weavon_ast::slicing::SliceExt as _;

use super::object::{Dict, Object};
use super::streams::{FilterError, decode};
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

/// A mask can hold the shape of the text when the image has one color.
const PARTS: [&str; 3] = ["", "SMask", "Mask"];

impl Document<'_> {
    fn image_part(&self, number: u32, key: &str) -> Option<&Object> {
        let &index = self.current.get(&(number as usize))?;
        let image = self.resolve(&self.revisions.at(index).object);
        if key.is_empty() {
            return Some(image);
        }
        self.value(image.dict()?, key)
            .filter(|mask| matches!(mask, Object::Stream(..)))
    }

    /// Returns the width and the height of the largest part of an image.
    pub(super) fn image_pixels(&self, number: u32) -> Option<(f64, f64)> {
        let mut largest: Option<(f64, f64)> = None;
        for key in PARTS {
            if let Some(dict) = self.image_part(number, key).and_then(Object::dict)
                && let Some(width) = self.number(dict, "Width")
                && let Some(height) = self.number(dict, "Height")
                && largest.is_none_or(|(most, high)| width * height > most * high)
            {
                largest = Some((width, height));
            }
        }
        largest
    }

    /// Tells if the image object `number` has no data or one color, so it
    /// cannot be the picture of a page with text. The scan does not decode the
    /// filters of photographs and fax pages, so it takes such an image as a
    /// picture.
    #[inline(never)]
    pub(super) fn is_blank_image(&self, sink: &mut Sink<'_>, number: u32, site: &Site) -> bool {
        let name = number.to_string();
        if let Some(&blank) = self.blank_images.borrow().get(&name) {
            return blank;
        }
        let mut blank = true;
        for key in PARTS {
            let Some(part) = self.image_part(number, key) else {
                continue;
            };
            blank = match self.has_one_color(part) {
                Ok(blank) => blank,
                Err(FilterError::Corrupt(_)) => true,
                Err(FilterError::Unsupported(_)) => false,
                Err(FilterError::TooLarge) => {
                    sink.note(site, Message::StreamLimit);
                    false
                }
            };
            if !blank {
                break;
            }
        }
        self.blank_images.borrow_mut().insert(&name, blank);
        blank
    }

    fn has_one_color(&self, image: &Object) -> Result<bool, FilterError> {
        let Object::Stream(dict, start, end) = image else {
            return Ok(true);
        };
        let mut data = Cow::Borrowed(self.bytes.get(*start..*end).unwrap_or(&[]));
        let buffer = MIN_BUFFER + BUFFER_RATIO * data.len() as u64;
        let mut filters = self.filters(dict).names;
        let inflate = filters.pop_if(|name| matches!(*name, "FlateDecode" | "Fl"));
        for name in filters {
            let left = self.image_budget.get();
            let limit = buffer.min(self.max_stream).min(left);
            let mut decoded = Vec::new();
            let result = decode(name, &data, limit, &self.image_budget, &mut decoded);
            if let Err(FilterError::Corrupt(_) | FilterError::TooLarge) = result {
                self.image_budget.set(left - limit);
            }
            result?;
            data = decoded.into();
        }
        let mut plain = &*data;
        let mut decoder;
        let reader: &mut dyn Read = if inflate.is_some() {
            decoder = ZlibDecoder::new(plain);
            &mut decoder
        } else {
            &mut plain
        };
        self.compare(reader, &self.rows(dict))
    }

    fn rows(&self, dict: &Dict) -> Rows {
        let whole = |dict, key, default| self.whole(dict, key).unwrap_or(default);
        let parameters = self
            .items(dict, "DecodeParms")
            .last()
            .and_then(|item| self.resolve(item).dict());
        let predictor = parameters.map_or(1, |parameters| whole(parameters, "Predictor", 1));
        let (dict, width) = match parameters {
            Some(parameters) if predictor > 1 => (parameters, "Columns"),
            _ => (dict, "Width"),
        };
        let bits = whole(dict, "BitsPerComponent", 8);
        let pixel = whole(dict, "Colors", 1).saturating_mul(bits);
        let tag = usize::from(predictor >= 10);
        Rows {
            length: pixel
                .saturating_mul(whole(dict, width, 1))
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
            for (index, (a, b)) in bytes.iter().zip(later).enumerate() {
                let at = at + index;
                if a != b && !rows.skip(at) && !rows.skip(at + PIXEL_STEP) {
                    different += 1;
                }
            }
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
