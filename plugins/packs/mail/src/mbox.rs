//! mbox files (RFC 4155), with messages after `From ` separator lines.
//!
//! A separator is a line that starts with `From ` at the start of the file
//! or after an empty line. The reader scans the input in windows, so it
//! holds one message at a time. In each message, a line that starts with
//! `>From `, `>>From ` and so on loses one `>`, the quoting of the mboxrd
//! form.

use weavon_core::byte_source::ByteSource;
use weavon_plugin_kit::text::{find_byte, position};
use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::Failure;

use crate::bytes::find_line;
use crate::model::Mail;
use crate::source::{read_exact, read_vec};
use crate::{MAX_MESSAGE_BYTES, MAX_MESSAGES, rfc5322};

pub(crate) const SEPARATOR: &[u8] = b"From ";

const WINDOW: usize = 64 << 10;
const CARRY: usize = b"\n\r\n".len() + SEPARATOR.len();
const MAX_SEPARATOR_LINE: u64 = 4 << 10;

pub(crate) fn for_each_message(
    source: &dyn ByteSource,
    emit: &mut dyn FnMut(Mail) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let mut messages = Messages {
        source,
        emit,
        start: None,
        count: 0,
    };
    let len = source.len();
    let mut buffer = vec![0; WINDOW + CARRY];
    let mut carried = 0;
    let mut next = 0u64;
    messages.separator(0)?;
    while next < len {
        let size = usize::try_from(len - next).map_or(WINDOW, |rest| rest.min(WINDOW));
        let window = buffer.get_mut(..carried + size).unwrap_or_default();
        let window_start = next - carried as u64;
        read_exact(source, next, window.get_mut(carried..).unwrap_or_default())?;
        next += size as u64;
        for at in separators(window, carried) {
            messages.separator(window_start + at as u64)?;
        }
        carried = window.len().min(CARRY);
        window.copy_within(window.len() - carried.., 0);
    }
    messages.end(len)
}

fn separators(window: &[u8], carried: usize) -> impl Iterator<Item = usize> + '_ {
    let mut from = 0;
    let lines = std::iter::from_fn(move || {
        let start = find_line(window, SEPARATOR[0], from)?;
        from = start + 1;
        Some(start)
    });
    lines.filter(move |&start| {
        let (before, line) = window.split_at(start);
        start + SEPARATOR.len() > carried
            && line.starts_with(SEPARATOR)
            && (before.ends_with(b"\n\n") || before.ends_with(b"\n\r\n"))
    })
}

struct Messages<'a> {
    source: &'a dyn ByteSource,
    emit: &'a mut dyn FnMut(Mail) -> Result<(), Failure>,
    start: Option<u64>,
    count: usize,
}

impl Messages<'_> {
    fn separator(&mut self, at: u64) -> Result<(), Failure> {
        self.end(at)?;
        let mut line = [0; 1 << 8];
        let mut offset = at;
        loop {
            let len = (self.source.len() - offset).min(line.len() as u64);
            if offset - at > MAX_SEPARATOR_LINE {
                return Err(Failure::Malformed);
            }
            let chunk = line.get_mut(..len as usize).unwrap_or_default();
            read_exact(self.source, offset, chunk)?;
            if let Some(newline) = find_byte(chunk, b'\n') {
                self.start = Some(offset + newline as u64 + 1);
                return Ok(());
            }
            if chunk.is_empty() {
                self.start = Some(offset);
                return Ok(());
            }
            offset += len;
        }
    }

    fn end(&mut self, at: u64) -> Result<(), Failure> {
        let Some(start) = self.start.take().filter(|&start| start < at) else {
            return Ok(());
        };
        if self.count == MAX_MESSAGES {
            return Err(Failure::Limit);
        }
        self.count += 1;
        let bytes = read_vec(self.source, start, at - start, MAX_MESSAGE_BYTES as u64)?;
        (self.emit)(rfc5322::parse(&unquote(bytes)?)?)
    }
}

/// Removes one mark of each quoted line. The text moves in its own memory, so the run does
/// not need the memory of a second text.
fn unquote(mut bytes: Vec<u8>) -> Result<Vec<u8>, Failure> {
    let (mut len, mut taken) = (0, 0);
    let mut from = 0;
    while let Some(start) = find_line(&bytes, b'>', from) {
        let line = bytes.get(start..).unwrap_or_default();
        let marks = position(line, |&byte| byte != b'>').unwrap_or(line.len());
        from = start + marks;
        let is_quoted = line
            .get(marks..)
            .is_some_and(|text| text.starts_with(SEPARATOR));
        if is_quoted {
            check_fuel((start - taken) as u64)?;
            bytes.copy_within(taken..start, len);
            len += start - taken;
            taken = start + 1;
        }
    }
    if taken > 0 {
        check_fuel((bytes.len() - taken) as u64)?;
        bytes.copy_within(taken.., len);
        bytes.truncate(len + bytes.len() - taken);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators_need_an_empty_line_before_them() {
        let window = b"From a\nx\n\nFrom b\nFrom c\n\r\nFrom d\n";
        let found: Vec<usize> = separators(window, 0).collect();
        assert_eq!(found, [10, 26]);
        assert_eq!(&window[10..16], b"From b");
    }

    #[test]
    fn a_separator_is_found_once_across_two_windows() {
        let window = b"x\n\nFrom b\n";
        assert_eq!(separators(window, 4).collect::<Vec<_>>(), [3]);
        assert_eq!(separators(window, 9).count(), 0);
    }

    #[test]
    fn unquote_removes_one_mark() {
        let text = b">From a\n>>From b\n> From c\nFrom d".to_vec();
        assert_eq!(
            unquote(text),
            Ok(b"From a\n>From b\n> From c\nFrom d".to_vec())
        );
        let text = b"a\n>b >From\n>>>From c\n>From d\n>".to_vec();
        assert_eq!(
            unquote(text),
            Ok(b"a\n>b >From\n>>From c\nFrom d\n>".to_vec())
        );
    }
}
