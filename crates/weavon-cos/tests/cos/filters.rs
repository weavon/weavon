use std::io::{Read, Write};
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use weavon_core::CancelToken;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosError, CosLimits, DataEnd, Filter, FilterParms, Limit, Name, ObjRef, ParsePolicy,
    flate_len,
};

use crate::common::{Failing, Pdf, no_repair, position, zlib, zlib_at};

fn decode(dict: &str, data: &[u8], limits: CosLimits) -> Result<Vec<u8>, CosError> {
    let mut pdf = Pdf::with_catalog();
    pdf.stream(3, dict, data);
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, limits)?;
    let stream = doc.get_object(ObjRef::new(3, 0))?;
    doc.decode_stream(stream.as_stream().unwrap())
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for group in data.chunks(4) {
        let mut padded = [0u8; 4];
        padded[..group.len()].copy_from_slice(group);
        let value = u32::from_be_bytes(padded);
        if value == 0 && group.len() == 4 {
            out.push(b'z');
            continue;
        }
        let mut digits = [0u8; 5];
        let mut rest = value;
        for digit in digits.iter_mut().rev() {
            *digit = (rest % 85) as u8 + b'!';
            rest /= 85;
        }
        out.extend_from_slice(&digits[..group.len() + 1]);
    }
    out.extend_from_slice(b"~>");
    out
}

#[test]
fn each_supported_filter_decodes_its_data() {
    let text = b"Hello, filters. Hello, filters. \x00\x00\x00\x00 end".to_vec();
    let limits = CosLimits::default;
    assert_eq!(
        decode("/Filter /FlateDecode", &zlib(&text), limits()).unwrap(),
        text
    );
    assert_eq!(
        decode("/Filter /AHx", b"48 65 6C\n6c 6F7>", limits()).unwrap(),
        b"Hellop"
    );
    assert_eq!(
        decode("/Filter /ASCII85Decode", b"9jqo^~>", limits()).unwrap(),
        b"Man "
    );
    assert_eq!(
        decode("/Filter /ASCII85Decode", b"9jqo^~ \n>", limits()).unwrap(),
        b"Man "
    );
    assert_eq!(
        decode("/Filter /ASCII85Decode", &ascii85(&text), limits()).unwrap(),
        text
    );
    let run = [2, b'a', b'b', b'c', 254, b'x', 0, b'!', 128, b'q'];
    assert_eq!(
        decode("/Filter /RunLengthDecode", &run, limits()).unwrap(),
        b"abcxxx!"
    );
    let hex: String = zlib(&text)
        .iter()
        .map(|byte| format!("{byte:02x} "))
        .collect();
    let chain = "/Filter [/ASCIIHexDecode /FlateDecode] /DecodeParms [null null]";
    assert_eq!(
        decode(chain, format!("{hex}>").as_bytes(), limits()).unwrap(),
        text
    );
    assert_eq!(decode("", b"raw", limits()).unwrap(), b"raw");
}

fn paeth(left: u8, up: u8, up_left: u8) -> u8 {
    let estimate = i16::from(left) + i16::from(up) - i16::from(up_left);
    let (a, b, c) = (
        (estimate - i16::from(left)).abs(),
        (estimate - i16::from(up)).abs(),
        (estimate - i16::from(up_left)).abs(),
    );
    if a <= b && a <= c {
        left
    } else if b <= c {
        up
    } else {
        up_left
    }
}

fn png_encode(rows: &[Vec<u8>], kinds: &[u8], bpp: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prior = vec![0u8; rows[0].len()];
    for (row, &kind) in rows.iter().zip(kinds) {
        out.push(kind);
        for i in 0..row.len() {
            let left = if i >= bpp { row[i - bpp] } else { 0 };
            let up_left = if i >= bpp { prior[i - bpp] } else { 0 };
            let base = match kind {
                0 => 0,
                1 => left,
                2 => prior[i],
                3 => ((u16::from(left) + u16::from(prior[i])) / 2) as u8,
                _ => paeth(left, prior[i], up_left),
            };
            out.push(row[i].wrapping_sub(base));
        }
        prior.clone_from(row);
    }
    out
}

