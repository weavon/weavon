use flate2::Crc;
use weavon_plugin_kit::testing::{EmptyBlock, long_codes, short_matches};
use weavon_plugin_sdk::Failure;

use super::BAG_TAR;
use super::archive::gzip;
use super::damage::Case;

const SUCCESS: i32 = 0;
const MALFORMED: i32 = Failure::Malformed.status();
const LIMIT: i32 = Failure::Limit.status();

const HAS_CHECKSUM: u8 = 1 << 1;
const HAS_EXTRA: u8 = 1 << 2;
const HAS_NAME: u8 = 1 << 3;
const HAS_COMMENT: u8 = 1 << 4;
const RESERVED: u8 = 1 << 5;

fn checksum(bytes: &[u8]) -> [u8; 4] {
    let mut crc = Crc::new();
    crc.update(bytes);
    crc.sum().to_le_bytes()
}

/// A gzip member (RFC 1952) with the header fields `fields`, and with the
/// deflate data `data` of `content`.
fn member(flags: u8, fields: &[u8], data: &[u8], content: &[u8]) -> Vec<u8> {
    let start = [0x1F, 0x8B, 8, flags, 0, 0, 0, 0, 0, 0xFF];
    let mut member = [&start, fields].concat();
    if flags & HAS_CHECKSUM != 0 {
        let checksum = checksum(&member);
        member.extend(&checksum[..2]);
    }
    let len = content.len() as u32;
    [&member, data, &checksum(content), &len.to_le_bytes()].concat()
}

/// A member with no content, and with a text of `len` bytes in its header.
fn with_text(flags: u8, len: usize) -> Vec<u8> {
    let mut text = vec![b'a'; len];
    text.push(0);
    member(flags, &text, &EmptyBlock::Stored.repeat(0), b"")
}

fn empty_blocks(block: EmptyBlock, count: usize) -> Vec<u8> {
    member(0, b"", &block.repeat(count), b"")
}

pub(crate) fn cases() -> Vec<Case> {
    let before_bag = |member: Vec<u8>| [&member, BAG_TAR].concat();
    let (matches, content) = short_matches(1_300_000);
    let long_codes = |count: usize, has_literals: bool| {
        let (data, content) = long_codes(count, has_literals);
        member(0, b"", &data, &content)
    };
    let all_fields = HAS_CHECKSUM | HAS_EXTRA | HAS_NAME | HAS_COMMENT;
    let no_content = EmptyBlock::Stored.repeat(0);
    let fields = |flags| before_bag(member(flags, b"\x03\0abcname\0text\0", &no_content, b""));
    let mut wrong_checksum = fields(all_fields);
    wrong_checksum[10] ^= 4;
    wrong_checksum[12] ^= 1;
    let mut wrong_length = gzip(b"text");
    let len = wrong_length.len();
    wrong_length[len - 4] ^= 1;
    vec![
        (
            "a compressed archive with each field in a header",
            fields(all_fields),
            SUCCESS,
        ),
        (
            "a compressed archive with a wrong checksum of a header",
            wrong_checksum,
            MALFORMED,
        ),
        (
            "a compressed archive with a reserved flag",
            fields(all_fields | RESERVED),
            MALFORMED,
        ),
        (
            "a compressed archive with a name that has no end",
            [BAG_TAR, &[0x1F, 0x8B, 8, HAS_NAME, 0, 0, 0, 0, 0, 0, b'a']].concat(),
            MALFORMED,
        ),
        (
            "a compressed archive with a wrong length of the content",
            before_bag(wrong_length),
            MALFORMED,
        ),
        (
            "a compressed archive with a different method in its second part",
            [BAG_TAR, &[0x1F, 0x8B, 7], &gzip(b"")[3..]].concat(),
            MALFORMED,
        ),
        (
            "a compressed archive with stored blocks with no data",
            empty_blocks(EmptyBlock::Stored, 100_000),
            LIMIT,
        ),
        (
            "a compressed archive with dynamic blocks with no data",
            empty_blocks(EmptyBlock::Dynamic, 500),
            LIMIT,
        ),
        (
            "a compressed archive with only short matches",
            member(0, b"", &matches, &content),
            LIMIT,
        ),
        (
            "a compressed archive with long codes before a bag",
            before_bag(long_codes(1_000, true)),
            MALFORMED,
        ),
        (
            "a compressed archive with matches of long codes",
            before_bag(long_codes(64_000, false)),
            LIMIT,
        ),
        (
            "a compressed archive with more matches of long codes",
            before_bag(long_codes(66_000, false)),
            LIMIT,
        ),
        (
            "a compressed archive with literals and matches of long codes",
            long_codes(56_000, true),
            LIMIT,
        ),
        (
            "a compressed archive with a comment that is too long",
            with_text(HAS_COMMENT, 3_900_000),
            LIMIT,
        ),
        (
            "a compressed archive with a long comment in each part",
            with_text(HAS_COMMENT, 38_000).repeat(100),
            LIMIT,
        ),
        (
            "a compressed archive with a long comment and its checksum",
            with_text(HAS_COMMENT | HAS_CHECKSUM, 1_100_000),
            LIMIT,
        ),
        (
            "a compressed archive with a long name and its checksum",
            with_text(HAS_NAME | HAS_CHECKSUM, 1_100_000),
            LIMIT,
        ),
        (
            "a compressed archive with a comment and its checksum in each part",
            with_text(HAS_COMMENT | HAS_CHECKSUM, 27_500).repeat(40),
            LIMIT,
        ),
    ]
}
