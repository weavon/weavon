use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::io::Read;
use std::ops::Deref;

use flate2::read::ZlibDecoder;
use weavon_core::shared::png::decode_pixel_rows;
use weavon_cos::{CosError, CosLimits, DataEnd, Filter, FilterParms, ParsePolicy, flate_len};

use super::object::{Dict, Object, hex_bytes};
use super::{Document, Message, Sink, Site};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FilterError {
    Corrupt(&'static str),
    Unsupported(String),
    TooLarge,
}

impl std::fmt::Display for FilterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FilterError::Corrupt(filter) => write!(f, "the {filter} data is not valid"),
            FilterError::Unsupported(filter) => {
                write!(f, "the scan does not decode the {filter} filter")
            }
            FilterError::TooLarge => f.write_str("the decoded stream is larger than the limit"),
        }
    }
}

/// Replaces `out` with the decoded bytes of `data`. Data that fails also counts
/// against `left`.
pub(super) fn decode(
    name: &str,
    data: &[u8],
    limit: u64,
    left: &Cell<u64>,
    out: &mut Vec<u8>,
) -> Result<(), FilterError> {
    let max = limit.min(left.get());
    out.clear();
    let mut counted = 0;
    let result = match Filter::from_name(name.as_bytes()) {
        None | Some(Filter::Lzw) => return Err(FilterError::Unsupported(name.to_owned())),
        Some(Filter::AsciiHex) => {
            *out = hex_bytes(data, max);
            if out.len() as u64 > max {
                Err(FilterError::TooLarge)
            } else {
                Ok(())
            }
        }
        Some(Filter::Flate) => inflate(data, max, &mut counted, out),
        Some(Filter::Ascii85) => match repaired(Filter::Ascii85, data, max, out) {
            Err(CosError::Malformed {
                reason: "ASCII85Decode data ends in a group of one character",
                ..
            }) => Ok(()),
            result => result.map_err(|error| failed(&error, "ASCII85Decode")),
        },
        Some(Filter::RunLength) => repaired(Filter::RunLength, data, max, out)
            .map_err(|error| failed(&error, "RunLengthDecode")),
    };
    let used = counted.max(out.len() as u64);
    left.set(left.get().saturating_sub(used));
    result
}

fn failed(error: &CosError, filter: &'static str) -> FilterError {
    match error {
        CosError::Limit(_) => FilterError::TooLarge,
        _ => FilterError::Corrupt(filter),
    }
}

/// A Flate output of at most this length is not counted first.
const SMALL: u64 = (1 << 20) - 1;

/// Counts a larger output before it keeps the output. So the buffer grows one
/// time only, and an output above `max` does not fill it.
fn inflate(data: &[u8], max: u64, counted: &mut u64, out: &mut Vec<u8>) -> Result<(), FilterError> {
    const NAME: &str = "FlateDecode";
    let corrupt = |_| FilterError::Corrupt(NAME);
    let first = max.min(SMALL);
    let mut decoder = ZlibDecoder::new(data);
    let part = decoder.by_ref().take(first + 1).read_to_end(out);
    if part.map_err(corrupt)? as u64 <= first {
        return Ok(());
    }
    if max == first {
        return Err(FilterError::TooLarge);
    }
    let (len, end) = flate_len(data, &limits(ParsePolicy::Strict, max));
    *counted = len;
    if end.map_err(|error| failed(&error, NAME))? == DataEnd::Early {
        return Err(FilterError::Corrupt(NAME));
    }
    let rest = usize::try_from(len).unwrap_or(0).saturating_sub(out.len());
    out.reserve(rest.saturating_add(32));
    decoder.read_to_end(out).map_err(corrupt)?;
    Ok(())
}

fn repaired(filter: Filter, data: &[u8], max: u64, out: &mut Vec<u8>) -> Result<(), CosError> {
    let limits = limits(ParsePolicy::Repair, max);
    filter.decode(data, &FilterParms::new(|_| None), &limits, out)
}

fn limits(policy: ParsePolicy, max_decoded_len: u64) -> CosLimits {
    CosLimits {
        policy,
        max_decoded_len,
        ..CosLimits::default()
    }
}

struct PngRows {
    row_bytes: usize,
    pixel_bytes: usize,
}

/// What a file and all its embedded files share to decode their streams.
pub(super) struct Streams {
    /// The bytes that the streams can still decode to.
    pub(super) budget: Cell<u64>,
    /// A buffer to use again. The system can keep the memory of each buffer
    /// that the scan drops.
    pub(super) spare: Cell<Vec<u8>>,
    /// The forms of a predictor that some viewers undo and other viewers ignore.
    pub(super) disputed: RefCell<Vec<PredictorForm>>,
    pub(super) undoes_disputed: bool,
}

#[derive(PartialEq, Eq)]
pub(super) struct PredictorForm {
    uses_dp_key: bool,
    /// Not equal when only one of `/Filter` and the parameters is an array.
    arrays: Ordering,
}

pub(super) struct Decoded<'a> {
    pub(super) bytes: Vec<u8>,
    streams: &'a Streams,
}

impl Deref for Decoded<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for Decoded<'_> {
    #[inline(never)]
    fn drop(&mut self) {
        let mut spare = self.streams.spare.take();
        if spare.capacity() < self.bytes.capacity() {
            std::mem::swap(&mut spare, &mut self.bytes);
        }
        self.streams.spare.set(spare);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Nesting<'a> {
    pub(super) depth: usize,
    pub(super) outer_bytes: u64,
    pub(super) streams: &'a Streams,
}

