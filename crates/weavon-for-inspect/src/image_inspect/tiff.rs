//! TIFF and BigTIFF headers, which Exif uses too.

use super::{ImageFacts, ImageFormat, ImagePage, header_text};
use crate::error::{Budget, InspectError};
use crate::pdf_inspect::ColorModel;

const NEW_SUBFILE_TYPE: u16 = 254;
const IMAGE_WIDTH: u16 = 256;
const IMAGE_LENGTH: u16 = 257;
const BITS_PER_SAMPLE: u16 = 258;
const COMPRESSION: u16 = 259;
const PHOTOMETRIC: u16 = 262;
const SAMPLES_PER_PIXEL: u16 = 277;
const X_RESOLUTION: u16 = 282;
const Y_RESOLUTION: u16 = 283;
const RESOLUTION_UNIT: u16 = 296;
const SOFTWARE: u16 = 305;
const INK_SET: u16 = 332;
const EXTRA_SAMPLES: u16 = 338;
const IMAGE_SOURCE_DATA: u16 = 37724;
/// The count of pictures in a multi-picture JPEG.
pub(super) const NUMBER_OF_IMAGES: u16 = 0xb001;

const CENTIMETERS_PER_INCH: f64 = 2.54;

pub(super) fn is_tiff(bytes: &[u8]) -> bool {
    matches!(
        bytes,
        [b'I', b'I', 42 | 43, 0, ..] | [b'M', b'M', 0, 42 | 43, ..]
    )
}

/// The bytes of a TIFF file and the way to read its numbers.
#[derive(Debug, Clone, Copy)]
struct Reader<'a> {
    bytes: &'a [u8],
    is_little_endian: bool,
    is_big_tiff: bool,
}

/// One image file directory.
#[derive(Debug)]
pub(super) struct Directory<'a> {
    reader: Reader<'a>,
    entries: Vec<Entry<'a>>,
    next: usize,
}

#[derive(Debug)]
struct Entry<'a> {
    tag: u16,
    kind: u16,
    /// All values, or nothing when they are outside the file.
    values: &'a [u8],
}

const DAMAGED: InspectError = InspectError::Damaged("a TIFF directory is outside the file");

impl<'a> Reader<'a> {
    fn open(bytes: &'a [u8]) -> Option<(Self, usize)> {
        if !is_tiff(bytes) {
            return None;
        }
        let mut reader = Self {
            bytes,
            is_little_endian: bytes.starts_with(b"II"),
            is_big_tiff: false,
        };
        reader.is_big_tiff = reader.number(2, 2)? == 43;
        let first = if reader.is_big_tiff {
            if reader.number(4, 2)? != 8 || reader.number(6, 2)? != 0 {
                return None;
            }
            reader.number(8, 8)?
        } else {
            reader.number(4, 4)?
        };
        Some((reader, first))
    }

    fn slice(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.bytes.get(at..at.checked_add(len)?)
    }

    fn number(&self, at: usize, len: usize) -> Option<usize> {
        usize::try_from(self.value(self.slice(at, len)?)).ok()
    }

    fn value(&self, bytes: &[u8]) -> u64 {
        let join = |sum: u64, byte: &u8| sum << 8 | u64::from(*byte);
        if self.is_little_endian {
            bytes.iter().rev().fold(0, join)
        } else {
            bytes.iter().fold(0, join)
        }
    }

    fn directory(self, at: usize, budget: &Budget) -> Result<Directory<'a>, InspectError> {
        let (count_len, entry_len, field_len) = if self.is_big_tiff {
            (8, 20, 8)
        } else {
            (2, 12, 4)
        };
        budget.item()?;
        let count = self.number(at, count_len).ok_or(DAMAGED)?;
        let first = at + count_len;
        let table = count
            .checked_mul(entry_len)
            .and_then(|len| self.slice(first, len))
            .ok_or(DAMAGED)?;
        let mut entries = Vec::new();
        for (at, _) in (first..)
            .step_by(entry_len)
            .zip(table.chunks_exact(entry_len))
        {
            budget.item()?;
            entries.extend(self.entry(at, field_len));
        }
        // Some writers leave out the link of the last directory.
        let next = self.number(first + table.len(), field_len).unwrap_or(0);
        Ok(Directory {
            reader: self,
            entries,
            next,
        })
    }

    fn entry(&self, at: usize, field_len: usize) -> Option<Entry<'a>> {
        let kind = u16::try_from(self.number(at + 2, 2)?).ok()?;
        let len = self
            .number(at + 4, field_len)?
            .checked_mul(size_of_kind(kind)?)?;
        let field = at + 4 + field_len;
        let place = if len <= field_len {
            field
        } else {
            self.number(field, field_len)?
        };
        Some(Entry {
            tag: u16::try_from(self.number(at, 2)?).ok()?,
            kind,
            values: self.slice(place, len).unwrap_or_default(),
        })
    }
}

