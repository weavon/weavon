//! The search for a manifest store in all bytes of a file.

use std::ops::Range;

use weavon_plugin_kit::{read, read_failure};
use weavon_plugin_sdk::{Failure, Input, MAX_READ};

use super::container::{Found, store_len_at, store_range};
use super::store::STORE;
use crate::digest::Budget;

/// The number of bytes from the start of the box of a store to its type.
const TYPE_AT: u64 = 16;
/// The measured fuel to search one byte.
const FUEL_PER_BYTE: u64 = 3;
/// The largest number of bytes of `1 0 obj <<...>> stream` before a store in a
/// PDF file.
const MAX_OBJECT_HEAD_BYTES: u64 = 1_024;

/// A Horspool search.
struct Search<'i> {
    input: &'i Input,
    needle: &'static [u8],
    /// The number of bytes that the search can skip after each byte.
    steps: [u8; 256],
    /// The bytes of `input` from the offset `start`.
    buffer: Vec<u8>,
    start: u64,
}

impl<'i> Search<'i> {
    fn new(input: &'i Input, needle: &'static [u8]) -> Self {
        let mut steps = [needle.len() as u8; 256];
        for (rest, byte) in needle.iter().rev().enumerate().skip(1).rev() {
            steps[usize::from(*byte)] = rest as u8;
        }
        Search {
            input,
            needle,
            steps,
            buffer: Vec::new(),
            start: 0,
        }
    }

    /// The offset of the first match from the offset `from`, which must not
    /// decrease between two calls.
    fn next(&mut self, mut from: u64) -> Result<Option<u64>, Failure> {
        let needle = self.needle;
        let last = needle.len() - 1;
        let needle_end = needle[last];
        let steps = &self.steps;
        loop {
            let bytes = self.buffer.as_slice();
            let mut at = (from - self.start).min(bytes.len() as u64) as usize;
            while let Some(&end) = bytes.get(at + last) {
                if end == needle_end && bytes.get(at..=at + last) == Some(needle) {
                    return Ok(Some(self.start + at as u64));
                }
                at += usize::from(steps[usize::from(end)]);
            }
            from = from.max(self.start + at as u64);
            self.start = from;
            self.buffer.resize(MAX_READ, 0);
            let len = self.input.read_at(from, &mut self.buffer);
            self.buffer.truncate(len.map_err(read_failure)?);
            if self.buffer.len() <= last {
                return Ok(None);
            }
        }
    }

    /// The offset and the length of the first store whose type is at the
    /// offset `from` or after it.
    fn store(&mut self, mut from: u64) -> Result<Option<(u64, u32)>, Failure> {
        while let Some(at) = self.next(from)? {
            if let Some(start) = at.checked_sub(TYPE_AT)
                && let Some(len) = store_len_at(self.input, start)?
            {
                return Ok(Some((start, len)));
            }
            from = at + 1;
        }
        Ok(None)
    }
}

/// Finds the first store.
pub(super) fn first(input: &Input, budget: &mut Budget) -> Result<Option<Found>, Failure> {
    let store = Search::new(input, &STORE).store(0)?;
    let searched = store.map_or(input.len(), |(start, _)| start);
    budget.reserve(searched.saturating_mul(FUEL_PER_BYTE));
    let store = store.map(|(start, len)| store_range(start, len, input.len()));
    let found = store.map(|store| Found::read(input, store, Vec::new(), 1));
    found.transpose()
}

