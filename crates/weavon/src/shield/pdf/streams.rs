use std::cell::Cell;
use std::ops::Deref;

use super::filter::{self, FilterError};
use super::lex::{Dict, Object};
use super::{Document, Message, Sink, Site};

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
        let parameter = |key, default| {
            parms
                .and_then(|parms| self.whole(parms, key))
                .unwrap_or(default)
        };
        let predictor = parameter("Predictor", 1);
        let png_stride = ((10..=15).contains(&predictor) && parameter("BitsPerComponent", 8) == 8)
            .then(|| parameter("Columns", 1).saturating_mul(parameter("Colors", 1)))
            .filter(|&stride| stride > 0);
        if predictor > 1 && png_stride.is_none() {
            sink.note(site, Message::Predictor);
            return None;
        }
        let mut decode = || {
            for name in self.filters(dict) {
                let mut out = decoded(self.streams.spare.take());
                let input = data.as_deref().unwrap_or(raw);
                filter::decode(name, input, limit, budget, &mut out.bytes)?;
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
            if let Some(stride) = png_stride
                && let Some(input) = &data
            {
                let bytes = filter::unpredict_png(input, stride, limit)?;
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
