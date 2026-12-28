//! A reader for gzip members (RFC 1952) that takes the measured fuel of each
//! step from a [`Work`].

use flate2::Crc;
use weavon_plugin_sdk::Failure;

use crate::deflate;
use crate::work::Work;

/// The measured fuel of a member with no fields and no content, without its
/// blocks.
const UNITS_PER_MEMBER: u64 = 1_000;
/// The measured fuel to find the end of a text in a header, for each byte.
const UNITS_PER_TEXT_BYTE: u64 = 16;
/// The measured fuel of the CRC-32 of one byte.
const UNITS_PER_CRC_BYTE: u64 = 11;

/// Decompresses the gzip member at the start of `data`, and puts the content
/// after `out`. The result is the number of bytes that the member has.
///
/// # Errors
///
/// [`Failure::Malformed`] for data that breaks its format or ends too early,
/// and for a wrong checksum or length. [`Failure::Limit`] when the budget is
/// too small, and when `out` becomes longer than `cap`.
pub fn decompress(
    data: &[u8],
    out: &mut Vec<u8>,
    cap: usize,
    work: &Work,
) -> Result<usize, Failure> {
    work.spend(1, UNITS_PER_MEMBER)?;
    let mut rest = Rest(data);
    header(&mut rest, data, work)?;
    let start = out.len();
    let len = deflate::decompress(rest.0, out, cap, Failure::Limit, work)?;
    rest.take(len)?;
    let content = out.get(start..).unwrap_or_default();
    work.spend(content.len(), UNITS_PER_CRC_BYTE)?;
    let is_correct = u32::from_le_bytes(rest.array()?) == checksum(content)
        && u32::from_le_bytes(rest.array()?) == content.len() as u32;
    let taken = data.len() - rest.0.len();
    is_correct.then_some(taken).ok_or(Failure::Malformed)
}

fn checksum(bytes: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.update(bytes);
    crc.sum()
}

/// Reads the header of the member `member`, which starts at `rest`.
fn header(rest: &mut Rest<'_>, member: &[u8], work: &Work) -> Result<(), Failure> {
    const DEFLATE: u8 = 8;
    const HAS_CHECKSUM: u8 = 1 << 1;
    const HAS_EXTRA: u8 = 1 << 2;
    const HAS_NAME: u8 = 1 << 3;
    const HAS_COMMENT: u8 = 1 << 4;
    const RESERVED: u8 = 0xE0;
    let [0x1F, 0x8B, DEFLATE, flags, _time @ .., _level, _system] = rest.array::<10>()? else {
        return Err(Failure::Malformed);
    };
    if flags & RESERVED != 0 {
        return Err(Failure::Malformed);
    }
    if flags & HAS_EXTRA != 0 {
        let len = u16::from_le_bytes(rest.array()?);
        rest.take(len.into())?;
    }
    for text in [HAS_NAME, HAS_COMMENT] {
        if flags & text != 0 {
            rest.skip_text(work)?;
        }
    }
    if flags & HAS_CHECKSUM != 0 {
        let len = member.len() - rest.0.len();
        work.spend(len, UNITS_PER_CRC_BYTE)?;
        let checksum = checksum(member.get(..len).unwrap_or_default());
        if u16::from_le_bytes(rest.array()?) != checksum as u16 {
            return Err(Failure::Malformed);
        }
    }
    Ok(())
}

/// The bytes of a member that the reader did not read.
struct Rest<'a>(&'a [u8]);

impl<'a> Rest<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], Failure> {
        let (bytes, rest) = self.0.split_at_checked(len).ok_or(Failure::Malformed)?;
        self.0 = rest;
        Ok(bytes)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Failure> {
        let (bytes, rest) = self.0.split_first_chunk().ok_or(Failure::Malformed)?;
        self.0 = rest;
        Ok(*bytes)
    }

    /// Goes to the byte after the next zero byte.
    fn skip_text(&mut self, work: &Work) -> Result<(), Failure> {
        const PIECE: usize = 1 << 10;
        loop {
            let piece = self.0.get(..PIECE).unwrap_or(self.0);
            work.spend(piece.len(), UNITS_PER_TEXT_BYTE)?;
            if let Some(end) = piece.iter().position(|&byte| byte == 0) {
                self.take(end + 1)?;
                return Ok(());
            }
            if piece.is_empty() {
                return Err(Failure::Malformed);
            }
            self.take(piece.len())?;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use flate2::{Compression, GzBuilder};

    use super::*;

    const CAP: usize = 1 << 20;

    fn content(data: &[u8], out: &str) -> Result<(usize, String), Failure> {
        let mut out = out.as_bytes().to_vec();
        let len = decompress(data, &mut out, CAP, &Work::default())?;
        Ok((len, String::from_utf8(out).unwrap()))
    }

    fn member(builder: GzBuilder) -> Vec<u8> {
        let mut encoder = builder.write(Vec::new(), Compression::default());
        encoder.write_all(b"some text").unwrap();
        encoder.finish().unwrap()
    }

    fn fields() -> GzBuilder {
        GzBuilder::new()
            .extra(vec![0; 5])
            .filename("a name")
            .comment("a comment")
    }

    #[test]
    fn the_content_comes_after_the_content_of_the_last_member() {
        for data in [member(GzBuilder::new()), member(fields())] {
            let more = [&data[..], b"more"].concat();
            let want = Ok((data.len(), "first some text".to_owned()));
            assert_eq!(content(&more, "first "), want);
        }
    }

    #[test]
    fn a_member_that_ends_too_early_is_malformed() {
        let data = member(fields());
        for len in 0..data.len() {
            assert_eq!(content(&data[..len], ""), Err(Failure::Malformed), "{len}");
        }
    }

    #[test]
    fn a_member_with_a_wrong_checksum_or_length_is_malformed() {
        let data = member(GzBuilder::new());
        for at in data.len() - 8..data.len() {
            let mut data = data.clone();
            data[at] ^= 1;
            assert_eq!(content(&data, ""), Err(Failure::Malformed), "{at}");
        }
    }

    #[test]
    fn the_checksum_of_a_long_header_uses_the_budget() {
        const HAS_CHECKSUM: u8 = 1 << 1;
        const HAS_COMMENT: u8 = 1 << 4;
        let read_header = |flags: u8| {
            let mut data = vec![0x1F, 0x8B, 8, flags, 0, 0, 0, 0, 0, 0];
            data.resize(800_000, b'a');
            data.push(0);
            let checksum = checksum(&data) as u16;
            data.extend(checksum.to_le_bytes());
            header(&mut Rest(&data), &data, &Work::default())
        };
        assert_eq!(read_header(HAS_COMMENT), Ok(()));
        assert_eq!(read_header(HAS_COMMENT | HAS_CHECKSUM), Err(Failure::Limit));
    }
}
