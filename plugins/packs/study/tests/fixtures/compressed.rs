//! Packages whose compressed data uses much fuel.

use weavon_plugin_kit::testing::{RawFile, long_codes, raw_zip, short_matches};

use super::damage::{
    Case, LIMIT, MALFORMED, Numbers, SUCCESS, new_package, old_collection, old_package, one_card,
    one_note,
};
use super::{
    OLD, WEIGHTS_256, ZSTD_BLOCK, ZstdBlock, entry, huffman_frame, raw_blocks, zstd, zstd_frame,
};

pub(crate) fn cases() -> Vec<Case> {
    [
        repeated_cases(),
        frame_cases(),
        block_cases(),
        deflate_cases(),
    ]
    .concat()
}

fn repeated_cases() -> Vec<Case> {
    let old = zstd(&entry(OLD, "collection.anki2"));
    // One literal, and one match of 65,539 bytes at the distance 1.
    let long_match = [9, b'x', 1, 0x54, 1, 0, 52, 0, 0, 1];
    let long_match = ZstdBlock::Compressed(long_match.to_vec());
    let one_byte = ZstdBlock::Repeated(b'x', ZSTD_BLOCK);
    vec![
        (
            "compressed data that repeats one byte",
            new_package(&zstd_frame(None, &vec![one_byte; 400])),
            LIMIT,
        ),
        (
            "compressed data that repeats one match",
            new_package(&zstd_frame(None, &vec![long_match; 800])),
            LIMIT,
        ),
        (
            "a content size that is too large for the data",
            new_package(&zstd_frame(Some(200 << 20), &raw_blocks(b"x"))),
            LIMIT,
        ),
        (
            "a Huffman table with a symbol after the last byte value",
            new_package(&[old, huffman_frame(WEIGHTS_256, &[0, 1])].concat()),
            MALFORMED,
        ),
    ]
}

/// Packages with a collection and then a second frame.
fn frame_cases() -> Vec<Case> {
    const LITERAL: [u8; 2] = [9, b'x'];
    let old = zstd(&entry(OLD, "collection.anki2"));
    let then = |frame: Vec<u8>| new_package(&[&old[..], &frame].concat());
    let then_block = |block: Vec<u8>| {
        let blocks = [ZstdBlock::Raw(b"x".to_vec()), ZstdBlock::Compressed(block)];
        then(zstd_frame(None, &blocks))
    };
    // A match of 65,539 bytes after one literal.
    let and_literals = |count: u32| {
        let literals = 1 | 3 << 2 | (count + 1) << 4;
        let head = [&literals.to_le_bytes()[..3], b"x"].concat();
        then_block([&head[..], &[1, 0x54, 1, 0, 52, 0, 0, 1]].concat())
    };
    let most = ZSTD_BLOCK as u32 - 65_540;
    let with_modes = |modes: u8| then_block([&LITERAL[..], &[1, modes, 1, 0, 0, 1]].concat());
    // A match of three bytes at the distance 2,048, after 2,049 bytes.
    let far_match = [&LITERAL[..], &[1, 0x54, 1, 11, 0, 3, 8]].concat();
    let in_window = |window: u8, blocks: &[ZstdBlock]| {
        let mut frame = zstd_frame(None, blocks);
        frame[5] = window;
        then(frame)
    };
    let kilobyte = ZstdBlock::Raw(vec![b'x'; 1 << 10]);
    let far = [kilobyte.clone(), kilobyte, ZstdBlock::Compressed(far_match)];
    let one_byte = |count: usize| [ZstdBlock::Repeated(b'x', count)];
    // The literals have a header of two bytes, and the last byte tells that the
    // block has no sequence.
    let compressed = |len: usize| {
        let literals = len - 3;
        let head = (1 << 2 | literals << 4) as u16;
        let block = [&head.to_le_bytes()[..], &vec![b'x'; literals], &[0]].concat();
        [ZstdBlock::Compressed(block)]
    };
    vec![
        ("the longest block", and_literals(most), SUCCESS),
        (
            "a block that is too long with its last literals",
            and_literals(most + 1),
            MALFORMED,
        ),
        (
            "a block with a byte after its last literals",
            then_block([&LITERAL[..], &[0, 0]].concat()),
            MALFORMED,
        ),
        ("a block with correct modes", with_modes(0x54), SUCCESS),
        ("a block with a reserved mode", with_modes(0x55), MALFORMED),
        (
            "a block with two reserved modes",
            with_modes(0x57),
            MALFORMED,
        ),
        (
            "a match at the start of the window",
            in_window(0x08, &far),
            SUCCESS,
        ),
        (
            "a match before the smallest window",
            in_window(0, &far),
            MALFORMED,
        ),
        (
            "a match before a window with a fraction",
            in_window(0x07, &far),
            MALFORMED,
        ),
        (
            "a block as long as its window",
            in_window(0, &one_byte(1 << 10)),
            SUCCESS,
        ),
        (
            "a block that is longer than its window",
            in_window(0, &one_byte((1 << 10) + 1)),
            MALFORMED,
        ),
        (
            "a compressed block as long as its window",
            in_window(0, &compressed(1 << 10)),
            SUCCESS,
        ),
        (
            "a compressed block that is longer than its window",
            in_window(0, &compressed((1 << 10) + 1)),
            MALFORMED,
        ),
        (
            "a frame with no content and a compressed block",
            then(zstd_frame(Some(0), &[ZstdBlock::Compressed(vec![0, 0])])),
            MALFORMED,
        ),
    ]
}