impl<'a> Nesting<'a> {
    pub(super) fn top(streams: &'a Streams) -> Self {
        Nesting {
            depth: 0,
            outer_bytes: 0,
            streams,
        }
    }
}

impl<'a> Document<'a> {
    /// Returns the names of the filters of a stream, in the order to apply them.
    #[inline(never)]
    pub(super) fn filters<'o>(&'o self, dict: &'o Dict) -> Vec<&'o str> {
        let mut names = Vec::new();
        for item in self.items(dict, "Filter") {
            if let Some(name) = self.resolve(item).name() {
                names.push(name);
            }
        }
        names
    }

    fn disputed_form(&self, dict: &Dict) -> Option<PredictorForm> {
        let is_array = |key| matches!(self.value(dict, key), Some(Object::Array(_)));
        let uses_dp_key = self.items(dict, "DecodeParms").is_empty();
        let parms_key = if uses_dp_key { "DP" } else { "DecodeParms" };
        let arrays = is_array("Filter").cmp(&is_array(parms_key));
        (uses_dp_key || arrays.is_ne()).then_some(PredictorForm {
            uses_dp_key,
            arrays,
        })
    }

    /// Returns the PNG rows in the output of each filter, or `None` for a
    /// predictor that the scan cannot undo.
    fn png_rows(&self, dict: &Dict, names: &[&str]) -> Option<Vec<Option<PngRows>>> {
        let [long, short] = ["DecodeParms", "DP"].map(|key| self.items(dict, key));
        let is_shared = names.len() > 1
            && (self.dict(dict, "DecodeParms").is_some() || self.dict(dict, "DP").is_some());
        let predicts = |item: &Object| {
            let parms = self.resolve(item).dict();
            parms.and_then(|parms| self.whole(parms, "Predictor")) > Some(1)
        };
        // Viewers do not agree on the filter that gets such a predictor.
        if (is_shared || !(long.is_empty() || short.is_empty()))
            && long.iter().chain(short).any(predicts)
        {
            return None;
        }
        let rows = |(index, name): (usize, &&str)| {
            let item = long.get(index).or(short.get(index));
            let Some(parms) = item.and_then(|item| self.resolve(item).dict()) else {
                return Some(None);
            };
            let parameter = |key: &str, default| self.whole(parms, key).unwrap_or(default);
            let predictor = parameter("Predictor", 1);
            if predictor <= 1 || Filter::from_name(name.as_bytes()) != Some(Filter::Flate) {
                return Some(None);
            }
            let bits = parameter("BitsPerComponent", 8);
            if !(10..=15).contains(&predictor) || ![1, 2, 4, 8, 16].contains(&bits) {
                return None;
            }
            let pixel_bits = parameter("Colors", 1).checked_mul(bits)?;
            let row_bits = pixel_bits.checked_mul(parameter("Columns", 1))?;
            (row_bits > 0).then_some(Some(PngRows {
                row_bytes: row_bits.div_ceil(8),
                pixel_bytes: pixel_bits.div_ceil(8),
            }))
        };
        let rows: Option<Vec<_>> = names.iter().enumerate().map(rows).collect();
        let has_predictor = rows
            .as_ref()
            .is_none_or(|rows| rows.iter().any(Option::is_some));
        let Some(form) = self.disputed_form(dict).filter(|_| has_predictor) else {
            return rows;
        };
        let mut disputed = self.streams.disputed.borrow_mut();
        if !disputed.contains(&form) {
            disputed.push(form);
        }
        if self.streams.undoes_disputed {
            rows
        } else {
            Some(names.iter().map(|_| None).collect())
        }
    }

    pub(super) fn stream_data(
        &self,
        sink: &mut Sink<'_>,
        object: &Object,
        site: &Site,
    ) -> Option<Decoded<'a>> {
        self.stream_within(sink, object, site, self.max_stream)
    }

    pub(super) fn stream_within(
        &self,
        sink: &mut Sink<'_>,
        object: &Object,
        site: &Site,
        limit: u64,
    ) -> Option<Decoded<'a>> {
        let Object::Stream(dict, start, end) = self.resolve(object) else {
            return None;
        };
        let budget = &self.streams.budget;
        let left = budget.get();
        let raw = self.bytes.get(*start..*end).unwrap_or(&[]);
        let decoded = |bytes| Decoded {
            bytes,
            streams: self.streams,
        };
        let names = self.filters(dict);
        let Some(rows) = self.png_rows(dict, &names) else {
            sink.note(site, Message::Predictor);
            return None;
        };
        let mut data = None;
        let mut decode = || {
            for (name, rows) in names.iter().zip(&rows) {
                let mut out = decoded(self.streams.spare.take());
                let input = data.as_deref().unwrap_or(raw);
                self::decode(name, input, limit, budget, &mut out.bytes)?;
                if let Some(rows) = rows {
                    let bytes = decode_pixel_rows(&out, rows.row_bytes, rows.pixel_bytes);
                    out = decoded(bytes.ok_or(FilterError::Corrupt("Predictor"))?);
                }
                data = Some(out);
            }
            if data.is_none() {
                let size = raw.len() as u64;
                if size > limit.min(left) {
                    return Err(FilterError::TooLarge);
                }
                budget.set(left - size);
                let mut out = decoded(self.streams.spare.take());
                raw.clone_into(&mut out.bytes);
                data = Some(out);
            }
            Ok(())
        };
        match decode() {
            Ok(()) => data,
            Err(error) => {
                if error == FilterError::TooLarge && limit.min(left) < self.max_stream {
                    sink.note(site, Message::StreamLimit);
                } else {
                    sink.failed(site, "decode the stream", &error);
                }
                None
            }
        }
    }
}
