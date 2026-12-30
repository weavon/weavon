use std::io::{self, ErrorKind, Write};

use weavon_core::byte_source::{ByteSource, SliceSource};

use crate::cursor::{RangeReader, find_forward, read_range};
use crate::error::{CosError, Result};
use crate::filters::{Checked, Filter, FilterParms, read_capped};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Indirect, Name, ObjRef, Object};
use crate::syntax::{is_one_of, is_whitespace};

const ENDSTREAM: &[u8] = b"endstream";
const KEYWORD_SEARCH_LEN: usize = 64;

/// Finds a stream after a dictionary in a repair window. The second position
/// includes the full lookahead needed to decide whether to grow the window.
pub fn stream_start(bytes: &[u8], mut end: usize) -> (Option<usize>, usize) {
    while bytes.get(end).is_some_and(|&b| is_whitespace(b)) {
        end += 1;
    }
    let start = bytes.get(end..).and_then(|tail| {
        let data = tail.strip_prefix(b"stream")?;
        let data = data.strip_prefix(b"\r").unwrap_or(data);
        let data = data.strip_prefix(b"\n").unwrap_or(data);
        Some(bytes.len() - data.len())
    });
    (start, end.saturating_add(b"stream\r\n".len()))
}

pub(crate) fn extent(
    src: &dyn ByteSource,
    data_offset: u64,
    declared: Option<i64>,
    limits: &CosLimits,
) -> Result<u64> {
    if let Some(len) = declared.and_then(|len| u64::try_from(len).ok())
        && let Some(end) = data_offset.checked_add(len)
        && end <= src.len()
        && followed_by(src, end, ENDSTREAM)?
    {
        return Ok(len);
    }
    let ends_object = |at: u64| followed_by(src, at + ENDSTREAM.len() as u64, b"endobj");
    let Some(at) = find_forward(src, data_offset, ENDSTREAM, limits, ends_object)? else {
        return Err(CosError::malformed(
            data_offset,
            "a stream has no endstream keyword that endobj follows",
        ));
    };
    let from = at.saturating_sub(2).max(data_offset);
    let before = read_range(src, from, (at - from) as usize)?;
    let eol = if before.ends_with(b"\r\n") {
        2
    } else if before.ends_with(b"\n") || before.ends_with(b"\r") {
        1
    } else {
        0
    };
    Ok(at - data_offset - eol)
}

fn followed_by(src: &dyn ByteSource, at: u64, keyword: &[u8]) -> Result<bool> {
    let after = read_range(src, at, KEYWORD_SEARCH_LEN)?;
    let start = after
        .iter()
        .position(|&byte| !is_whitespace(byte))
        .unwrap_or(after.len());
    Ok(after[start..].starts_with(keyword))
}

pub(crate) struct Step {
    filter: Filter,
    parms: FilterParms,
}

impl Step {
    fn from_name(name: Name, parms: FilterParms) -> Result<Self> {
        let filter = Filter::from_name(name.as_bytes()).ok_or(CosError::UnsupportedFilter(name))?;
        Ok(Self { filter, parms })
    }

    #[inline(never)]
    fn run(
        &self,
        src: &dyn ByteSource,
        offset: u64,
        len: u64,
        limits: &CosLimits,
    ) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.filter
            .decode_source(src, offset, len, &self.parms, limits, &mut out)?;
        self.filter.undo_predictor(out, &self.parms, limits)
    }
}

pub(crate) type Codec = Vec<(Name, Option<Dict>)>;

const IMAGE_CODECS: &str = "DCTDecode DCT JPXDecode JBIG2Decode CCITTFaxDecode CCF";

pub(crate) fn filter_chain(
    dict: &Dict,
    data_offset: u64,
    resolve: &mut dyn FnMut(&Object) -> Result<Object>,
) -> Result<Vec<Step>> {
    without_codec(split_at_image_codec(dict, data_offset, resolve)?)
}

pub(crate) fn without_codec<T>((steps, codec): (Vec<T>, Codec)) -> Result<Vec<T>> {
    match codec.into_iter().next() {
        Some((name, _)) => Err(CosError::UnsupportedFilter(name)),
        None => Ok(steps),
    }
}

pub(crate) fn split_at_image_codec(
    dict: &Dict,
    data_offset: u64,
    resolve: &mut dyn FnMut(&Object) -> Result<Object>,
) -> Result<(Vec<Step>, Codec)> {
    split_filters(dict, data_offset, resolve, Step::from_name)
}

