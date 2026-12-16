use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosError, CosLimits, Limit, Name, ObjRef};

use crate::common::{Pdf, no_repair, zlib};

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
        ("/Filter /Fl", b"not zlib"),
    ] {
        let error = decode(dict, data, CosLimits::default()).unwrap_err();
        assert!(
            matches!(error, CosError::Malformed { .. }),
            "{dict} gave {error:?}"
        );
    }
}