fn block_cases() -> Vec<Case> {
    const RLE_CODES: u8 = 0x54;
    let file = old_collection(one_note(), one_card());
    let after = |block: ZstdBlock, count: usize| {
        let mut blocks = raw_blocks(&file);
        blocks.resize(blocks.len() + count, block);
        new_package(&zstd_frame(None, &blocks))
    };
    let compressed = |bytes: &[u8]| ZstdBlock::Compressed(bytes.to_vec());
    let default_codes = [0, 1, 0, 0, 0, 2];
    let long_codes = [0, 1, 0xA8, 0xF4, 0x3F, 0xF3, 0x1F, 0xF4, 0x3F, 0, 0, 0, 4];
    let no_bits = [0, 255, 0, 0, RLE_CODES, 0, 0, 0, 1];
    // Each sequence has one literal and a match of four bytes that starts one byte before it.
    let near_matches = {
        const SEQUENCES: usize = 19_500;
        let literals = (0xD | (SEQUENCES as u32) << 4).to_le_bytes();
        let codes = [(SEQUENCES >> 8) as u8 | 0x80, SEQUENCES as u8, RLE_CODES];
        let block = [&literals[..3], b"x", &codes, &[1, 0, 1, 1]].concat();
        [ZstdBlock::Raw(b"x".to_vec()), compressed(&block)]
    };
    let huffman = {
        const LITERALS: usize = 1 << 16;
        const WEIGHTS: [u8; 2] = [128, 0x10];
        let part = [&vec![0; LITERALS / 4 / 8][..], &[1]].concat();
        let size = (part.len() as u16).to_le_bytes();
        let body = [&WEIGHTS[..], &size, &size, &size, &part.repeat(4)].concat();
        let sizes = 2 | 3 << 2 | (LITERALS as u64) << 4 | (body.len() as u64) << 22;
        [&sizes.to_le_bytes()[..5], &body, &[0]].concat()
    };
    let after_literals = |sequences: usize, count: usize| {
        const LITERALS: usize = 125_000;
        let literals = |len: usize| (0xC | (len as u32) << 4).to_le_bytes()[..3].to_vec();
        let long = [&literals(LITERALS)[..], &[b'x'; LITERALS], &[0]].concat();
        let codes = [(sequences >> 8) as u8 | 0x80, sequences as u8, RLE_CODES];
        let short = [&literals(1)[..], b"x", &codes, &[0, 0, 0, 1]].concat();
        let mut blocks = vec![ZstdBlock::Raw(b"x".to_vec()), compressed(&long)];
        blocks.resize(blocks.len() + count, compressed(&short));
        zstd_frame(None, &blocks)
    };
    let stored = |data: Vec<u8>| raw_zip(&[RawFile::stored("collection.anki21b", &data)]);
    let empty_frame = zstd_frame(Some(0), &[ZstdBlock::Raw(Vec::new())]);
    let frames = [zstd(&file), empty_frame.repeat(60_000)].concat();
    let long_skipped = {
        const LEN: usize = 2_000_000;
        let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
        let mut frame = [0x184D_2A50, LEN as u32].map(u32::to_le_bytes).concat();
        frame.extend((0..LEN).map(|_| numbers.below(256) as u8));
        let sequences = compressed(&[0, 255, 1, 0, RLE_CODES, 0, 0, 0, 1]);
        let mut blocks = raw_blocks(&file);
        blocks.resize(blocks.len() + 12, sequences);
        frame.extend(zstd_frame(None, &blocks));
        frame
    };
    let skipped = [0x50, 0x2A, 0x4D, 0x18, 0, 0, 0, 0];
    let skipped = [zstd(&file), skipped.repeat(160_000)].concat();
    vec![
        (
            "blocks with the default codes and one sequence",
            after(compressed(&default_codes), 1_000),
            LIMIT,
        ),
        (
            "blocks with the longest codes and one sequence",
            after(compressed(&long_codes), 500),
            LIMIT,
        ),
        (
            "blocks with sequences of no bits",
            after(compressed(&no_bits), 2),
            LIMIT,
        ),
        (
            "blocks with matches that are longer than their distances",
            new_package(&zstd_frame(None, &near_matches)),
            MALFORMED,
        ),
        (
            "blocks with literals of one bit",
            after(compressed(&huffman), 12),
            LIMIT,
        ),
        (
            "blocks with no data",
            after(ZstdBlock::Raw(Vec::new()), 200_000),
            LIMIT,
        ),
        ("frames with no data", new_package(&frames), LIMIT),
        ("frames that the reader skips", new_package(&skipped), LIMIT),
        (
            "blocks with sequences of no bits after a frame that the reader skips",
            new_package(&long_skipped),
            LIMIT,
        ),
        (
            "blocks with sequences of no bits after a block with only literals",
            stored(after_literals(31_000, 2)),
            LIMIT,
        ),
    ]
}