#[test]
fn png_predictors_of_each_row_type_decode() {
    let rows: Vec<Vec<u8>> = (0..10u8)
        .map(|r| {
            (0..12u8)
                .map(|c| r.wrapping_mul(37) ^ c.wrapping_mul(91))
                .collect()
        })
        .collect();
    let kinds = [0, 1, 2, 3, 4, 4, 3, 2, 1, 0];
    let expected = rows.concat();
    let gray = png_encode(&rows, &kinds, 1);
    let dict = "/Filter /FlateDecode /DecodeParms <</Predictor 15 /Columns 12>>";
    assert_eq!(
        decode(dict, &zlib(&gray), CosLimits::default()).unwrap(),
        expected
    );
    let rgb = png_encode(&rows, &kinds, 3);
    let dict = "/Filter /FlateDecode /DecodeParms <</Predictor 12 /Colors 3 /Columns 4>>";
    assert_eq!(
        decode(dict, &zlib(&rgb), CosLimits::default()).unwrap(),
        expected
    );
    let bad = [5u8, 0, 0];
    let dict = "/Filter /FlateDecode /DecodeParms <</Predictor 12 /Columns 2>>";
    assert!(matches!(
        decode(dict, &zlib(&bad), CosLimits::default()),
        Err(CosError::Malformed { .. })
    ));
}

#[test]
fn the_tiff_predictor_decodes_8_bit_and_4_bit_components() {
    let rows: [[u8; 6]; 2] = [[10, 20, 30, 15, 25, 35], [200, 100, 50, 210, 90, 60]];
    let mut encoded = Vec::new();
    for row in rows {
        encoded.extend_from_slice(&row[..3]);
        encoded.extend((3..6).map(|i| row[i].wrapping_sub(row[i - 3])));
    }
    let dict = "/Filter /FlateDecode /DecodeParms <</Predictor 2 /Colors 3 /Columns 2>>";
    assert_eq!(
        decode(dict, &zlib(&encoded), CosLimits::default()).unwrap(),
        rows.concat()
    );
    let nibbles = [3u8, 7, 1, 15];
    let deltas = [3u8, 4, (1u8.wrapping_sub(7)) & 15, 14];
    let packed = [deltas[0] << 4 | deltas[1], deltas[2] << 4 | deltas[3]];
    let dict = "/Filter /FlateDecode /DecodeParms <</Predictor 2 /BitsPerComponent 4 /Columns 4>>";
    assert_eq!(
        decode(dict, &zlib(&packed), CosLimits::default()).unwrap(),
        [nibbles[0] << 4 | nibbles[1], nibbles[2] << 4 | nibbles[3]]
    );
}

#[test]
fn a_flate_bomb_stops_at_the_decoded_length_limit() {
    let bomb = zlib(&vec![0u8; 4 << 20]);
    assert!(bomb.len() < 64 << 10);
    let limits = CosLimits {
        max_decoded_len: 1 << 20,
        ..no_repair()
    };
    assert!(matches!(
        decode("/Filter /FlateDecode", &bomb, limits),
        Err(CosError::Limit(Limit::DecodedLen))
    ));
    let limits = CosLimits {
        max_decoded_len: 4 << 20,
        ..no_repair()
    };
    assert_eq!(
        decode("/Filter /FlateDecode", &bomb, limits).unwrap().len(),
        4 << 20
    );
}

#[test]
fn flate_data_cut_after_some_output_gives_that_output() {
    let text: Vec<u8> = (0..4096u32).map(|i| (i * 7919 % 251) as u8).collect();
    let full = zlib(&text);
    let flate = |data: &[u8]| decode("/Filter /FlateDecode", data, CosLimits::default());
    assert_eq!(flate(&full[..full.len() - 4]).unwrap(), text);
    let half = flate(&full[..full.len() / 2]).unwrap();
    assert!(!half.is_empty() && half.len() < text.len());
    assert!(text.starts_with(&half));
}

