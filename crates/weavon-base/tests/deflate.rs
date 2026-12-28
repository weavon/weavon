//! The Deflate codec: round trips, limits and damaged streams.

use weavon_base::deflate::{
    DeflateError::*, Encoding, Trailing, decode_raw, decode_zlib, encode_raw, encode_zlib,
};
use weavon_base::{BudgetError, Fuel};

fn budget() -> Fuel {
    Fuel::new(1 << 20, 1 << 22, 0)
}

#[test]
fn empty_streams_require_one_step() {
    let raw = encode_raw(b"", Encoding::Fixed, &mut Fuel::new(64, 0, 0));
    let zlib = encode_zlib(b"", Encoding::Stored, &mut Fuel::new(64, 0, 0));
    let exhausted = Budget(BudgetError::StepsExhausted);
    assert_eq!((raw, zlib), (Err(exhausted), Err(exhausted)));
}

#[test]
fn fixed_table_cost_starts_at_three_bytes() -> Result<(), weavon_base::deflate::DeflateError> {
    for (input, steps) in [
        (b"".as_slice(), 1),
        (b"a", 1),
        (b"ab", 2),
        (b"abc", 4096 + 3),
    ] {
        let mut fuel = Fuel::new(64, steps, 0);
        let encoded = encode_raw(input, Encoding::Fixed, &mut fuel)?;
        assert_eq!(fuel.steps_left(), 0);
        assert_eq!(decode_raw(&encoded, &mut budget())?, input);
    }
    Ok(())
}

#[test]
fn only_fixed_matches_require_setup_steps() {
    assert_eq!(
        encode_raw(b"abc", Encoding::Fixed, &mut Fuel::new(64, 4096 + 2, 0)),
        Err(Budget(BudgetError::StepsExhausted))
    );
    assert!(encode_raw(b"abc", Encoding::Stored, &mut Fuel::new(64, 3, 0)).is_ok());
}

#[test]
fn stored_and_fixed_span_block_boundaries() -> Result<(), weavon_base::deflate::DeflateError> {
    for mode in [Encoding::Stored, Encoding::Fixed] {
        for n in [0, 1, 2, 3, 258, 259, 65534, 65535, 65536, 160000] {
            let data: Vec<u8> = (0..n).map(|i| (i % 251) as u8).collect();
            let z = encode_zlib(&data, mode, &mut budget())?;
            assert_eq!(encode_zlib(&data, mode, &mut budget()).as_ref(), Ok(&z));
            assert_eq!(
                decode_zlib(&z, Trailing::Strict, &mut Fuel::new(n, 1 << 22, 0)).as_ref(),
                Ok(&data)
            );
            let raw = &z[2..z.len() - 4];
            assert_eq!(encode_raw(&data, mode, &mut budget()).as_deref(), Ok(raw));
            assert_eq!(decode_raw(raw, &mut budget()).as_ref(), Ok(&data));
            if n != 0 {
                assert_eq!(
                    decode_raw(raw, &mut Fuel::new(n - 1, 1 << 22, 0)),
                    Err(Budget(BudgetError::BytesExhausted))
                );
            }
        }
    }
    Ok(())
}

#[test]
fn only_pdf_mode_accepts_one_line_feed_after_a_valid_checksum() {
    let stream = [120, 156, 75, 76, 74, 6, 0, 2, 77, 1, 39];
    for n in 0..stream.len() {
        assert!(decode_zlib(&stream[..n], Trailing::AllowPdfLf, &mut budget()).is_err());
    }
    assert_eq!(
        decode_zlib(&stream, Trailing::Strict, &mut budget()).as_deref(),
        Ok(&b"abc"[..])
    );
    for suffix in [
        b"\n".as_slice(),
        b"\r",
        b"\r\n",
        b"\n\n",
        b"\x00",
        b"junk",
        &stream,
    ] {
        let z = [&stream[..], suffix].concat();
        assert_eq!(
            decode_zlib(&z, Trailing::Strict, &mut budget()),
            Err(TrailingData)
        );
        let pdf = decode_zlib(&z, Trailing::AllowPdfLf, &mut budget());
        if suffix == b"\n" {
            assert_eq!(pdf.as_deref(), Ok(&b"abc"[..]));
        } else {
            assert_eq!(pdf, Err(TrailingData));
        }
    }
    for i in 7..11 {
        let mut bad = stream;
        bad[i] ^= 1;
        assert_eq!(
            decode_zlib(&bad, Trailing::AllowPdfLf, &mut budget()),
            Err(Checksum)
        );
    }
    assert_eq!(decode_raw(&stream[2..], &mut budget()), Err(TrailingData));
}

