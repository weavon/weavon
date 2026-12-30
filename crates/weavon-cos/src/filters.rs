//! The stream filters (ISO 32000-1, 7.4) that the crate decodes.

use crate::gather::Put as _;
use std::io::{self, BufRead, BufReader, Read, Write};

use flate2::Compression;
use flate2::read::{DeflateDecoder, ZlibDecoder};
use flate2::write::ZlibEncoder;
use weavon_core::byte_source::{ByteSource, SliceSource};

use crate::cursor::RangeReader;
use crate::error::{CosError, CosResult, Fault, Result};
use crate::limits::{CosLimits, Limit};
use crate::object::Dict;
use crate::syntax::{ParsePolicy, hex_digit, is_whitespace};

const CHUNK: usize = 64 * 1024;

/// A stream filter that the crate decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    /// `FlateDecode`
    Flate,
    /// `LZWDecode`
    Lzw,
    /// `ASCIIHexDecode`
    AsciiHex,
    /// `ASCII85Decode`
    Ascii85,
    /// `RunLengthDecode`
    RunLength,
}

/// Tells if a filter found the end of its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataEnd {
    /// The data has no sign that a part is absent.
    Complete,
    /// The Flate data ends, or is damaged, before the end of its checksum.
    Early,
}

/// The decode parameters of a filter (ISO 32000-1, Table 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterParms {
    early_change: bool,
    predictor: i64,
    colors: i64,
    bits: i64,
    columns: i64,
}

impl FilterParms {
    /// Takes each parameter from `int`, which returns the integer of a
    /// dictionary key. A key that is absent has its default value.
    pub fn new(int: impl Fn(&str) -> Option<i64>) -> Self {
        FilterParms {
            early_change: int("EarlyChange") != Some(0),
            predictor: int("Predictor").unwrap_or(1),
            colors: int("Colors").unwrap_or(1),
            bits: int("BitsPerComponent").unwrap_or(8),
            columns: int("Columns").unwrap_or(1),
        }
    }

    pub(crate) fn of(parms: Option<&Dict>) -> Self {
        FilterParms::new(|key| parms?.get_int(key.as_bytes()))
    }
}

impl Filter {
    /// Returns the filter with this PDF name or its short form.
    pub fn from_name(name: &[u8]) -> Option<Self> {
        crate::syntax::named(
            name,
            &[
                (b"FlateDecode", Filter::Flate),
                (b"Fl", Filter::Flate),
                (b"LZWDecode", Filter::Lzw),
                (b"LZW", Filter::Lzw),
                (b"ASCIIHexDecode", Filter::AsciiHex),
                (b"AHx", Filter::AsciiHex),
                (b"ASCII85Decode", Filter::Ascii85),
                (b"A85", Filter::Ascii85),
                (b"RunLengthDecode", Filter::RunLength),
                (b"RL", Filter::RunLength),
            ],
        )
    }

    /// Adds the decoded `data` to `out`, which must be empty. The output of a
    /// predictor stays as it is, for [`Filter::undo_predictor`]. After an
    /// error, `out` has the bytes that the filter gave before it.
    ///
    /// # Errors
    ///
    /// [`CosError::Limit`] when the output passes
    /// [`CosLimits::max_decoded_len`], and [`CosError::Malformed`] for data
    /// that the filter cannot decode. Flate data that ends early after some
    /// output is not an error. With [`ParsePolicy::Repair`], damaged Flate
    /// data gives the output before the damage, Flate data can start without
    /// its zlib header, and `RunLengthDecode` data can end inside a run.
    pub fn decode(
        self,
        data: &[u8],
        parms: &FilterParms,
        limits: &CosLimits,
        out: &mut Vec<u8>,
    ) -> CosResult<()> {
        self.decode_ending(data, parms, limits, out).map(drop)
    }