#[test]
fn a_filter_tells_that_flate_data_ends_early() {
    let full = zlib(&[b'a'; 4096]);
    for policy in [ParsePolicy::Strict, ParsePolicy::Repair] {
        let limits = CosLimits {
            policy,
            ..CosLimits::default()
        };
        let end = |filter: Filter, data: &[u8]| {
            let parms = FilterParms::new(|_| None);
            filter.decode_ending(data, &parms, &limits, &mut Vec::new())
        };
        assert_eq!(end(Filter::Flate, &full).unwrap(), DataEnd::Complete);
        let cut = &full[..full.len() - 4];
        assert_eq!(end(Filter::Flate, cut).unwrap(), DataEnd::Early);
        for (data, max, len, expected) in [
            (&full[..], 4096, 4096, Some(DataEnd::Complete)),
            (cut, 4096, 4096, Some(DataEnd::Early)),
            (&full[..], 4095, 4096, None),
            (b"no", 4096, 0, None),
        ] {
            let limits = CosLimits {
                max_decoded_len: max,
                ..limits.clone()
            };
            let (count, end) = flate_len(data, &limits);
            assert_eq!((count, end.ok()), (len, expected));
        }
        assert_eq!(end(Filter::AsciiHex, b"41").unwrap(), DataEnd::Complete);
    }
}

#[test]
fn decode_returns_no_value() {
    type Decode = fn(Filter, &[u8], &FilterParms, &CosLimits, &mut Vec<u8>) -> Result<(), CosError>;
    let decode: Decode = Filter::decode;
    let mut out = Vec::new();
    let cut = &zlib(b"text")[..10];
    decode(
        Filter::Flate,
        cut,
        &FilterParms::new(|_| None),
        &CosLimits::default(),
        &mut out,
    )
    .unwrap();
    assert_eq!(out, b"text");
}

#[test]
fn the_length_of_flate_data_agrees_with_its_decoded_bytes() {
    let text: Vec<u8> = (0..60_000u32).map(|i| (i * 7919 % 251) as u8).collect();
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&text).unwrap();
    let raw = encoder.finish().unwrap();
    let full = zlib(&text);
    let mut inputs = vec![raw.clone(), raw[..raw.len() / 2].to_vec(), Vec::new()];
    for place in [0, 2, 40, full.len() / 2, full.len() - 1] {
        let mut damaged = full.clone();
        damaged[place] ^= 0xFF;
        inputs.extend([damaged, full[..place].to_vec()]);
    }
    inputs.push(full);
    let mut complete = 0;
    for policy in [ParsePolicy::Strict, ParsePolicy::Repair] {
        for (input, data) in inputs.iter().enumerate() {
            for max_decoded_len in [text.len() as u64, 100] {
                let limits = CosLimits {
                    policy,
                    max_decoded_len,
                    ..CosLimits::default()
                };
                let mut out = Vec::new();
                let parms = FilterParms::new(|_| None);
                let decoded = Filter::Flate.decode_ending(data, &parms, &limits, &mut out);
                let (len, end) = flate_len(data, &limits);
                let label = format!("{policy:?} {input} {max_decoded_len}");
                assert_eq!(format!("{end:?}"), format!("{decoded:?}"), "{label}");
                if policy == ParsePolicy::Repair || end.is_ok() {
                    assert_eq!(len, out.len() as u64, "{label}");
                }
                complete += usize::from(matches!(end, Ok(DataEnd::Complete)));
            }
        }
    }
    assert_eq!(
        complete, 3,
        "the raw data counts only with the repair policy"
    );
}