#[test]
fn bad_blocks_and_budget_errors() {
    assert_eq!(
        decode_zlib(&[120, 157], Trailing::Strict, &mut budget()),
        Err(Header)
    );
    assert_eq!(decode_raw(&[7], &mut budget()), Err(Block));
    assert_eq!(decode_raw(&[1, 1, 0, 0, 0], &mut budget()), Err(Block));
    assert_eq!(
        decode_raw(&[1, 255, 255, 0, 0], &mut budget()),
        Err(Truncated)
    );
    assert_eq!(decode_raw(&[5, 0, 0, 0, 0], &mut budget()), Err(Huffman));
    assert_eq!(decode_raw(&[3, 2, 0], &mut budget()), Err(Distance));
    assert_eq!(
        decode_raw(&[3, 0], &mut Fuel::new(1, 0, 0)),
        Err(Budget(BudgetError::StepsExhausted))
    );
    assert_eq!(
        encode_zlib(&[0; 32], Encoding::Fixed, &mut Fuel::new(1, 4096 + 32, 0)),
        Err(Budget(BudgetError::BytesExhausted))
    );
}

#[test]
fn input_mutations_stop_within_budget() {
    let mut seed = 13u32;
    let mut data = [0; 64];
    for i in 0..10_000 {
        for byte in &mut data {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = (seed >> 24) as u8;
        }
        let mut f = Fuel::new(128, 1024, 0);
        if let Ok(bytes) = decode_raw(&data[..i % 65], &mut f) {
            assert!(bytes.len() <= 128);
        }
    }
}

#[test]
fn dynamic_tree_and_every_truncated_prefix() {
    let z = [
        120, 218, 237, 193, 1, 13, 0, 0, 0, 194, 160, 172, 239, 95, 194, 30, 14, 40, 0, 0, 0, 224,
        221, 0, 239, 203, 16, 91,
    ];
    assert_eq!(
        decode_zlib(&z, Trailing::Strict, &mut budget()).as_deref(),
        Ok(&[b'a'; 4096][..])
    );
    let raw = &z[2..z.len() - 4];
    for i in 0..raw.len() {
        assert!(decode_raw(&raw[..i], &mut budget()).is_err());
    }
    assert_eq!(
        decode_raw(raw, &mut Fuel::new(4095, 65536, 0)),
        Err(Budget(BudgetError::BytesExhausted))
    );
}

#[test]
fn adaptive_blocks_keep_small_literals_and_store_noise()
-> Result<(), weavon_base::deflate::DeflateError> {
    let mut seed = 17u32;
    let noise: Vec<u8> = (0..12000)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect();
    for (input, kind) in [
        (b"hello".to_vec(), 1),
        (noise.clone(), 0),
        (b"<a>word</a>".repeat(7000), 2),
        (b"{\"a\":true}".repeat(7000), 2),
        (b"weave ".repeat(12000), 2),
    ] {
        let raw = encode_raw(&input, Encoding::Fixed, &mut budget())?;
        assert_eq!((raw[0] >> 1) & 3, kind);
        assert_eq!(decode_raw(&raw, &mut budget())?, input);
        if kind == 0 {
            assert_eq!(raw.len(), input.len() + 5);
        }
    }
    let mut mixed = vec![b'x'; 65535];
    mixed.extend_from_slice(&noise);
    let raw = encode_raw(&mixed, Encoding::Fixed, &mut budget())?;
    assert_eq!(raw[0] & 7, 4);
    assert_eq!(decode_raw(&raw, &mut budget())?, mixed);
    Ok(())
}

#[test]
fn scratch_and_chain_budget_fail_before_work() -> Result<(), weavon_base::deflate::DeflateError> {
    let data = [b'x'; 65535];
    assert_eq!(
        encode_raw(&data, Encoding::Fixed, &mut Fuel::new(65535, 1 << 20, 0)),
        Err(Budget(BudgetError::BytesExhausted))
    );
    let mut f = budget();
    let encoded = encode_raw(&data, Encoding::Fixed, &mut f)?;
    let steps = (1 << 22) - f.steps_left();
    let bytes = (1 << 20) - f.bytes_left();
    assert_eq!(
        encode_raw(&data, Encoding::Fixed, &mut Fuel::new(bytes, steps, 0))?,
        encoded
    );
    assert_eq!(
        encode_raw(&data, Encoding::Fixed, &mut Fuel::new(bytes, steps - 1, 0)),
        Err(Budget(BudgetError::StepsExhausted))
    );
    Ok(())
}