fn split_filters<T>(
    dict: &Dict,
    data_offset: u64,
    resolve: &mut dyn FnMut(&Object) -> Result<Object>,
    step: impl Fn(Name, FilterParms) -> Result<T>,
) -> Result<(Vec<T>, Codec)> {
    let malformed = |reason| CosError::malformed(data_offset, reason);
    let names = match dict.get(b"Filter").map(&mut *resolve).transpose()? {
        None | Some(Object::Null) => return Ok((Vec::new(), Vec::new())),
        Some(Object::Name(name)) => vec![name],
        Some(Object::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                match resolve(item)? {
                    Object::Name(name) => out.push(name),
                    _ => return Err(malformed("a /Filter array has an item that is not a name")),
                }
            }
            out
        }
        Some(_) => return Err(malformed("the /Filter value is not a name or an array")),
    };
    let parms = match dict.get(b"DecodeParms").map(&mut *resolve).transpose()? {
        None | Some(Object::Null) => Vec::new(),
        Some(Object::Dict(parms)) => vec![Some(parms)],
        Some(Object::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                match resolve(item)? {
                    Object::Dict(parms) => out.push(Some(parms)),
                    Object::Null => out.push(None),
                    _ => {
                        return Err(malformed(
                            "a /DecodeParms array has an item that is not a dictionary",
                        ));
                    }
                }
            }
            out
        }
        Some(_) => {
            return Err(malformed(
                "the /DecodeParms value is not a dictionary or an array",
            ));
        }
    };
    let parms = parms.into_iter().chain(std::iter::repeat(None));
    let mut filters: Vec<(Name, Option<Dict>)> = names.into_iter().zip(parms).collect();
    let codec = filters
        .iter()
        .position(|(name, _)| is_one_of(name.as_bytes(), IMAGE_CODECS))
        .map_or_else(Vec::new, |at| filters.split_off(at));
    let mut steps = Vec::with_capacity(filters.len());
    for (name, parms) in filters {
        steps.push(step(name, FilterParms::of(parms.as_ref()))?);
    }
    Ok((steps, codec))
}

pub(crate) fn decode_data(
    src: &dyn ByteSource,
    data_offset: u64,
    data_len: u64,
    chain: &[Step],
    limits: &CosLimits,
) -> Result<Vec<u8>> {
    let Some((first, rest)) = chain.split_first() else {
        let mut raw = Checked::new(RangeReader::new(src, data_offset, data_len), limits);
        return read_capped(&mut raw, limits);
    };
    let mut data = first
        .run(src, data_offset, data_len, limits)
        .map_err(|error| error.after(data_offset))?;
    for step in rest {
        data = step
            .run(&SliceSource(&data), 0, data.len() as u64, limits)
            .map_err(|error| error.after(data_offset))?;
    }
    Ok(data)
}

const BROTLI_LIMIT: u64 = 16 << 20;

enum Stage {
    BuiltIn(Step),
    Brotli(Name, FilterParms),
}

impl Stage {
    fn from_name(name: Name, parms: FilterParms) -> Result<Self> {
        match name.as_bytes() {
            b"BrotliDecode" | b"Brotli" => Ok(Self::Brotli(name, parms)),
            _ => Step::from_name(name, parms).map(Self::BuiltIn),
        }
    }
}

struct StageOutput<'a> {
    bytes: Vec<u8>,
    remaining: &'a mut u64,
    capacity: u64,
    exceeded: bool,
}

