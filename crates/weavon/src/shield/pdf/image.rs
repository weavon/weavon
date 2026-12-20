use std::io::Read;

use flate2::read::ZlibDecoder;

use super::filter::{FilterError, decode};
use super::lex::Object;
use super::{Document, Message, Sink, Site};

/// The most bytes that the scan reads to find the images with one color.
pub(super) const MAX_IMAGE_BYTES: u64 = 1 << 29;

impl Document<'_> {
    /// Tells if the image object `number` has no data or one color, so it
    /// cannot be the picture of a page with text. The scan does not decode the
    /// filters of photographs and fax pages, so it takes such an image as a
    /// picture.
    pub(super) fn is_blank_image(&self, sink: &mut Sink<'_>, number: u32, site: &Site) -> bool {
        if let Some(&blank) = self.blank_images.borrow().get(&number) {
            return blank;
        }
        let reference = Object::Ref(number);
        let Object::Stream(dict, start, end) = self.resolve(&reference) else {
            return true;
        };
        let filters: Vec<&str> = self
            .items(dict, "Filter")
            .iter()
            .filter_map(|item| self.resolve(item).name())
            .collect();
        let data = self.bytes.get(*start..*end).unwrap_or(&[]);
        let height = self.whole(dict, "Height").unwrap_or(0);
        let mut room = self.image_budget.get();
        let blank = match is_one_color(&filters, data, height, &mut room) {
            Ok(blank) => blank,
            Err(FilterError::Corrupt(_)) => true,
            Err(FilterError::Unsupported(_)) => false,
            Err(FilterError::TooLarge) => {
                sink.note(site, Message::StreamLimit);
                false
            }
        };
        self.image_budget.set(room);
        self.blank_images.borrow_mut().insert(number, blank);
        blank
    }
}

/// A multiple of the bytes of one pixel in the usual image formats.
const PIXEL_STEP: usize = 84;

/// Tells if the pixels of an image with `height` rows have one color. A row
/// can start with the number of its predictor. The test takes the bytes that
/// it reads out of `room`.
fn is_one_color(
    filters: &[&str],
    data: &[u8],
    height: usize,
    room: &mut u64,
) -> Result<bool, FilterError> {
    let (last, first) = match filters.split_last() {
        Some((&("FlateDecode" | "Fl"), first)) => (true, first),
        _ => (false, filters),
    };
    let mut data = std::borrow::Cow::Borrowed(data);
    for name in first {
        data = decode(name, &data, *room)?.into();
        *room = room.saturating_sub(data.len() as u64);
    }
    let mut reader: Box<dyn Read + '_> = if last {
        Box::new(ZlibDecoder::new(&*data))
    } else {
        Box::new(&*data)
    };
    let mut different = 0;
    let mut buffer = [0; 1 << 14];
    let mut kept = 0;
    while let Ok(read @ 1..) = reader.read(buffer.get_mut(kept..).unwrap_or(&mut [])) {
        *room = room.checked_sub(read as u64).ok_or(FilterError::TooLarge)?;
        let bytes = buffer.get(..kept + read).unwrap_or(&[]);
        let later = bytes.get(PIXEL_STEP..).unwrap_or(&[]);
        different += bytes.iter().zip(later).filter(|(a, b)| a != b).count();
        if different > PIXEL_STEP + 2 * height {
            return Ok(false);
        }
        let end = kept + read;
        kept = end.min(PIXEL_STEP);
        buffer.copy_within(end - kept..end, 0);
    }
    Ok(true)
}