/// Bytes that deflate compresses approximately six times.
fn mixed(len: usize) -> Vec<u8> {
    let mut numbers = Numbers::new(0x9E37_79B9_7F4A_7C15);
    let mut bytes = Vec::with_capacity(len);
    while bytes.len() < len {
        bytes.extend((0..8).map(|_| numbers.below(256) as u8));
        bytes.extend([b'x'; 56]);
    }
    bytes
}

fn deflate_cases() -> Vec<Case> {
    let (data, content) = short_matches(350_000);
    let short_matches = RawFile::deflated("collection.anki2", &content, data);
    let long_codes = |count: usize, has_literals: bool| {
        let (data, content) = long_codes(count, has_literals);
        raw_zip(&[RawFile::deflated("collection.anki2", &content, data)])
    };
    vec![
        (
            "a collection of four megabytes with a usual ratio",
            old_package(&mixed(4 << 20)),
            LIMIT,
        ),
        (
            "a collection with only short matches",
            raw_zip(&[short_matches]),
            LIMIT,
        ),
        (
            "a collection with a small number of long codes",
            long_codes(1_000, true),
            MALFORMED,
        ),
        (
            "a collection with matches of long codes",
            long_codes(65_000, false),
            LIMIT,
        ),
        (
            "a collection with literals and matches of long codes",
            long_codes(50_000, true),
            LIMIT,
        ),
    ]
}
