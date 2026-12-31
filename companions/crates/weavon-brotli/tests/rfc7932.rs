use weavon_base::hash::Sha256;

#[test]
fn appendix_a_bytes() {
    let data = include_bytes!("../src/dictionary.bin");
    assert_eq!(data.len(), 122_784);
    assert_eq!(
        Sha256::digest(data).to_string(),
        "20e42eb1b511c21806d4d227d07e5dd06877d8ce7b3a817f378f313653f35c70"
    );
}

mod support;

use support::{CHAIN, mixed, noise, pages, repeated};
use weavon_base::{
    BudgetError, Fuel,
    deflate::{self, Encoding, Trailing},
};
use weavon_brotli::{
    BrotliError::{self, *},
    BrotliLimits, decode, decode_to,
};

const QUALITIES: [&[u8]; 12] = [
    include_bytes!("fixtures/q0.br"),
    include_bytes!("fixtures/q1.br"),
    include_bytes!("fixtures/q2.br"),
    include_bytes!("fixtures/q3.br"),
    include_bytes!("fixtures/q4.br"),
    include_bytes!("fixtures/q5.br"),
    include_bytes!("fixtures/q6.br"),
    include_bytes!("fixtures/q7.br"),
    include_bytes!("fixtures/q8.br"),
    include_bytes!("fixtures/q9.br"),
    include_bytes!("fixtures/q10.br"),
    include_bytes!("fixtures/q11.br"),
];
const ONE: &[u8] = include_bytes!("fixtures/one.br");
const REPEATED: &[u8] = include_bytes!("fixtures/repeated.br");

fn grant() -> Fuel {
    Fuel::new(32 << 20, 100_000_000, 16)
}

fn read(bytes: &[u8]) -> Result<Vec<u8>, BrotliError> {
    decode(bytes, BrotliLimits::default(), &mut grant())
}

fn check(bytes: &[u8], expected: &[u8]) -> Result<(), BrotliError> {
    assert_eq!(decode(bytes, expected.len(), &mut grant())?, expected);
    let mut streamed = Vec::new();
    let count = decode_to(bytes, expected.len(), &mut grant(), |chunk| {
        assert!((1..=65536).contains(&chunk.len()));
        streamed.extend_from_slice(chunk);
        Ok(())
    })?;
    assert_eq!(count, expected.len());
    assert_eq!(streamed, expected);
    Ok(())
}

#[test]
fn all_encoder_qualities() -> Result<(), BrotliError> {
    let expected = mixed();
    for bytes in QUALITIES {
        check(bytes, &expected)?;
    }
    Ok(())
}

#[test]
fn empty_and_stored_blocks() -> Result<(), BrotliError> {
    check(include_bytes!("fixtures/empty.br"), b"")?;
    check(ONE, b"a")?;
    check(include_bytes!("fixtures/noise.br"), &noise(4096))
}

#[test]
fn multiblock_streams_reuse_history_across_wraps() -> Result<(), BrotliError> {
    check(REPEATED, &repeated())?;
    check(include_bytes!("fixtures/pages.br"), &pages(14_000))
}

#[test]
fn writer_uses_only_a_window_and_propagates_failure() -> Result<(), BrotliError> {
    let plain = repeated();
    let mut fuel = Fuel::new(64 << 10, 5_000_000, 16);
    let mut offset = 0;
    decode_to(REPEATED, plain.len(), &mut fuel, |part| {
        assert_eq!(part, &plain[offset..offset + part.len()]);
        offset += part.len();
        Ok(())
    })?;
    assert_eq!(offset, plain.len());
    let mut calls = 0;
    let result = decode_to(REPEATED, plain.len(), &mut grant(), |_| {
        calls += 1;
        Err(Writer)
    });
    assert_eq!(result, Err(Writer));
    assert_eq!(calls, 1);
    Ok(())
}