    /// Decodes as [`Filter::decode`] does, and tells if the Flate data ends
    /// early or is damaged after some output.
    ///
    /// # Errors
    ///
    /// The errors of [`Filter::decode`].
    pub fn decode_ending(
        self,
        data: &[u8],
        parms: &FilterParms,
        limits: &CosLimits,
        out: &mut Vec<u8>,
    ) -> CosResult<DataEnd> {
        let data = &SliceSource(data);
        Ok(self.decode_source(data, 0, data.0.len() as u64, parms, limits, out)?)
    }

    #[inline(never)]
    pub(crate) fn decode_source(
        self,
        src: &dyn ByteSource,
        offset: u64,
        len: u64,
        parms: &FilterParms,
        limits: &CosLimits,
        out: &mut Vec<u8>,
    ) -> Result<DataEnd> {
        let mut reader = Checked::new(RangeReader::new(src, offset, len), limits);
        let result = self.read(&mut reader, parms, limits, out);
        if self == Filter::Flate
            && limits.policy == ParsePolicy::Repair
            && out.is_empty()
            && result.as_ref().is_err_and(Fault::is_malformed)
        {
            let mut retry = Checked::new(RangeReader::new(src, offset, len), limits);
            let input: &mut dyn Read = &mut retry;
            return inflate(&mut DeflateDecoder::new(input), limits, out);
        }
        result
    }

    #[inline(never)]
    fn read(
        self,
        input: &mut dyn Read,
        parms: &FilterParms,
        limits: &CosLimits,
        out: &mut Vec<u8>,
    ) -> Result<DataEnd> {
        let buffered = &mut BufReader::new(&mut *input);
        match self {
            Filter::Flate => return inflate(&mut ZlibDecoder::new(input), limits, out),
            Filter::Lzw => lzw(buffered, parms.early_change, limits, out)?,
            Filter::AsciiHex => ascii_hex(buffered, limits, out)?,
            Filter::Ascii85 => ascii85(buffered, limits, out)?,
            Filter::RunLength => run_length(buffered, limits, out)?,
        }
        Ok(DataEnd::Complete)
    }

    /// Undoes the predictor of a Flate or LZW stream (ISO 32000-1,
    /// 7.4.4.4). The result is never longer than `data`.
    ///
    /// # Errors
    ///
    /// [`CosError::Malformed`] when a parameter is out of range. With
    /// [`ParsePolicy::Strict`], also for a part of a row and for an unknown
    /// row type.
    pub fn undo_predictor(
        self,
        data: Vec<u8>,
        parms: &FilterParms,
        limits: &CosLimits,
    ) -> CosResult<Vec<u8>> {
        match self {
            Filter::Flate | Filter::Lzw => Ok(predict(data, parms, limits)?),
            _ => Ok(data),
        }
    }
}

pub(crate) fn flate_encode(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    Ok(encoder.finish()?)
}

pub(crate) struct Checked<'l, R> {
    inner: R,
    limits: &'l CosLimits,
}

impl<'l, R: Read> Checked<'l, R> {
    pub(crate) fn new(inner: R, limits: &'l CosLimits) -> Self {
        Checked { inner, limits }
    }
}

impl<R: Read> Read for Checked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.limits.check()?;
        Ok(self.inner.read(buf).map_err(CosError::Io)?)
    }
}

pub(crate) fn read_capped(input: &mut dyn Read, limits: &CosLimits) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    pump(input, limits, &mut out)?;
    Ok(out)
}

struct Steps<'a> {
    output: &'a mut dyn Read,
    limits: &'a CosLimits,
}

impl Read for Steps<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.limits.check()?;
        let len = buf.len().min(CHUNK);
        self.output.read(&mut buf[..len])
    }
}

const FIRST_READ: usize = 8 * 1024;

fn pump(input: &mut dyn Read, limits: &CosLimits, out: &mut Vec<u8>) -> io::Result<()> {
    let cap = limits.max_decoded_len;
    // The output that a damaged stream keeps with the repair policy depends
    // on the size of each read, so only the strict policy reads in large parts.
    if limits.policy == ParsePolicy::Strict {
        out.reserve(FIRST_READ);
    }
    let steps = Steps {
        output: input,
        limits,
    };
    let result = steps.take(cap.saturating_add(1)).read_to_end(out);
    if out.len() as u64 > cap {
        return Err(Fault::limit(Limit::DecodedLen).into());
    }
    result.map(drop)
}