fn size_of_kind(kind: u16) -> Option<usize> {
    match kind {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 | 16 | 17 | 18 => Some(8),
        _ => None,
    }
}

impl<'a> Directory<'a> {
    /// The first directory of a TIFF structure inside a different file.
    pub(super) fn embedded(bytes: &'a [u8], budget: &Budget) -> Result<Option<Self>, InspectError> {
        let Some((reader, first)) = Reader::open(bytes) else {
            return Ok(None);
        };
        match reader.directory(first, budget) {
            Ok(directory) => Ok(Some(directory)),
            Err(InspectError::Damaged(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn entry(&self, tag: u16) -> Option<&Entry<'a>> {
        self.entries.iter().find(|entry| entry.tag == tag)
    }

    fn integers(&self, tag: u16) -> impl Iterator<Item = u64> {
        let entry = self
            .entry(tag)
            .filter(|entry| matches!(entry.kind, 1 | 3 | 4 | 16));
        entry.into_iter().flat_map(|entry| {
            let size = size_of_kind(entry.kind).unwrap_or(1);
            entry
                .values
                .chunks_exact(size)
                .map(|value| self.reader.value(value))
        })
    }

    pub(super) fn integer(&self, tag: u16) -> Option<u64> {
        self.integers(tag).next()
    }

    fn ratio(&self, tag: u16) -> Option<f64> {
        let entry = self.entry(tag)?;
        let first = entry.values.get(..size_of_kind(entry.kind)?)?;
        match entry.kind {
            5 => {
                let (top, bottom) = first.split_at_checked(4)?;
                Some(self.reader.value(top) as f64 / self.reader.value(bottom) as f64)
            }
            11 => Some(f64::from(f32::from_bits(self.reader.value(first) as u32))),
            12 => Some(f64::from_bits(self.reader.value(first))),
            1 | 3 | 4 | 16 => Some(self.reader.value(first) as f64),
            _ => None,
        }
    }

    /// Dots per inch. A file with no absolute unit has only an aspect ratio.
    pub(super) fn dpi(&self) -> Option<(f64, f64)> {
        let scale = match self.integer(RESOLUTION_UNIT).unwrap_or(2) {
            2 => 1.0,
            3 => CENTIMETERS_PER_INCH,
            _ => return None,
        };
        let x = self.ratio(X_RESOLUTION)?;
        let y = self.ratio(Y_RESOLUTION)?;
        Some((x * scale, y * scale))
    }

    pub(super) fn software(&self) -> Option<String> {
        header_text(self.entry(SOFTWARE)?.values)
    }

    fn page(&self, budget: &Budget) -> Result<ImagePage, InspectError> {
        let size = |tag: u16| {
            self.integer(tag)
                .and_then(|size| u32::try_from(size).ok())
                .ok_or(InspectError::Damaged("a TIFF page has no size"))
        };
        let page = ImagePage::raster((size(IMAGE_WIDTH)?, size(IMAGE_LENGTH)?), self.dpi())?;
        let samples = self.integer(SAMPLES_PER_PIXEL).unwrap_or(1);
        // Many directories can share one long list.
        budget.scan(
            self.entry(BITS_PER_SAMPLE)
                .map_or(0, |entry| entry.values.len()),
        )?;
        let mut samples_bits = self.integers(BITS_PER_SAMPLE);
        let bits = match samples_bits.next() {
            None if self.entry(BITS_PER_SAMPLE).is_none() => Some(1),
            Some(first) if first > 0 && samples_bits.all(|value| value == first) => {
                u32::try_from(first).ok()
            }
            _ => None,
        };
        let color = match self.integer(PHOTOMETRIC) {
            Some(0 | 1) if bits == Some(1) => Some((ColorModel::Monochrome, 1)),
            Some(0 | 1) => Some((ColorModel::Gray, 1)),
            Some(2 | 6) => Some((ColorModel::Rgb, 3)),
            Some(3) => Some((ColorModel::Indexed, 1)),
            Some(5) if self.integer(INK_SET).unwrap_or(1) == 1 => Some((ColorModel::Cmyk, 4)),
            Some(5) => Some((ColorModel::Separation, samples)),
            Some(8..=10) => Some((ColorModel::Lab, 3)),
            _ => None,
        };
        let has_more_samples = color.is_some_and(|(_, channels)| samples > channels);
        Ok(ImagePage {
            bits,
            colors: color.map(|(model, _)| vec![model]),
            compression: Some(compression(self.integer(COMPRESSION).unwrap_or(1))),
            has_alpha: has_more_samples || self.integer(EXTRA_SAMPLES).is_some(),
            has_layers: self.has_layers(budget)?,
            ..page
        })
    }

    /// Whether the data of Photoshop has layers. Photoshop writes this tag for a flat image too.
    /// Data that this crate cannot read counts as layers.
    fn has_layers(&self, budget: &Budget) -> Result<bool, InspectError> {
        const HEADER: &[u8] = b"Adobe Photoshop Document Data Block\0";
        let Some(entry) = self.entry(IMAGE_SOURCE_DATA) else {
            return Ok(false);
        };
        let Some(mut blocks) = entry.values.strip_prefix(HEADER) else {
            return Ok(true);
        };
        while let Some((head, rest)) = blocks.split_at_checked(12) {
            budget.item()?;
            let (signature, head) = head.split_at(4);
            let (key, len) = head.split_at(4);
            let mut key = key.to_vec();
            if self.reader.is_little_endian {
                key.reverse();
            }
            let len = usize::try_from(self.reader.value(len)).unwrap_or(usize::MAX);
            let Some(data) = rest
                .get(..len)
                .filter(|_| matches!(signature, b"8BIM" | b"MIB8"))
            else {
                return Ok(true);
            };
            let is_layer_list = matches!(key.as_slice(), b"Layr" | b"Lr16" | b"Lr32");
            if is_layer_list && data.iter().take(2).any(|byte| *byte != 0) {
                return Ok(true);
            }
            blocks = rest.get(len.next_multiple_of(4)..).unwrap_or_default();
        }
        Ok(false)
    }
}

/// The name of a compression in the facts.
fn compression(code: u64) -> String {
    match code {
        1 => "none".to_owned(),
        2..=4 => "ccitt".to_owned(),
        5 => "lzw".to_owned(),
        6 | 7 => "jpeg".to_owned(),
        8 | 32946 => "zip".to_owned(),
        32773 => "packbits".to_owned(),
        other => format!("tiff_{other}"),
    }
}

pub(super) fn inspect(bytes: &[u8], budget: &Budget) -> Result<ImageFacts, InspectError> {
    let (reader, mut at) = Reader::open(bytes).ok_or(DAMAGED)?;
    let mut pages = Vec::new();
    let mut software = None;
    let mut seen: Vec<usize> = Vec::new();
    while at != 0 {
        if seen.contains(&at) {
            return Err(InspectError::Damaged("the TIFF directories have a loop"));
        }
        seen.push(at);
        let directory = reader.directory(at, budget)?;
        // Bit 0 is a smaller copy of a page and bit 2 is a mask of a page.
        let kind = directory.integer(NEW_SUBFILE_TYPE).unwrap_or(0);
        if kind & 0b101 == 0 {
            pages.push(directory.page(budget)?);
            software = software.or_else(|| directory.software());
        }
        at = directory.next;
    }
    if pages.is_empty() {
        return Err(InspectError::Damaged("the TIFF file has no page"));
    }
    Ok(ImageFacts {
        format: ImageFormat::Tiff,
        byte_len: 0,
        image_count: pages.len(),
        pages,
        software,
        fonts: Some(Vec::new()),
    })
}