#[test]
fn both_pdf_filter_orders() -> Result<(), String> {
    let mut fuel = grant();
    let coded = include_bytes!("fixtures/text.br");
    let outer =
        deflate::encode_zlib(coded, Encoding::Fixed, &mut fuel).map_err(|e| format!("{e:?}"))?;
    let inner =
        deflate::decode_zlib(&outer, Trailing::Strict, &mut fuel).map_err(|e| format!("{e:?}"))?;
    assert_eq!(decode(&inner, CHAIN.len(), &mut fuel), Ok(CHAIN.to_vec()));
    let zlib = decode(include_bytes!("fixtures/zlib.br"), 1024, &mut fuel)
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(
        deflate::decode_zlib(&zlib, Trailing::Strict, &mut fuel),
        Ok(CHAIN.to_vec())
    );
    Ok(())
}

#[test]
fn every_truncation_is_an_error() {
    for data in [ONE, QUALITIES[0], QUALITIES[11], REPEATED] {
        for n in 0..data.len() {
            assert_eq!(
                read(&data[..n]),
                Err(Truncated),
                "length {n} of {}",
                data.len()
            );
        }
    }
}

#[test]
fn padding_and_end_of_stream() {
    assert_eq!(read(&[0x7b]), Err(Padding));
    assert_eq!(read(&[0x3b, 0]), Err(TrailingData));
    assert_eq!(read(&[0x3b, 0x3b]), Err(TrailingData));
    let permissive = BrotliLimits {
        allow_trailing: true,
        ..BrotliLimits::default()
    };
    assert_eq!(decode(&[0x3b, 9], permissive, &mut grant()), Ok(vec![]));
    assert_eq!(decode(&[0xfb, 9], permissive, &mut grant()), Err(Padding));
    let mut flipped = ONE.to_vec();
    flipped[4] ^= 4;
    assert_eq!(read(&flipped), Err(Padding));
    flipped = ONE.to_vec();
    flipped[3] ^= 1;
    assert_eq!(read(&flipped), Ok(b"`".to_vec()));
}

#[test]
fn output_limit_precedes_allocation() {
    let mut fuel = Fuel::new(0, 1_000_000, 16);
    assert_eq!(decode(REPEATED, 1000, &mut fuel), Err(OutputLimit));
    assert_eq!(decode(ONE, 0, &mut fuel), Err(OutputLimit));
    assert_eq!(
        decode(ONE, 1, &mut fuel),
        Err(Budget(BudgetError::BytesExhausted))
    );
    assert_eq!(
        decode(QUALITIES[11], 5000, &mut fuel),
        Err(Budget(BudgetError::BytesExhausted))
    );
    let mut no_steps = Fuel::new(4000, 0, 16);
    assert_eq!(
        decode(ONE, 1, &mut no_steps),
        Err(Budget(BudgetError::StepsExhausted))
    );
    assert_eq!(no_steps.bytes_left(), 4000);
    assert_eq!(
        decode(REPEATED, repeated().len() - 1, &mut grant()),
        Err(OutputLimit)
    );
}

#[test]
fn byte_and_step_grants_are_exact() -> Result<(), BrotliError> {
    let mut fuel = grant();
    let expected = decode(QUALITIES[11], 5000, &mut fuel)?;
    let bytes = grant().bytes_left() - fuel.bytes_left();
    let steps = grant().steps_left() - fuel.steps_left();
    let run = |b, s| decode(QUALITIES[11], 5000, &mut Fuel::new(b, s, 16));
    assert_eq!(run(bytes, steps), Ok(expected));
    assert_eq!(
        run(bytes - 1, steps),
        Err(Budget(BudgetError::BytesExhausted))
    );
    assert_eq!(
        run(bytes, steps - 1),
        Err(Budget(BudgetError::StepsExhausted))
    );
    Ok(())
}

#[derive(Default)]
struct Bits {
    data: Vec<u8>,
    used: usize,
}

impl Bits {
    fn put(&mut self, n: usize, width: usize) {
        assert!(n < 1 << width);
        for i in 0..width {
            if self.used == 0 {
                self.data.push(0);
            }
            let end = self.data.len() - 1;
            self.data[end] |= (((n >> i) & 1) as u8) << self.used;
            self.used = (self.used + 1) % 8;
        }
    }

    fn simple(&mut self, width: usize, ids: &[usize]) {
        self.put(1, 2);
        self.put(ids.len() - 1, 2);
        for &id in ids {
            self.put(id, width);
        }
    }