/// Data that ends early after some output gives that output, because some
/// PDF writers leave out the Adler-32 checksum.
fn inflate(input: &mut dyn Read, limits: &CosLimits, out: &mut Vec<u8>) -> Result<DataEnd> {
    match pump(input, limits, out) {
        Ok(()) => Ok(DataEnd::Complete),
        Err(error) => flate_end(error, !out.is_empty(), limits),
    }
}

/// Counts the bytes that Flate `data` gives, and returns the count with the
/// result of [`Filter::decode_ending`]. The count is at most one more than
/// [`CosLimits::max_decoded_len`]. The function also stops at
/// [`CosLimits::cancel`] and [`CosLimits::deadline`]. With
/// [`ParsePolicy::Strict`], it does not keep the output in memory, and the
/// count of damaged data can differ from the output before the error.
pub fn flate_len(data: &[u8], limits: &CosLimits) -> (u64, CosResult<DataEnd>) {
    if limits.policy == ParsePolicy::Repair {
        // The count needs the reads of `pump`, on which the output depends.
        let parms = FilterParms::new(|_| None);
        let mut out = Vec::new();
        let end = Filter::Flate.decode_ending(data, &parms, limits, &mut out);
        return (out.len() as u64, end);
    }
    let cap = limits.max_decoded_len;
    let mut data = Checked::new(data, limits);
    let reader: &mut dyn Read = &mut data;
    let mut input = ZlibDecoder::new(reader).take(cap.saturating_add(1));
    let mut buffer = [0; 16 * 1024];
    let mut len = 0;
    let end = loop {
        if let Err(stop) = limits.check() {
            break Err(stop);
        }
        match input.read(&mut buffer) {
            Ok(0) if len > cap => break Err(Fault::limit(Limit::DecodedLen)),
            Ok(0) => break Ok(DataEnd::Complete),
            Ok(count) => len += count as u64,
            Err(error) => break flate_end(error, len > 0, limits),
        }
    };
    (len, end.map_err(CosError::from))
}

fn flate_end(error: io::Error, has_output: bool, limits: &CosLimits) -> Result<DataEnd> {
    match error.downcast::<CosError>() {
        Ok(stop) => Err(stop.into()),
        Err(error)
            if has_output
                && (error.kind() == io::ErrorKind::UnexpectedEof
                    || limits.policy == ParsePolicy::Repair) =>
        {
            Ok(DataEnd::Early)
        }
        Err(_) => Err(malformed("the Flate data is not valid")),
    }
}

/// Decodes LZW data (ISO 32000-1, 7.4.4.2). The table holds each code as
/// its prefix code and its last byte.
fn lzw(input: &mut dyn BufRead, early: bool, limits: &CosLimits, out: &mut Vec<u8>) -> Result<()> {
    const CLEAR: usize = 256;
    const END: usize = 257;
    let mut table: Vec<(u16, u8)> = (0..=255).map(|byte| (u16::MAX, byte)).collect();
    table.put_all([(u16::MAX, 0); 2]);
    let mut word = Vec::new();
    let mut previous: Option<usize> = None;
    let (mut width, mut buffer, mut buffered) = (9u32, 0u32, 0u32);
    loop {
        while buffered < width {
            let Some(byte) = next_byte(input)? else {
                return Ok(());
            };
            buffer = (buffer << 8) | u32::from(byte);
            buffered += 8;
        }
        buffered -= width;
        let code = ((buffer >> buffered) & ((1 << width) - 1)) as usize;
        match code {
            CLEAR => {
                table.truncate(258);
                width = 9;
                previous = None;
                continue;
            }
            END => return Ok(()),
            _ => {}
        }
        let known = code < table.len();
        let Some(start) = (if known {
            Some(code)
        } else {
            previous.filter(|_| code == table.len())
        }) else {
            return Err(malformed("the LZWDecode data is not valid"));
        };
        word.clear();
        let mut at = start;
        while at != usize::from(u16::MAX) {
            let (prefix, byte) = table[at];
            word.push(byte);
            at = usize::from(prefix);
        }
        word.reverse();
        if !known {
            word.push(word[0]);
        }
        if let Some(previous) = previous
            && table.len() < 4096
        {
            table.put((previous as u16, word[0]));
        }
        previous = Some(code);
        push(out, &word, limits)?;
        width = match table.len() + usize::from(early) {
            0..512 => 9,
            512..1024 => 10,
            1024..2048 => 11,
            _ => 12,
        };
    }
}

