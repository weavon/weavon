use std::cell::Cell;
use std::ops::Deref;

use weavon_core::shared::png::decode_rows;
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
        Some(Filter::Flate) => match inflate(data, max, &mut counted, out) {
            Ok(DataEnd::Complete) => Ok(()),
            Err(CosError::Limit(_)) => Err(FilterError::TooLarge),
            _ => Err(FilterError::Corrupt("FlateDecode")),
        },
        Some(filter) => match read(filter, data, ParsePolicy::Repair, max, out) {
            Ok(_)
            | Err(CosError::Malformed {
                reason: "ASCII85Decode data ends in a group of one character",
                ..
            }) => Ok(()),
            Err(CosError::Limit(_)) => Err(FilterError::TooLarge),
            Err(_) => Err(FilterError::Corrupt("ASCII85Decode")),
        },
    };
    let used = counted.max(out.len() as u64);
    left.set(left.get().saturating_sub(used));
    result
}

/// A Flate output of at most this length is not counted first.
const SMALL: u64 = (1 << 20) - 1;

/// Counts a larger output before it keeps the output. So the buffer grows one
/// time only, and an output above `max` does not fill it.
fn inflate(
    data: &[u8],
    max: u64,
    counted: &mut u64,
    out: &mut Vec<u8>,
) -> Result<DataEnd, CosError> {
    let policy = ParsePolicy::Strict;
    let first = read(Filter::Flate, data, policy, max.min(SMALL), out);
    if max <= SMALL || !matches!(first, Err(CosError::Limit(_))) {
        return first;
    }
    let (len, end) = flate_len(data, &limits(policy, max));
    *counted = len;
    if end? == DataEnd::Early {
        return Ok(DataEnd::Early);
    }
    out.clear();
    out.reserve(usize::try_from(len).unwrap_or(0).saturating_add(32));
    read(Filter::Flate, data, policy, max, out)
}

fn read(
    filter: Filter,
    data: &[u8],
    policy: ParsePolicy,
    max: u64,
    out: &mut Vec<u8>,
) -> Result<DataEnd, CosError> {
    filter.decode_ending(data, &FilterParms::new(|_| None), &limits(policy, max), out)
}

fn limits(policy: ParsePolicy, max_decoded_len: u64) -> CosLimits {
    CosLimits {
        policy,
        max_decoded_len,
        ..CosLimits::default()
    }
}

/// What a file and all its embedded files share to decode their streams.
pub(super) struct Streams {
    /// The bytes that the streams can still decode to.
    pub(super) budget: Cell<u64>,
    /// A buffer to use again. The system can keep the memory of each buffer
    /// that the scan drops.
    pub(super) spare: Cell<Vec<u8>>,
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
        let mut data = None;
        let parms = self
            .items(dict, "DecodeParms")
            .iter()
            .find_map(|item| self.resolve(item).dict());
        let parameter = |key: &str, default| {
            parms
                .and_then(|parms| self.whole(parms, key))
                .unwrap_or(default)
        };
        let predictor = parameter("Predictor", 1);
        let png_row = ((10..=15).contains(&predictor) && parameter("BitsPerComponent", 8) == 8)
            .then(|| parameter("Columns", 1).saturating_mul(parameter("Colors", 1)))
            .filter(|&len| len > 0);
        if predictor > 1 && png_row.is_none() {
            sink.note(site, Message::Predictor);
            return None;
        }
        let mut decode = || {
            for name in self.filters(dict) {
                let mut out = decoded(self.streams.spare.take());
                let input = data.as_deref().unwrap_or(raw);
                self::decode(name, input, limit, budget, &mut out.bytes)?;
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
            if let Some(len) = png_row
                && let Some(input) = &data
            {
                let bytes = decode_rows(input, len).ok_or(FilterError::Corrupt("Predictor"))?;
                data = Some(decoded(bytes));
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