    fn stored(&mut self, data: &[u8]) {
        self.put(0, 3);
        self.put(data.len() - 1, 16);
        self.put(1, 1);
        self.used = 0;
        self.data.extend(data);
    }

    fn last(&mut self, len: usize) {
        self.put(1, 4);
        self.put(len - 1, 16);
    }

    fn single_block(len: usize) -> Self {
        let mut bits = Self::default();
        bits.put(0, 1);
        bits.last(len);
        bits.put(0, 13);
        bits
    }
}

#[test]
fn every_window_and_reserved_header() {
    for (bits, value, width) in [
        (10, 33, 7),
        (11, 49, 7),
        (12, 65, 7),
        (13, 81, 7),
        (14, 97, 7),
        (15, 113, 7),
        (16, 0, 1),
        (17, 1, 7),
        (18, 3, 4),
        (19, 5, 4),
        (20, 7, 4),
        (21, 9, 4),
        (22, 11, 4),
        (23, 13, 4),
        (24, 15, 4),
    ] {
        let mut stream = Bits::default();
        stream.put(value, width);
        stream.put(3, 2);
        let mut limits = BrotliLimits {
            max_window_bits: bits,
            ..BrotliLimits::default()
        };
        assert_eq!(
            decode(&stream.data, limits, &mut Fuel::new(0, 100, 0)),
            Ok(vec![])
        );
        limits.max_window_bits -= 1;
        assert_eq!(decode(&stream.data, limits, &mut grant()), Err(WindowLimit));
    }
    assert_eq!(read(&[0x91, 0x0a]), Err(Header));
}

#[test]
fn metadata_and_stored_alignment() {
    assert_eq!(read(&[0x0c, 3]), Ok(vec![]));
    assert_eq!(read(&[0x1a]), Ok(vec![]));
    assert_eq!(read(&[0x2c, 0, b'a', 3]), Ok(vec![]));
    assert_eq!(read(&[0x1c, 3]), Err(Metadata));
    assert_eq!(read(&[0x4c, 1, 0, 3]), Err(Metadata));
    assert_eq!(read(&[0x2c, 3, 1]), Err(Truncated));
    assert_eq!(read(&[0x8c, 3]), Err(Padding));
    let mut stream = Bits::default();
    stream.put(0, 1);
    stream.stored(b"abc");
    stream.put(3, 2);
    assert_eq!(read(&stream.data), Ok(b"abc".to_vec()));
    stream.data[2] |= 128;
    assert_eq!(read(&stream.data), Err(Padding));
    for n in [5, 6] {
        let mut stream = Bits::default();
        stream.put(0, 2);
        stream.put(n - 4, 2);
        stream.put(0, n * 4);
        assert_eq!(read(&stream.data), Err(BlockLength));
    }
}

#[test]
fn malformed_prefix_codes() {
    let mut duplicate = Bits::single_block(1);
    duplicate.simple(8, &[2, 2]);
    assert_eq!(read(&duplicate.data), Err(Huffman));
    let mut invalid = Bits::single_block(1);
    invalid.simple(8, &[0]);
    invalid.simple(10, &[704]);
    assert_eq!(read(&invalid.data), Err(Huffman));
    let mut over = Bits::single_block(1);
    over.put(0, 2);
    over.put(7, 4);
    over.put(3, 3);
    over.put(7, 4);
    assert_eq!(read(&over.data), Err(Huffman));
    let mut over = Bits::single_block(1);
    over.put(0, 2);
    over.put(7, 4);
    over.put(7, 4);
    over.put(1, 3);
    assert_eq!(read(&over.data), Err(Huffman));
    let mut incomplete = Bits::single_block(1);
    incomplete.put(0, 2);
    incomplete.put(3, 3);
    incomplete.put(3, 3);
    incomplete.put(0, 32);
    assert_eq!(read(&incomplete.data), Err(Huffman));
}