fn next_byte(input: &mut dyn BufRead) -> Result<Option<u8>> {
    let byte = input.fill_buf()?.first().copied();
    if byte.is_some() {
        input.consume(1);
    }
    Ok(byte)
}

fn push(out: &mut Vec<u8>, bytes: &[u8], limits: &CosLimits) -> Result<()> {
    if (out.len() + bytes.len()) as u64 > limits.max_decoded_len {
        return Err(Fault::limit(Limit::DecodedLen));
    }
    out.extend_from_slice(bytes);
    Ok(())
}

fn malformed(reason: &'static str) -> Fault {
    Fault::malformed(0, reason)
}

fn ascii_hex(input: &mut dyn BufRead, limits: &CosLimits, out: &mut Vec<u8>) -> Result<()> {
    let mut high: Option<u8> = None;
    while let Some(byte) = next_byte(input)? {
        if byte == b'>' {
            break;
        }
        if is_whitespace(byte) {
            continue;
        }
        let digit = hex_digit(byte)
            .ok_or_else(|| malformed("ASCIIHexDecode data has a byte that is not a hex digit"))?;
        match high.take() {
            Some(first) => push(out, &[first << 4 | digit], limits)?,
            None => high = Some(digit),
        }
    }
    match high {
        Some(first) => push(out, &[first << 4], limits),
        None => Ok(()),
    }
}

fn ascii85(input: &mut dyn BufRead, limits: &CosLimits, out: &mut Vec<u8>) -> Result<()> {
    let repair = limits.policy == ParsePolicy::Repair;
    let mut group = [0u8; 5];
    let mut filled = 0;
    if repair && input.fill_buf()?.starts_with(b"<~") {
        input.consume(2);
    }
    while let Some(byte) = next_byte(input)? {
        match byte {
            b'~' => {
                if !repair && next_significant(input)? != Some(b'>') {
                    return Err(malformed("ASCII85Decode data has a ~ that no > follows"));
                }
                break;
            }
            b'z' if filled == 0 => push(out, &[0; 4], limits)?,
            b'!'..=b'u' => {
                group[filled] = byte - b'!';
                filled += 1;
                if filled == 5 {
                    push(out, &base85(&group)?, limits)?;
                    filled = 0;
                }
            }
            _ if is_whitespace(byte) => {}
            _ => {
                return Err(malformed(
                    "ASCII85Decode data has a byte outside the alphabet",
                ));
            }
        }
    }
    match filled {
        0 => Ok(()),
        1 => Err(malformed(
            "ASCII85Decode data ends in a group of one character",
        )),
        _ => {
            group[filled..].fill(b'u' - b'!');
            push(out, &base85(&group)?[..filled - 1], limits)
        }
    }
}

fn next_significant(input: &mut dyn BufRead) -> Result<Option<u8>> {
    loop {
        match next_byte(input)? {
            Some(byte) if is_whitespace(byte) => {}
            other => return Ok(other),
        }
    }
}

fn base85(group: &[u8; 5]) -> Result<[u8; 4]> {
    let value = group
        .iter()
        .fold(0u64, |value, &digit| value * 85 + u64::from(digit));
    u32::try_from(value)
        .map(u32::to_be_bytes)
        .map_err(|_| malformed("an ASCII85Decode group is too large"))
}

