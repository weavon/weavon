use std::ops::Range;

use weavon_plugin_kit::work::Work;
use weavon_plugin_kit::{read, read_failure};
use weavon_plugin_sdk::{Failure, Input, MAX_READ};

use super::container::{Found, store_len_at, store_range};

/// The name of the first box in a store, and the type of the store.
const START: [u8; 20] = *b"jumdc2pa\0\x11\0\x10\x80\0\0\xAA\0\x38\x9B\x71";
/// The number of bytes from the start of the box of a store to [`START`].
const START_AT: u64 = 12;
/// The measured fuel to read a byte, to move the window, and to read the box of
/// a match.
const UNITS_PER_BYTE: u64 = 1;
const UNITS_PER_MOVE: u64 = 28;
const MOVES_PER_COMPARISON: u64 = 2;
/// A comparison ends at the first byte that is different.
const EQUAL_BYTES_PER_MOVE: usize = 2;
/// The number of moves between two questions to the host.
const UNASKED_MOVES: u64 = 4_000;
const UNITS_PER_MATCH: u64 = 800;
const MAX_MATCHES: usize = 1 << 12;
/// The largest number of bytes of `1 0 obj <<...>> stream` before a store in a
/// PDF file.
const MAX_OBJECT_HEAD_BYTES: u64 = 1_024;

struct Horspool<'i> {
    input: &'i Input,
    needle: &'static [u8],
    /// The number of bytes that the window moves, for each value of its last
    /// byte.
    steps: [u8; 256],
    step_after_mismatch: usize,
    buffer: Vec<u8>,
    /// The offset of `buffer`.
    start: u64,
    /// The offset where the search continues. It is not before `start`.
    from: u64,
    matches_left: usize,
    work: &'i Work,
}

impl<'i> Horspool<'i> {
    fn new(input: &'i Input, needle: &'static [u8], from: u64, work: &'i Work) -> Self {
        let mut steps = [needle.len() as u8; 256];
        for (rest, byte) in needle.iter().rev().enumerate().skip(1).rev() {
            steps[usize::from(*byte)] = rest as u8;
        }
        let end = needle.last().map_or(0, |end| usize::from(*end));
        let step_after_mismatch = std::mem::take(&mut steps[end]).into();
        Horspool {
            input,
            needle,
            steps,
            step_after_mismatch,
            buffer: Vec::new(),
            start: from,
            from,
            matches_left: MAX_MATCHES,
            work,
        }
    }

    fn skip_to(&mut self, offset: u64) {
        self.from = self.from.max(offset);
    }

    fn next(&mut self) -> Result<Option<u64>, Failure> {
        let needle = self.needle;
        let last = needle.len() - 1;
        let steps = &self.steps;
        let mut moves = 0;
        loop {
            let bytes = self.buffer.as_slice();
            let from = (self.from - self.start).min(bytes.len() as u64) as usize;
            let mut end = from + last;
            while let Some(&byte) = bytes.get(end) {
                if moves > UNASKED_MOVES {
                    self.work.spend(1, moves * UNITS_PER_MOVE)?;
                    moves = 0;
                }
                moves += 1;
                let step = usize::from(steps[usize::from(byte)]);
                if step > 0 {
                    end += step;
                    continue;
                }
                let window = bytes.get(end - last..=end).unwrap_or_default();
                let equal = window.iter().zip(needle).take_while(|(a, b)| a == b);
                let equal = equal.count();
                if equal == needle.len() {
                    let found = self.start + (end - last) as u64;
                    self.from = found + 1;
                    let left = self.matches_left.checked_sub(1);
                    self.matches_left = left.ok_or(Failure::Limit)?;
                    let units = moves * UNITS_PER_MOVE + UNITS_PER_MATCH;
                    self.work.spend(1, units)?;
                    return Ok(Some(found));
                }
                moves += MOVES_PER_COMPARISON + (equal / EQUAL_BYTES_PER_MOVE) as u64;
                end += self.step_after_mismatch;
            }
            self.work.spend(1, moves * UNITS_PER_MOVE)?;
            moves = 0;
            self.from = self.from.max(self.start + (end - last) as u64);
            self.start = self.from;
            self.buffer.resize(MAX_READ, 0);
            let len = self.input.read_at(self.start, &mut self.buffer);
            self.buffer.truncate(len.map_err(read_failure)?);
            let bytes = self.buffer.len() as u64;
            self.work.spend(1, bytes * UNITS_PER_BYTE)?;
            if self.buffer.len() <= last {
                return Ok(None);
            }
        }
    }

    fn store(&mut self) -> Result<Option<(u64, u32)>, Failure> {
        while let Some(at) = self.next()? {
            if let Some(start) = at.checked_sub(START_AT)
                && let Some(len) = store_len_at(self.input, start)?
            {
                return Ok(Some((start, len)));
            }
        }
        Ok(None)
    }
}

/// Finds the store of the last revision of a PDF file. The store is a stream.
/// A photo in the file can have a store of its own, which does not start a
/// stream. The function uses such a store only when no stream has a store.
pub(super) fn pdf(input: &Input, work: &Work) -> Result<Option<Found>, Failure> {
    let mut search = Horspool::new(input, &START, 0, work);
    let mut streams = (0, None);
    let mut others = (0, None);
    while let Some((start, len)) = search.store()? {
        // A file in the store can have a store of its own.
        let end = store_range(start, len, start).end;
        if end <= input.len() {
            search.skip_to(end + START_AT);
        }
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
        stream_end(input, start, work)?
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
fn stream_end(input: &Input, start: u64, work: &Work) -> Result<u64, Failure> {
    let Some(end) = Horspool::new(input, b"endstream", start, work).next()? else {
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