#[test]
fn both_four_symbol_tree_shapes() -> Result<(), BrotliError> {
    for (shape, code, count, expected) in [
        (0, 0b11_01_10_00, 8, b"abcd"),
        (1, 0b1_1101_1010, 9, b"dbac"),
    ] {
        let mut stream = Bits::single_block(4);
        stream.simple(8, &[100, 98, 99, 97]);
        stream.put(shape, 1);
        stream.simple(10, &[32]);
        stream.simple(6, &[0]);
        stream.put(code, count);
        check(&stream.data, expected)?;
    }
    Ok(())
}

#[test]
fn all_literal_context_modes_use_run_lengths_and_inverse_mtf() -> Result<(), BrotliError> {
    for (mode, context) in [1usize, 16, 50, 26].into_iter().enumerate() {
        let mut stream = Bits::default();
        stream.put(0, 1);
        stream.stored(b"1A");
        stream.last(1);
        stream.put(0, 9);
        stream.put(mode, 2);
        stream.put(1, 4);
        stream.put(9, 5);
        let left = context.ilog2() as usize;
        let right = (62 - context).ilog2() as usize;
        stream.simple(3, &[6, left, right]);
        stream.put(if left < right { 1 } else { 3 }, 2);
        stream.put(context - (1 << left), left);
        stream.put(0, 2);
        stream.put(if left < right { 3 } else { 1 }, 2);
        stream.put(62 - context - (1 << right), right);
        stream.put(1, 1);
        stream.put(0, 1);
        stream.simple(8, &[88]);
        stream.simple(8, &[89]);
        stream.simple(10, &[8]);
        stream.simple(6, &[0]);
        check(&stream.data, b"1AY")?;
    }
    Ok(())
}

#[test]
fn switching_literal_command_and_distance_blocks() -> Result<(), BrotliError> {
    for switch in [0, 1] {
        let mut stream = Bits::default();
        stream.put(0, 1);
        stream.last(10);
        for _ in 0..3 {
            stream.put(1, 4);
            stream.simple(2, &[switch]);
            stream.simple(5, &[0]);
            stream.put(0, 2);
        }
        stream.put(2 << 2, 6);
        stream.put(0, 4);
        for size in [64, 4] {
            stream.put(1, 4);
            stream.put(0, 1);
            stream.simple(1, &[0, 1]);
            for id in [0, 1] {
                for _ in 0..size {
                    stream.put(id, 1);
                }
            }
            stream.put(0, 1);
        }
        stream.simple(8, &[65]);
        stream.simple(8, &[66]);
        stream.simple(10, &[136]);
        stream.simple(10, &[144]);
        stream.simple(7, &[16]);
        stream.simple(7, &[17]);
        stream.put(0, 14);
        check(&stream.data, b"AAABABABBB")?;
    }
    Ok(())
}

fn word_stream(len: usize, id: usize, result_len: usize) -> Vec<u8> {
    let mut stream = Bits::single_block(result_len);
    stream.simple(8, &[0]);
    let (command, extra, width) = match len {
        2..=9 => (126 + len, 0, 0),
        10..=13 => (192 + (len - 10) / 2, len % 2, 1),
        14..=21 => (194 + (len - 14) / 4, (len - 14) % 4, 2),
        _ => (196, len - 22, 3),
    };
    stream.simple(10, &[command]);
    let high = (id + 4).ilog2() as usize - 1;
    let top = (id + 4) >> high;
    stream.simple(6, &[16 + 2 * (high - 1) + (top - 2)]);
    stream.put(extra, width);
    stream.put(id + 4 - (top << high), high);
    stream.data
}

#[test]
fn appendix_b_all_transforms() -> Result<(), BrotliError> {
    let mut golden = &include_bytes!("fixtures/transforms.bin")[..];
    for transform in 0..=120 {
        let len = usize::from(golden[0]);
        let (word, tail) = golden[1..].split_at(len);
        golden = tail;
        check(&word_stream(10, transform << 10, len), word)?;
        match transform {
            0 => assert_eq!(word, b"categories"),
            3 => assert_eq!(word, b"ategories"),
            9 => assert_eq!(word, b"Categories"),
            12 => assert_eq!(word, b"categorie"),
            44 => assert_eq!(word, b"CATEGORIES"),
            73 => assert_eq!(word, b" the categories of the "),
            _ => {}
        }
    }
    assert!(golden.is_empty());
    Ok(())
}