fn run_length(input: &mut dyn BufRead, limits: &CosLimits, out: &mut Vec<u8>) -> Result<()> {
    let mut bytes = Vec::new();
    while let Some(length) = next_byte(input)? {
        let (run, len) = match length {
            128 => break,
            0..=127 => (length + 1, usize::from(length) + 1),
            _ => (1, 257 - usize::from(length)),
        };
        bytes.clear();
        input.take(u64::from(run)).read_to_end(&mut bytes)?;
        if bytes.len() < usize::from(run) && limits.policy == ParsePolicy::Strict {
            return Err(malformed("RunLengthDecode data ends inside a run"));
        }
        match bytes[..] {
            [byte] if run == 1 => push(out, &vec![byte; len], limits)?,
            _ => push(out, &bytes, limits)?,
        }
    }
    Ok(())
}

fn predict(data: Vec<u8>, parms: &FilterParms, limits: &CosLimits) -> Result<Vec<u8>> {
    let &FilterParms {
        predictor,
        colors,
        bits,
        columns,
        ..
    } = parms;
    if predictor == 1 || (predictor < 1 && limits.policy == ParsePolicy::Repair) {
        return Ok(data);
    }
    if !(1..=32).contains(&colors)
        || ![1, 2, 4, 8, 16].contains(&bits)
        || !(1..=1 << 20).contains(&columns)
    {
        return Err(malformed(
            "the predictor has a Colors, BitsPerComponent or Columns value out of range",
        ));
    }
    let (colors, bits, columns) = (colors as usize, bits as usize, columns as usize);
    let row_len = (colors * bits * columns).div_ceil(8);
    let stride = match predictor {
        2 => row_len,
        10..=15 => row_len + 1,
        _ => return Err(malformed("the predictor is not 1, 2 or 10 to 15")),
    };
    if limits.policy == ParsePolicy::Strict && !data.len().is_multiple_of(stride) {
        return Err(malformed("the predictor data ends inside a row"));
    }
    if predictor == 2 {
        tiff(data, row_len, colors, columns, bits, limits)
    } else {
        png(&data, row_len, (colors * bits).div_ceil(8), limits)
    }
}

fn group_len(stride: usize) -> usize {
    (CHUNK / stride).max(1) * stride
}

fn png(data: &[u8], row_len: usize, bpp: usize, limits: &CosLimits) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len());
    for group in data.chunks(group_len(row_len + 1)) {
        limits.check()?;
        for row in group.chunks(row_len + 1) {
            if !weavon_core::shared::png::append_row(&mut out, row, row_len, bpp)
                && limits.policy == ParsePolicy::Strict
            {
                return Err(malformed("a PNG predictor row has a type above 4"));
            }
        }
    }
    Ok(out)
}

fn tiff(
    mut data: Vec<u8>,
    row_len: usize,
    colors: usize,
    columns: usize,
    bits: usize,
    limits: &CosLimits,
) -> Result<Vec<u8>> {
    let mask = (1u32 << bits) - 1;
    for group in data.chunks_mut(group_len(row_len)) {
        limits.check()?;
        for row in group.chunks_mut(row_len) {
            for index in colors..(colors * columns).min(row.len() * 8 / bits) {
                let value = component(row, index, bits) + component(row, index - colors, bits);
                set_component(row, index, bits, value & mask);
            }
        }
    }
    Ok(data)
}

fn component(row: &[u8], index: usize, bpc: usize) -> u32 {
    (index * bpc..(index + 1) * bpc).fold(0, |value, bit| {
        value << 1 | u32::from(row[bit / 8] >> (7 - bit % 8) & 1)
    })
}

fn set_component(row: &mut [u8], index: usize, bpc: usize, value: u32) {
    for (place, bit) in (index * bpc..(index + 1) * bpc).enumerate() {
        let mask = 1u8 << (7 - bit % 8);
        if value >> (bpc - 1 - place) & 1 == 1 {
            row[bit / 8] |= mask;
        } else {
            row[bit / 8] &= !mask;
        }
    }
}