/// Finds the store of the last revision of a PDF file. The store is a stream.
/// A photo in the file can have a store of its own, which does not start a
/// stream. The function uses such a store only when no stream has a store.
pub(super) fn pdf(input: &Input, budget: &mut Budget) -> Result<Option<Found>, Failure> {
    budget.reserve(input.len().saturating_mul(FUEL_PER_BYTE));
    let mut search = Search::new(input, &STORE);
    let mut streams = (0, None);
    let mut others = (0, None);
    let mut from = 0;
    while let Some((start, len)) = search.store(from)? {
        // A file in the store can have a store of its own.
        let end = store_range(start, len, u64::MAX).end;
        from = if end <= input.len() { end } else { start + 1 } + TYPE_AT;
        let stores = if is_stream(input, start)? {
            &mut streams
        } else {
            &mut others
        };
        *stores = (stores.0 + 1, Some((start, len)));
    }
    let (count, last) = if streams.0 > 0 { streams } else { others };
    let Some((start, len)) = last else {
        return Ok(None);
    };
    let end = if len == 0 {
        budget.reserve((input.len() - start).saturating_mul(FUEL_PER_BYTE));
        stream_end(input, start)?
    } else {
        input.len()
    };
    let store = store_range(start, len, end);
    let around = object(input, &store)?;
    Found::read(input, store, around, count).map(Some)
}

fn is_stream(input: &Input, start: u64) -> Result<bool, Failure> {
    let from = start.saturating_sub(8);
    let before = read(input, from, start - from, 8)?;
    Ok(before.ends_with(b"stream\n") || before.ends_with(b"stream\r\n"))
}

/// The end of the data of the stream that has the offset `start`. A line end
/// comes after the data.
fn stream_end(input: &Input, start: u64) -> Result<u64, Failure> {
    let Some(end) = Search::new(input, b"endstream").next(start)? else {
        return Ok(input.len());
    };
    let from = end.saturating_sub(2).max(start);
    let before = read(input, from, end - from, 2)?;
    let line_end = match before.as_slice() {
        [b'\r', b'\n'] => 2,
        [.., b'\r' | b'\n'] => 1,
        _ => 0,
    };
    Ok(end - line_end)
}

/// The ranges before and after `store` that belong to its PDF object.
fn object(input: &Input, store: &Range<u64>) -> Result<Vec<Range<u64>>, Failure> {
    let from = store.start.saturating_sub(MAX_OBJECT_HEAD_BYTES);
    let before = read(input, from, store.start - from, MAX_OBJECT_HEAD_BYTES)?;
    let mut after = [0; 32];
    let len = input.read_at(store.end, &mut after).map_err(read_failure)?;
    let head = object_head_len(&before).unwrap_or_default() as u64;
    let tail = object_tail_len(after.get(..len).unwrap_or_default());
    let tail = tail.unwrap_or_default() as u64;
    Ok(vec![
        store.start - head..store.start,
        store.end..store.end + tail,
    ])
}

/// The length of `1 0 obj <<...>> stream` at the end of `bytes`.
fn object_head_len(bytes: &[u8]) -> Option<usize> {
    let head = bytes.strip_suffix(b"\n")?;
    let head = head.strip_suffix(b"\r").unwrap_or(head);
    let head = head.strip_suffix(b"stream")?.trim_ascii_end();
    let has = |bytes: &[u8], part: &[u8]| bytes.windows(part.len()).rposition(|at| at == part);
    let (mut before, dictionary) = head.split_at_checked(has(head, b"obj")?)?;
    let dictionary = dictionary.strip_prefix(b"obj")?.trim_ascii_start();
    let is_dictionary = dictionary.starts_with(b"<<") && dictionary.ends_with(b">>");
    if !is_dictionary || has(dictionary, b"stream").is_some() {
        return None;
    }
    for _ in 0..2 {
        let number = before.trim_ascii_end();
        let digits = number.iter().rev().take_while(|byte| byte.is_ascii_digit());
        let digits = digits.count();
        if digits == 0 {
            return None;
        }
        before = number.get(..number.len() - digits)?;
    }
    Some(bytes.len() - before.len())
}

/// The length of `endstream endobj` at the start of `bytes`.
fn object_tail_len(bytes: &[u8]) -> Option<usize> {
    let rest = bytes.trim_ascii_start().strip_prefix(b"endstream")?;
    let rest = rest.trim_ascii_start().strip_prefix(b"endobj")?;
    let rest = rest.strip_prefix(b"\r").unwrap_or(rest);
    let rest = rest.strip_prefix(b"\n").unwrap_or(rest);
    Some(bytes.len() - rest.len())
}