#[test]
fn the_length_of_flate_data_stops_at_a_deadline_and_a_cancel() {
    let data = zlib(&[b'a'; 1 << 20]);
    let cancelled = CancelToken::new();
    cancelled.cancel();
    for policy in [ParsePolicy::Strict, ParsePolicy::Repair] {
        let limits = CosLimits {
            policy,
            ..CosLimits::default()
        };
        let late = CosLimits {
            deadline: Instant::now().checked_sub(Duration::from_secs(1)),
            ..limits.clone()
        };
        assert!(late.deadline.is_some());
        let (len, end) = flate_len(&data, &late);
        assert!(
            matches!((len, &end), (0, Err(CosError::Timeout))),
            "{end:?}"
        );
        let stopped = CosLimits {
            cancel: Some(cancelled.clone()),
            ..limits
        };
        let (len, end) = flate_len(&data, &stopped);
        assert!(
            matches!((len, &end), (0, Err(CosError::Cancelled))),
            "{end:?}"
        );
    }
}

/// Only a check at the input can stop the data with no output. Only a check at
/// the output can stop the short data with much output.
#[test]
fn flate_data_stops_at_a_deadline_during_the_read() {
    const OUTPUT: usize = 48 << 20;
    let empty_blocks = [0, 0, 0, 0xFF, 0xFF].repeat(4_000_000);
    let end = [1, 0, 0, 0xFF, 0xFF, 0, 0, 0, 1];
    let empty = [&[0x78, 0x01], &empty_blocks[..], &end].concat();
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    std::io::copy(&mut std::io::repeat(0).take(OUTPUT as u64), &mut encoder).unwrap();
    let large = encoder.finish().unwrap();
    for (label, data, policy) in [
        ("empty", &empty, ParsePolicy::Strict),
        ("empty", &empty, ParsePolicy::Repair),
        ("large", &large, ParsePolicy::Repair),
    ] {
        let limits = || CosLimits {
            policy,
            max_decoded_len: OUTPUT as u64,
            deadline: Some(Instant::now() + Duration::from_millis(2)),
            ..CosLimits::default()
        };
        let mut out = Vec::new();
        let parms = FilterParms::new(|_| None);
        let end = Filter::Flate.decode_ending(data, &parms, &limits(), &mut out);
        for (len, end) in [flate_len(data, &limits()), (out.len() as u64, end)] {
            assert!(
                matches!(end, Err(CosError::Timeout)) && len < OUTPUT as u64,
                "{label} {policy:?}: {len} {end:?}"
            );
        }
    }
}

fn stored_blocks(len: usize) -> Vec<u8> {
    let mut data = vec![0x78, 0x01];
    for block in vec![b'a'; len].chunks(65535) {
        let size = block.len() as u16;
        data.push(0);
        data.extend_from_slice(&size.to_le_bytes());
        data.extend_from_slice(&(!size).to_le_bytes());
        data.extend_from_slice(block);
    }
    data
}

#[test]
fn flate_data_that_is_not_valid_after_some_output_is_malformed() {
    let mut data = stored_blocks(140_000);
    data.extend_from_slice(&[0x07, 0, 0, 0, 0]);
    let error = decode("/Filter /FlateDecode", &data, CosLimits::default()).unwrap_err();
    assert!(matches!(error, CosError::Malformed { .. }), "{error:?}");

    let full = zlib(b"checked data");
    let mut wrong_checksum = full.clone();
    let last = wrong_checksum.len() - 1;
    wrong_checksum[last] ^= 0xff;
    let error = decode(
        "/Filter /FlateDecode",
        &wrong_checksum,
        CosLimits::default(),
    )
    .unwrap_err();
    assert!(matches!(error, CosError::Malformed { .. }), "{error:?}");
}

#[test]
fn a_source_error_inside_stream_data_stops_each_decode() {
    let data = zlib_at(&vec![7u8; 400_000], Compression::none());
    for dict in ["/Filter /FlateDecode", ""] {
        let mut pdf = Pdf::with_catalog();
        pdf.stream(3, dict, &data);
        pdf.xref_table("/Root 1 0 R");
        let data_offset = position(&pdf.bytes, b"stream\n") + 7;
        let source = Failing {
            inner: SliceSource(pdf.bytes),
            at: data_offset + 200_000,
        };
        let doc = CosDoc::open(&source, no_repair()).unwrap();
        let stream = doc.get_object(ObjRef::new(3, 0)).unwrap();
        let error = doc.decode_stream(stream.as_stream().unwrap()).unwrap_err();
        assert!(matches!(error, CosError::Io(_)), "{dict:?} gave {error:?}");
    }
}

