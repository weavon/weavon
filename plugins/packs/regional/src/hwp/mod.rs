//! HWP 5.0 documents of the Hangul word processor.

mod body;
mod crypt;
mod equation;
mod record;
mod styles;

use weavon_plugin_kit::doc::DocumentWriter;
use weavon_plugin_kit::inflate::{Inflater, UNITS_PER_BLOCK};
use weavon_plugin_kit::work::Work;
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
/// The measured fuel to decompress text, for each byte before and after the
/// decompression.
const UNITS_PER_COMPRESSED_BYTE: u64 = 126;
const UNITS_PER_BYTE: u64 = 2;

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
            sizes.work.spend(stream.len(), crypt::UNITS_PER_BYTE)?;
            let stream = crypt::decrypt(&stream).ok_or(Failure::Malformed)?;
            self.stream(stream, sizes)
        } else {
            self.stream(stream, sizes)
        }
    }
}

pub(crate) fn write(container: &Container<'_>, output: &mut Output) -> Result<(), Failure> {
    let header = Header::read(&container.stream(HEADER)?)?;
    let work = container.work();
    let mut sizes = Sizes::new(work);
    let info = header.stream(container.stream("DocInfo")?, &mut sizes)?;
    let mut budget = Budget::new(work);
    let mut reader = Reader::new(Styles::read(&records(&info, work)?, work)?, &mut budget);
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
        reader.section(&records(&section, work)?, &mut doc)?;
    }
    reader.finish(&mut doc)?;
    doc.finish()
}

struct Sizes {
    compressed: u64,
    decompressed: u64,
    work: Work,
}

impl Sizes {
    fn new(work: &Work) -> Self {
        Sizes {
            compressed: 0,
            decompressed: 0,
            work: work.clone(),
        }
    }
}

/// Decompresses a stream with no zlib header. Bytes after the end of the
/// compressed data have no meaning.
fn inflate(mut bytes: &[u8], sizes: &mut Sizes) -> Result<Vec<u8>, Failure> {
    const GROWTH: usize = 64 << 10;
    sizes.compressed += bytes.len() as u64;
    let total = (sizes.compressed * MAX_RATIO).clamp(RATIO_MIN_BYTES, MAX_TOTAL_BYTES);
    let left = total.saturating_sub(sizes.decompressed);
    let cap = MAX_STREAM_BYTES.min(left) as usize;
    let work = &sizes.work;
    work.spend(1, UNITS_PER_BLOCK)?;
    let mut inflater = Inflater::raw(work);
    let mut out = Vec::new();
    let mut len = 0;
    loop {
        if len == out.len() {
            let growth = GROWTH.min(cap + 1 - len);
            out.try_reserve(growth).map_err(|_| Failure::Limit)?;
            out.resize(len + growth, 0);
        }
        let step = inflater.step(bytes, out.get_mut(len..).unwrap_or_default())?;
        work.spend(step.taken, UNITS_PER_COMPRESSED_BYTE)?;
        work.spend(step.written, UNITS_PER_BYTE)?;
        bytes = bytes.get(step.taken..).unwrap_or_default();
        len += step.written;
        if len > cap {
            return Err(Failure::Limit);
        }
        if step.is_end {
            out.truncate(len);
            sizes.decompressed += len as u64;
            return Ok(out);
        }
    }
}