#[test]
fn every_dictionary_length_and_multibyte_case_change() -> Result<(), BrotliError> {
    let mut data = &include_bytes!("../src/dictionary.bin")[..];
    for (i, size) in [
        1024, 1024, 2048, 2048, 1024, 1024, 1024, 1024, 1024, 512, 512, 256, 128, 128, 256, 128,
        128, 64, 64, 32, 32,
    ]
    .into_iter()
    .enumerate()
    {
        let len = i + 4;
        let (words, rest) = data.split_at(len * size);
        check(&word_stream(len, 0, len), &words[..len])?;
        check(
            &word_stream(len, size - 1, len),
            &words[words.len() - len..],
        )?;
        data = rest;
    }
    assert!(data.is_empty());
    check(
        &word_stream(4, 9 * 1024 + 1023, 4),
        &[0xd9, 0xa8, 0xd8, 0xb4],
    )?;
    check(
        &word_stream(4, 44 * 1024 + 1023, 4),
        &[0xd9, 0xa8, 0xd8, 0x94],
    )?;
    check(
        &word_stream(9, 44 * 1024 + 1023, 9),
        &[0xe0, 0xa4, 0xb7, 0xe0, 0xa4, 0x92, 0xe0, 0xa5, 0x85],
    )
}

#[test]
fn invalid_dictionary_references_and_copy_bounds() {
    assert_eq!(read(&word_stream(4, 121 * 1024, 4)), Err(Distance));
    assert_eq!(read(&word_stream(3, 0, 3)), Err(Distance));
    assert_eq!(read(&word_stream(25, 0, 25)), Err(Distance));
    assert_eq!(read(&word_stream(10, 73 * 1024, 10)), Err(BlockLength));
    let mut stream = Bits::single_block(2);
    stream.simple(8, &[65]);
    stream.simple(10, &[24]);
    stream.simple(6, &[0]);
    assert_eq!(read(&stream.data), Err(BlockLength));
}

#[test]
fn short_distance_codes() -> Result<(), BrotliError> {
    let prefix = b"abcdefghijklmnop";
    for (code, back) in [4, 11, 15, 16, 3, 5, 2, 6, 1, 7, 10, 12, 9, 13, 8, 14]
        .into_iter()
        .enumerate()
    {
        let mut stream = Bits::default();
        stream.put(0, 1);
        stream.stored(prefix);
        stream.last(2);
        stream.put(0, 13);
        stream.simple(8, &[0]);
        stream.simple(10, &[128]);
        stream.simple(6, &[code]);
        let mut expected = prefix.to_vec();
        for _ in 0..2 {
            expected.push(expected[expected.len() - back]);
        }
        check(&stream.data, &expected)?;
    }
    Ok(())
}

#[test]
fn postfix_and_direct_distances() -> Result<(), BrotliError> {
    let prefix: Vec<_> = (0..=255).collect();
    for postfix in 0..=3 {
        let direct = 15 << postfix;
        let alphabet: usize = 16 + direct + (48 << postfix);
        let width = (alphabet - 1).ilog2() as usize + 1;
        for (code, extra, back) in [
            (15 + direct, 0, direct),
            (16 + direct, 1, direct + (1 << postfix) + 1),
            (16 + direct + (1 << postfix) - 1, 1, direct + (2 << postfix)),
        ] {
            let mut stream = Bits::default();
            stream.put(0, 1);
            stream.stored(&prefix);
            stream.last(2);
            stream.put(0, 3);
            stream.put(postfix, 2);
            stream.put(15, 4);
            stream.put(0, 4);
            stream.simple(8, &[0]);
            stream.simple(10, &[128]);
            stream.simple(width, &[code]);
            stream.put(extra, extra);
            let mut expected = prefix.clone();
            expected.extend_from_slice(&prefix[256 - back..258 - back]);
            check(&stream.data, &expected)?;
        }
    }
    Ok(())
}