#[test]
fn predictor_data_that_ends_inside_a_row_is_malformed() {
    let png = "/Filter /FlateDecode /DecodeParms <</Predictor 12 /Columns 4>>";
    assert_eq!(
        decode(png, &zlib(&[0, 1, 2, 3, 4]), CosLimits::default()).unwrap(),
        [1, 2, 3, 4]
    );
    let tiff = "/Filter /FlateDecode /DecodeParms <</Predictor 2 /Colors 3 /Columns 2>>";
    let wide = "/Filter /FlateDecode /DecodeParms \
        <</Predictor 12 /Colors 32 /BitsPerComponent 16 /Columns 1048576>>";
    for (dict, data) in [
        (png, &[0u8, 1, 2, 3, 4, 0, 1][..]),
        (tiff, &[1, 2, 3, 4, 5, 6, 7, 8]),
        (wide, &[2, 0, 0]),
    ] {
        let error = decode(dict, &zlib(data), CosLimits::default()).unwrap_err();
        assert!(
            matches!(error, CosError::Malformed { .. }),
            "{dict} gave {error:?}"
        );
    }
}

#[test]
fn an_unsupported_filter_is_a_typed_error() {
    let error = decode(
        "/Filter [/FlateDecode /DCTDecode]",
        b"data",
        CosLimits::default(),
    )
    .unwrap_err();
    assert!(matches!(error, CosError::UnsupportedFilter(name) if name == Name::from("DCTDecode")));
}

#[test]
fn malformed_filter_data_is_a_malformed_error() {
    for (dict, data) in [
        ("/Filter /AHx", &b"4X>"[..]),
        ("/Filter /A85", b"a~>"),
        ("/Filter /A85", b"uuuuu~>"),
        ("/Filter /A85", b"9jqo^~"),
        ("/Filter /A85", b"9jqo^~x>"),
        ("/Filter /RL", &[2, b'a']),
        ("/Filter /RL", &[254]),
        ("/Filter /Fl", b"not zlib"),
    ] {
        let error = decode(dict, data, CosLimits::default()).unwrap_err();
        assert!(
            matches!(error, CosError::Malformed { .. }),
            "{dict} gave {error:?}"
        );
    }
}

#[test]
fn lzw_decodes_the_example_of_the_standard_with_and_without_early_change() {
    let example = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
    let decoded = decode("/Filter /LZWDecode", &example, no_repair()).unwrap();
    assert_eq!(decoded, b"-----A---B");
    let late = decode(
        "/Filter /LZW /DecodeParms <</EarlyChange 0>>",
        &example,
        no_repair(),
    )
    .unwrap();
    assert_eq!(late, b"-----A---B");
    let error = decode("/Filter /LZWDecode", &[0xFF, 0xFF], no_repair()).unwrap_err();
    assert!(matches!(error, CosError::Malformed { .. }), "{error:?}");
}

