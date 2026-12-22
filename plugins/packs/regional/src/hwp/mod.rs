//! HWP 5.0 documents of the Hangul word processor.

mod body;
mod crypt;
mod equation;
mod record;
mod styles;

use flate2::{Decompress, FlushDecompress, Status};
use weavon_plugin_kit::doc::DocumentWriter;
use weavon_plugin_kit::zip::RATIO_MIN_BYTES;
use weavon_plugin_sdk::{Failure, Output};

use crate::bytes::u32_at;
use crate::container::Container;
use crate::{Budget, MAX_RATIO, MAX_STREAM_BYTES, MAX_TOTAL_BYTES, summary};
use body::Reader;
use record::records;
use styles::Styles;

pub(crate) const HEADER: &str = "FileHeader";
const SUMMARY: &str = "\u{5}HwpSummaryInformation";
const SIGNATURE: &[u8] = b"HWP Document File";
const MAJOR_VERSION: u32 = 5;

struct Header {
    is_compressed: bool,
    is_distribution: bool,
}

impl Header {
    fn read(stream: &[u8]) -> Result<Self, Failure> {
        const COMPRESSED: u32 = 1;
        const DISTRIBUTION: u32 = 1 << 2;
        /// A password, DRM, encryption with a certificate, and DRM with a
        /// certificate.
        const ENCRYPTED: u32 = 1 << 1 | 1 << 4 | 1 << 8 | 1 << 10;
        if !stream.starts_with(SIGNATURE) {
            return Err(Failure::UnknownFormat);
        }
        let version = u32_at(stream, 32).ok_or(Failure::Malformed)?;
        let flags = u32_at(stream, 36).ok_or(Failure::Malformed)?;
        if version >> 24 != MAJOR_VERSION {
            return Err(Failure::UnknownFormat);
        }
        if flags & ENCRYPTED != 0 {
            return Err(Failure::Encrypted);
        }
        Ok(Header {
            is_compressed: flags & COMPRESSED != 0,
            is_distribution: flags & DISTRIBUTION != 0,
        })
    }

    fn stream(&self, stream: Vec<u8>, sizes: &mut Sizes) -> Result<Vec<u8>, Failure> {
        if self.is_compressed {
            inflate(&stream, sizes)
        } else {
            Ok(stream)
        }
    }

    fn section(&self, stream: Vec<u8>, sizes: &mut Sizes) -> Result<Vec<u8>, Failure> {
        if self.is_distribution {
            let stream = crypt::decrypt(&stream).ok_or(Failure::Malformed)?;
            self.stream(stream, sizes)
        } else {
            self.stream(stream, sizes)
        }
    }
}

pub(crate) fn write(container: &Container<'_>, output: &mut Output) -> Result<(), Failure> {
    let header = Header::read(&container.stream(HEADER)?)?;
    let mut sizes = Sizes::default();
    let info = header.stream(container.stream("DocInfo")?, &mut sizes)?;
    let mut budget = Budget::new();
    let mut reader = Reader::new(Styles::read(&records(&info)?), &mut budget);
    let storage = if header.is_distribution {
        "ViewText"
    } else {
        "BodyText"
    };
    let section_name = |number: usize| format!("{storage}/Section{number}");
    if !container.has(&section_name(0)) {
        return Err(Failure::Malformed);
    }
    let meta = summary::read(container, SUMMARY)?;
    let mut doc = DocumentWriter::start(output, &meta)?;
    for name in (0..).map(section_name) {
        if !container.has(&name) {
            break;
        }
        let section = header.section(container.stream(&name)?, &mut sizes)?;
        reader.section(&records(&section)?, &mut doc)?;
    }
    reader.finish(&mut doc)?;
    doc.finish()
}

#[derive(Default)]
struct Sizes {
    compressed: u64,
    decompressed: u64,
}

/// Decompresses a stream with no zlib header. Bytes after the end of the
/// compressed data have no meaning.
fn inflate(mut bytes: &[u8], sizes: &mut Sizes) -> Result<Vec<u8>, Failure> {
    const GROWTH: usize = 64 << 10;
    sizes.compressed += bytes.len() as u64;
    let total = (sizes.compressed * MAX_RATIO).clamp(RATIO_MIN_BYTES, MAX_TOTAL_BYTES);
    let left = total.saturating_sub(sizes.decompressed);
    let cap = MAX_STREAM_BYTES.min(left) as usize;
    let mut inflater = Decompress::new(false);
    let mut out = Vec::new();
    loop {
        // One more byte than the cap shows that the data continues.
        let start = out.len();
        let growth = GROWTH.min(cap + 1 - start);
        out.try_reserve(growth).map_err(|_| Failure::Limit)?;
        out.resize(start + growth, 0);
        let before = (inflater.total_in(), inflater.total_out());
        let status = inflater
            .decompress(bytes, &mut out[start..], FlushDecompress::None)
            .map_err(|_| Failure::Malformed)?;
        let taken = (inflater.total_in() - before.0) as usize;
        let written = (inflater.total_out() - before.1) as usize;
        bytes = bytes.get(taken..).unwrap_or_default();
        out.truncate(start + written);
        if out.len() > cap {
            return Err(Failure::Limit);
        }
        if status == Status::StreamEnd {
            sizes.decompressed += out.len() as u64;
            return Ok(out);
        }
        if taken == 0 && written == 0 {
            return Err(Failure::Malformed);
        }
    }
}