#[test]
fn distance_cache_survives_meta_blocks_and_skips_implicit_codes() -> Result<(), BrotliError> {
    let mut stream = Bits::default();
    stream.put(0, 1);
    stream.stored(b"abcdefgh");
    for (command, code) in [(128, 5), (0, 0), (128, 1)] {
        stream.put(0, 3);
        stream.put(1, 16);
        stream.put(0, 14);
        stream.simple(8, &[0]);
        stream.simple(10, &[command]);
        stream.simple(6, &[code]);
    }
    stream.put(3, 2);
    check(&stream.data, b"abcdefghdefgde")
}

#[test]
fn negative_short_distance_is_rejected() {
    let mut stream = Bits::default();
    stream.put(0, 1);
    stream.stored(b"a");
    stream.last(4);
    stream.put(0, 13);
    stream.simple(8, &[0]);
    stream.simple(10, &[128]);
    stream.simple(6, &[4, 8]);
    stream.put(1, 2);
    assert_eq!(read(&stream.data), Err(Distance));
}

#[test]
fn mutations_stay_within_grants() {
    let mut sample = QUALITIES[11].to_vec();
    let count = if cfg!(debug_assertions) {
        1000
    } else {
        100_000
    };
    for i in 0..count {
        let offset = i % sample.len();
        let delta = (i / sample.len() % 255 + 1) as u8;
        sample[offset] ^= delta;
        if i >= sample.len() * 255 {
            let second = (offset + 1) % sample.len();
            sample[second] ^= 0xa5;
        }
        let mut fuel = Fuel::new(65536, 100_000, 16);
        if let Ok(plain) = decode(&sample, 8192, &mut fuel) {
            assert!(plain.len() <= 8192);
            let mut streamed = Vec::new();
            let n = decode_to(&sample, 8192, &mut Fuel::new(65536, 100_000, 16), |part| {
                streamed.extend_from_slice(part);
                Ok(())
            });
            assert_eq!(n, Ok(plain.len()));
            assert_eq!(streamed, plain);
        }
        sample.copy_from_slice(QUALITIES[11]);
    }
    println!("mutations={count}");
}

#[test]
fn legal_large_windows_allocate_only_reachable_history() -> Result<(), BrotliError> {
    let large = include_bytes!("fixtures/large.br");
    assert_eq!((large[0], large[1] & 63), (0x11, 30));
    check(large, &mixed())?;
    let limits = BrotliLimits {
        max_window_bits: 24,
        ..BrotliLimits::default()
    };
    assert_eq!(decode(large, limits, &mut grant()), Err(WindowLimit));
    for width in 10..=62 {
        let mut stream = Bits::default();
        stream.put(0x11, 8);
        stream.put(width, 6);
        stream.stored(b"Y");
        stream.put(3, 2);
        let mut fuel = Fuel::new(1, 100, 0);
        assert_eq!(decode(&stream.data, usize::MAX, &mut fuel)?, b"Y");
        assert_eq!(fuel.bytes_left(), 0);
        let mut fuel = Fuel::new(1, 100, 0);
        let count = decode_to(&stream.data, usize::MAX, &mut fuel, |chunk| {
            assert_eq!(chunk, b"Y");
            Ok(())
        })?;
        assert_eq!(count, 1);
        assert_eq!(fuel.bytes_left(), 0);
    }
    for width in [0, 9, 63] {
        assert_eq!(read(&[0x11, width]), Err(Header));
    }
    assert_eq!(read(&[0x11]), Err(Truncated));
    Ok(())
}

fn large_with_distance(postfix: usize, direct: usize, symbol: usize, command: usize) -> Bits {
    let mut stream = Bits::default();
    stream.put(0x11, 8);
    stream.put(62, 6);
    stream.last(1);
    stream.put(0, 3);
    stream.put(postfix, 2);
    stream.put(direct >> postfix, 4);
    stream.put(0, 4);
    stream.simple(8, &[90]);
    stream.simple(10, &[command]);
    let alphabet = 16 + direct + (124 << postfix);
    stream.simple((alphabet - 1).ilog2() as usize + 1, &[symbol]);
    stream
}