#[test]
fn only_the_repair_policy_reads_damaged_filter_data() {
    let none = FilterParms::new(|_| None);
    let row = |predictor, bits| {
        FilterParms::new(move |key| match key {
            "Predictor" => Some(predictor),
            "BitsPerComponent" => Some(bits),
            "Columns" => Some(2),
            _ => None,
        })
    };
    let flate = zlib(b"raw deflate data");
    let raw = &flate[2..flate.len() - 4];
    let plain = zlib(&[0, 3, 4, 2, 5]);
    let unknown = zlib(&[9, 3, 4]);
    let tiff = zlib(&[1, 2, 3]);
    let cases: [(Filter, FilterParms, &[u8], &[u8]); 8] = [
        (Filter::Flate, none, raw, b"raw deflate data"),
        (Filter::Flate, row(12, 8), &plain, &[3, 4, 8]),
        (Filter::Flate, row(12, 8), &unknown, &[3, 4]),
        (Filter::Flate, row(2, 8), &tiff, &[1, 3, 3]),
        (Filter::Ascii85, none, b"<~87cURDZ~>", b"Hello"),
        (Filter::Ascii85, none, b"87cURDZ~", b"Hello"),
        (Filter::RunLength, none, &[2, b'a', b'b'], b"ab"),
        (Filter::RunLength, none, &[0, b'a', 254], b"a"),
    ];
    for (filter, parms, data, expected) in cases {
        let run = |policy| {
            let limits = CosLimits {
                policy,
                ..CosLimits::default()
            };
            let mut out = Vec::new();
            filter.decode(data, &parms, &limits, &mut out)?;
            filter.undo_predictor(out, &parms, &limits)
        };
        let shown = data.escape_ascii();
        assert_eq!(run(ParsePolicy::Repair).unwrap(), expected, "{shown}");
        assert!(
            matches!(run(ParsePolicy::Strict), Err(CosError::Malformed { .. })),
            "{shown}"
        );
    }
}

#[test]
fn a_stream_of_a_document_reads_raw_deflate_data_only_with_the_repair_policy() {
    let flate = zlib(b"raw deflate data");
    let raw = &flate[2..flate.len() - 4];
    let hex: String = raw.iter().map(|byte| format!("{byte:02x}")).collect();
    for (dict, data) in [
        ("/Filter /FlateDecode", raw),
        ("/Filter [/AHx /Fl]", hex.as_bytes()),
    ] {
        let repair = CosLimits {
            policy: ParsePolicy::Repair,
            ..no_repair()
        };
        assert_eq!(decode(dict, data, repair).unwrap(), b"raw deflate data");
        let error = decode(dict, data, no_repair()).unwrap_err();
        assert!(matches!(error, CosError::Malformed { .. }), "{error:?}");
    }
}

#[test]
fn a_predictor_below_one_is_malformed_without_repair() {
    for predictor in [0, -1, i64::MIN] {
        let dict = format!("/Filter /FlateDecode /DecodeParms <</Predictor {predictor}>>");
        let error = decode(&dict, &zlib(b"data"), no_repair()).unwrap_err();
        assert!(matches!(error, CosError::Malformed { .. }), "{error:?}");
        let repair = CosLimits {
            policy: ParsePolicy::Repair,
            ..no_repair()
        };
        assert_eq!(decode(&dict, &zlib(b"data"), repair).unwrap(), b"data");
    }
}

#[test]
fn external_stages_receive_only_coded_bytes_and_leave_predictors_in_cos() {
    struct Decoder;
    impl weavon_cos::StreamStageDecoder for Decoder {
        fn brotli(&self, coded: &[u8], cap: usize) -> Result<Vec<u8>, CosError> {
            assert_eq!(coded, b"coded");
            assert!(cap <= 8);
            Ok(vec![1, 65, 1, 1, 2, 3, 4, 5])
        }
    }
    let chain = "/Filter [/AHx /BrotliDecode] /DecodeParms [null <</Predictor 15 /Columns 3>>]";
    let read = |cap| {
        decode(
            chain,
            b"636f646564>",
            CosLimits {
                max_decoded_len: cap,
                ..no_repair()
            },
        )
    };
    assert!(matches!(read(8), Err(CosError::UnsupportedFilter(_))));
    weavon_cos::with_stream_decoder(std::rc::Rc::new(Decoder), || {
        assert_eq!(read(8).unwrap(), b"ABCDFH");
        assert!(matches!(read(7), Err(CosError::Limit(Limit::DecodedLen))));
    });
    assert!(matches!(read(8), Err(CosError::UnsupportedFilter(_))));
}