impl Write for StageOutput<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let len = bytes.len() as u64;
        if self.exceeded || len > self.capacity {
            self.exceeded = true;
            return Err(ErrorKind::FileTooLarge.into());
        }
        self.bytes.extend_from_slice(bytes);
        self.capacity -= len;
        *self.remaining -= len;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl crate::CosDoc<'_> {
    /// Decodes a stream by object reference. For each Brotli filter, the host
    /// receives the object, zero-based filter index, coded bytes, maximum
    /// output length and a bounded writer. Write the decoded bytes before
    /// prediction. COS applies the predictor and the remaining filters.
    ///
    /// Share `remaining` across calls. Each write spends that many bytes even
    /// on a cache hit or a later failure. The host bounds decoder work and
    /// window size and enforces the caller's deadline during the call.
    ///
    /// # Errors
    ///
    /// Returns the errors of [Self::get_object] and [Self::decode_stream].
    /// Report an unavailable decoder as [ErrorKind::Unsupported], bad data
    /// as [ErrorKind::InvalidData], cancellation as [ErrorKind::Interrupted],
    /// deadline expiry as [ErrorKind::TimedOut] and a byte limit as
    /// [ErrorKind::FileTooLarge]. Other I/O errors pass through.
    pub fn decode_stream_with_brotli(
        &self,
        object: ObjRef,
        remaining: &mut u64,
        mut decode: impl FnMut(ObjRef, usize, &[u8], u64, &mut dyn Write) -> io::Result<()>,
    ) -> Result<Vec<u8>> {
        let Indirect::Stream(stream) = self.get_object(object)? else {
            return Err(CosError::Invalid("the object is not a stream"));
        };
        let offset = stream.data_offset;
        let mut resolve = |value: &Object| match self.resolve(value)? {
            Indirect::Object(value) => Ok(value),
            Indirect::Stream(_) => Err(CosError::malformed(offset, "a filter value is a stream")),
        };
        let steps = without_codec(split_filters(
            &stream.dict,
            offset,
            &mut resolve,
            Stage::from_name,
        )?)?;
        if steps.is_empty() {
            return self.decode_stream(&stream);
        }
        self.decode_counted(Some(offset), |limits| {
            let original = stream.data_len;
            let mut bytes = Vec::new();
            for (index, stage) in steps.into_iter().enumerate() {
                limits.check()?;
                let previous = SliceSource(&bytes);
                let (source, start, len) = if index == 0 {
                    (self.source(), offset, original)
                } else {
                    (&previous as &dyn ByteSource, 0, bytes.len() as u64)
                };
                bytes = match stage {
                    Stage::BuiltIn(step) => step.run(source, start, len, limits),
                    Stage::Brotli(name, parms) => {
                        if original.max(len) > BROTLI_LIMIT {
                            return Err(CosError::Limit(Limit::DecodedLen));
                        }
                        if index == 0 {
                            let mut raw =
                                Checked::new(RangeReader::new(source, start, len), limits);
                            let coded = CosLimits {
                                max_decoded_len: BROTLI_LIMIT,
                                ..limits.clone()
                            };
                            bytes = read_capped(&mut raw, &coded)?;
                        }
                        let cap = BROTLI_LIMIT
                            .min(65536 + 128 * len.min(original))
                            .min(limits.max_decoded_len)
                            .min(*remaining);
                        let mut out = StageOutput {
                            bytes: Vec::new(),
                            remaining,
                            capacity: cap,
                            exceeded: false,
                        };
                        let result = decode(object, index, &bytes, cap, &mut out);
                        limits.check()?;
                        if out.exceeded {
                            return Err(CosError::Limit(Limit::DecodedLen));
                        }
                        result.map_err(|error| match error.kind() {
                            ErrorKind::Unsupported => CosError::UnsupportedFilter(name),
                            ErrorKind::InvalidData => {
                                CosError::malformed(offset, "invalid Brotli stream")
                            }
                            ErrorKind::Interrupted => CosError::Cancelled,
                            ErrorKind::TimedOut => CosError::Timeout,
                            ErrorKind::FileTooLarge => CosError::Limit(Limit::DecodedLen),
                            _ => CosError::Io(error),
                        })?;
                        Filter::Flate.undo_predictor(out.bytes, &parms, limits)
                    }
                }
                .map_err(|error| error.after(offset))?;
            }
            Ok(bytes)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CosDoc;

    const STREAM: ObjRef = ObjRef::new(2, 0);

    fn pdf(filters: &str, data: &str) -> Vec<u8> {
        let mut pdf = String::from("%PDF-1.7\n");
        let root = pdf.len();
        pdf.push_str("1 0 obj\n<< /Type /Catalog >>\nendobj\n");
        let stream = pdf.len();
        pdf.push_str(&format!(
            "2 0 obj\n<< /Length {} {filters} >>\nstream\n{data}\nendstream\nendobj\n",
            data.len()
        ));
        let xref = pdf.len();
        pdf.push_str(&format!("xref\n0 3\n0000000000 65535 f \n{root:010} 00000 n \n{stream:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"));
        pdf.into_bytes()
    }

    #[test]
    fn host_receives_only_coded_stages_in_filter_order() -> Result<()> {
        let bytes = pdf(
            "/Filter [/ASCIIHexDecode /BrotliDecode /ASCIIHexDecode /Brotli] /DecodeParms [null << /Predictor 12 /Columns 3 >> null null]",
            "4142>",
        );
        let src = SliceSource(&bytes);
        let doc = CosDoc::open(&src, CosLimits::default())?;
        let Indirect::Stream(stream) = doc.get_object(STREAM)? else {
            return Err(CosError::Invalid("expected a stream"));
        };
        assert!(matches!(
            doc.decode_stream(&stream),
            Err(CosError::UnsupportedFilter(_))
        ));
        let mut calls = Vec::new();
        let mut remaining = 8;
        let out = doc.decode_stream_with_brotli(
            STREAM,
            &mut remaining,
            |object, index, coded, cap, out| {
                assert_eq!(object, STREAM);
                calls.push((index, coded.to_vec(), cap));
                out.write_all(if index == 1 { b"\x0043>" } else { b"ok" })
            },
        )?;
        assert_eq!(calls, [(1, b"AB".to_vec(), 8), (3, b"C".to_vec(), 4)]);
        assert_eq!(out, b"ok");
        assert_eq!(remaining, 2);
        assert_eq!(doc.decoded_len(), 2);
        Ok(())
    }

    #[test]
    fn repeat_use_and_ignored_overflow_spend_the_grant() -> Result<()> {
        let bytes = pdf("/Filter /BrotliDecode", "x");
        let src = SliceSource(&bytes);
        let doc = CosDoc::open(&src, CosLimits::default())?;
        let mut remaining = 3;
        let data =
            doc.decode_stream_with_brotli(STREAM, &mut remaining, |_, _, data, cap, out| {
                assert_eq!((data, cap), (&b"x"[..], 3));
                out.write_all(b"ok")
            })?;
        let again = doc.decode_stream_with_brotli(STREAM, &mut remaining, |_, _, _, cap, out| {
            assert_eq!(cap, 1);
            out.write_all(&data[..1])?;
            assert!(out.write_all(&data[1..]).is_err());
            Ok(())
        });
        assert!(matches!(again, Err(CosError::Limit(Limit::DecodedLen))));
        assert_eq!(remaining, 0);
        assert_eq!(doc.decoded_len(), 2);
        Ok(())
    }

    #[test]
    fn host_failures_and_cancellation_keep_their_meaning() -> Result<()> {
        let bytes = pdf("/Filter /Brotli", "encoded");
        let src = SliceSource(&bytes);
        let token = weavon_core::CancelToken::new();
        let doc = CosDoc::open(
            &src,
            CosLimits {
                cancel: Some(token.clone()),
                ..CosLimits::default()
            },
        )?;
        let fail = |kind: ErrorKind| {
            doc.decode_stream_with_brotli(STREAM, &mut 32, |_, _, _, _, _| Err(kind.into()))
        };
        assert!(
            matches!(fail(ErrorKind::Unsupported),Err(CosError::UnsupportedFilter(name)) if name.as_bytes()==b"Brotli")
        );
        assert!(
            matches!(fail(ErrorKind::InvalidData),Err(CosError::Malformed { offset, .. }) if bytes[offset as usize..].starts_with(b"encoded"))
        );
        assert!(matches!(fail(ErrorKind::TimedOut), Err(CosError::Timeout)));
        assert!(matches!(
            fail(ErrorKind::Interrupted),
            Err(CosError::Cancelled)
        ));
        assert!(matches!(fail(ErrorKind::BrokenPipe), Err(CosError::Io(_))));
        let result = doc.decode_stream_with_brotli(STREAM, &mut 32, |_, _, _, _, out| {
            token.cancel();
            out.write_all(b"data")
        });
        assert!(matches!(result, Err(CosError::Cancelled)));
        assert_eq!(doc.decoded_len(), 0);
        Ok(())
    }

    #[test]
    fn caps_apply_before_the_host_writes() -> Result<()> {
        let bytes = pdf("/Filter /Brotli", "x");
        let src = SliceSource(&bytes);
        let mut doc = CosDoc::open(&src, CosLimits::default())?;
        let mut remaining = u64::MAX;
        let over = |expected| {
            move |_: ObjRef, _: usize, _: &[u8], cap, out: &mut dyn Write| {
                assert_eq!(cap, expected);
                out.write_all(&vec![0; cap as usize + 1])
            }
        };
        assert!(matches!(
            doc.decode_stream_with_brotli(STREAM, &mut remaining, over(65536 + 128)),
            Err(CosError::Limit(Limit::DecodedLen))
        ));
        doc.limit_decoded_len(1);
        assert!(matches!(
            doc.decode_stream_with_brotli(STREAM, &mut remaining, over(1)),
            Err(CosError::Limit(Limit::TotalDecodedLen))
        ));
        assert_eq!(remaining, u64::MAX);
        Ok(())
    }

    #[test]
    fn raw_streams_and_unknown_filters_never_reach_the_host() -> Result<()> {
        for filters in [
            "",
            "/Filter /ASCIIHexDecode",
            "/Filter [/Brotli /Other]",
            "/Filter [/Brotli /DCTDecode]",
        ] {
            let bytes = pdf(filters, "41>");
            let src = SliceSource(&bytes);
            let doc = CosDoc::open(&src, CosLimits::default())?;
            let mut called = false;
            let result = doc.decode_stream_with_brotli(STREAM, &mut 10, |_, _, _, _, _| {
                called = true;
                Ok(())
            });
            assert!(!called);
            match filters {
                "" => assert_eq!(result?, b"41>"),
                "/Filter /ASCIIHexDecode" => assert_eq!(result?, b"A"),
                _ => assert!(matches!(result, Err(CosError::UnsupportedFilter(_)))),
            }
        }
        Ok(())
    }
}