#[test]
fn large_distance_alphabets_validate_unused_symbols() -> Result<(), BrotliError> {
    for (postfix, direct, max) in [(0, 0, 137), (0, 1, 137), (3, 32, 971), (3, 120, 1055)] {
        check(&large_with_distance(postfix, direct, max, 8).data, b"Z")?;
        assert_eq!(
            read(&large_with_distance(postfix, direct, max + 1, 8).data),
            Err(Distance)
        );
    }
    let mut stream = large_with_distance(0, 0, 137, 128);
    assert_eq!(read(&stream.data), Err(Truncated));
    stream.put(0, 61);
    assert_eq!(read(&stream.data), Err(Distance));
    Ok(())
}

#[test]
fn pdf_stage_limits_use_original_and_current_lengths() -> Result<(), BrotliError> {
    assert_eq!(
        BrotliLimits::for_pdf(500, 5, usize::MAX)?.max_output_bytes,
        65_536 + 5 * 128
    );
    assert_eq!(
        BrotliLimits::for_pdf(1, 500, usize::MAX)?.max_output_bytes,
        65_536 + 128
    );
    assert_eq!(BrotliLimits::for_pdf(1, 500, 17)?.max_output_bytes, 17);
    assert_eq!(
        BrotliLimits::for_pdf(16 << 20, 16 << 20, usize::MAX)?.max_output_bytes,
        16 << 20
    );
    assert_eq!(BrotliLimits::for_pdf(usize::MAX, 2, 100), Err(InputLimit));
    assert_eq!(BrotliLimits::for_pdf(2, usize::MAX, 100), Err(InputLimit));
    let limits = BrotliLimits::for_pdf(REPEATED.len(), REPEATED.len(), 16 << 20)?;
    assert_eq!(decode(REPEATED, limits, &mut grant()), Err(OutputLimit));
    Ok(())
}

#[test]
fn all_insert_and_copy_symbols() -> Result<(), BrotliError> {
    let insert: [usize; 25] = [
        0, 1, 2, 3, 4, 5, 6, 8, 10, 14, 18, 26, 34, 50, 66, 98, 130, 194, 322, 578, 1090, 2114,
        6210, 22594, 16_799_810,
    ];
    let copy: [usize; 25] = [
        2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 18, 22, 30, 38, 54, 70, 102, 134, 198, 326, 582, 1094,
        2118, 16_779_334,
    ];
    for code in 0..704 {
        let group = code / 64;
        let i = [0, 0, 0, 0, 8, 8, 0, 16, 8, 16, 16][group] + (code / 8) % 8;
        let j = [0, 8, 0, 8, 0, 8, 16, 0, 16, 8, 16][group] + code % 8;
        let mut stream = Bits::default();
        stream.put(0, 1);
        stream.stored(b"1234");
        stream.last(insert[i] + copy[j]);
        stream.put(0, 13);
        stream.simple(8, &[88]);
        stream.simple(10, &[code]);
        stream.simple(6, &[8]);
        stream.put(0, (insert[i + 1] - insert[i]).ilog2() as usize);
        stream.put(0, (copy[j + 1] - copy[j]).ilog2() as usize);
        let mut expected = b"1234".to_vec();
        expected.resize(4 + insert[i], b'X');
        let back = if code < 128 { 4 } else { 1 };
        for _ in 0..copy[j] {
            expected.push(expected[expected.len() - back]);
        }
        check(&stream.data, &expected)?;
    }
    Ok(())
}

#[test]
fn context_map_rejects_runs_past_end_and_missing_trees() {
    for oversized in [true, false] {
        let mut stream = Bits::default();
        stream.put(0, 1);
        stream.last(1);
        stream.put(0, 11);
        stream.put(1, 4);
        stream.put(11, 5);
        stream.simple(3, &[6]);
        stream.put(usize::from(oversized), 6);
        stream.put(0, 1);
        assert_eq!(read(&stream.data), Err(ContextMap));
    }
}

#[test]
fn zero_output_dictionary_word_does_not_end_the_block() -> Result<(), BrotliError> {
    let mut stream = Bits::single_block(1);
    stream.simple(8, &[65]);
    stream.simple(10, &[8, 130]);
    let id = 54 << 10;
    stream.simple(6, &[43]);
    stream.put(1, 1);
    stream.put(id + 4 - (3 << 14), 14);
    stream.put(0, 1);
    check(&stream.data, b"A")
}
