use weavon_cos::{CosErrorKind, CosValue};

use crate::fixture::{Pdf, id, open, png_encode, zlib};

fn decode(dict: &str, data: &[u8]) -> Result<Vec<u8>, CosErrorKind> {
    let mut pdf = Pdf::new();
    pdf.stream(1, dict, data);
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    let mut document = open(&pdf.bytes);
    let CosValue::Stream(stream) = document.get_object(id(1)).unwrap() else {
        panic!("not a stream");
    };
    document
        .decode_stream(&stream)
        .map_err(|error| error.kind())
}

fn ascii85_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in data.chunks(4) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        let mut value = u32::from_be_bytes(word);
        if chunk.len() == 4 && value == 0 {
            out.push(b'z');
            continue;
        }
        let mut digits = [0u8; 5];
        for digit in digits.iter_mut().rev() {
            *digit = (value % 85) as u8 + b'!';
            value /= 85;
        }
        out.extend_from_slice(&digits[..chunk.len() + 1]);
    }
    out.extend_from_slice(b"~>");
    out
}

#[test]
fn ascii_hex_decodes_with_white_space_and_an_odd_last_digit() {
    assert_eq!(
        decode("/Filter /ASCIIHexDecode", b"48 65\n6c6C 6f7>"),
        Ok(b"Hellop".to_vec())
    );
    assert_eq!(decode("/Filter /AHx", b"4X>"), Err(CosErrorKind::Malformed));
}

#[test]
fn ascii85_decodes_whole_groups_zero_groups_and_a_last_partial_group() {
    assert_eq!(
        decode("/Filter /ASCII85Decode", b"9jqo^~>"),
        Ok(b"Man ".to_vec())
    );
    let data = b"\0\0\0\0Weavon reads PDF.";
    let encoded = ascii85_encode(data);
    assert!(encoded.starts_with(b"z"));
    assert_eq!(decode("/Filter /A85", &encoded), Ok(data.to_vec()));
    assert_eq!(decode("/Filter /A85", b"<~9jqo^~>"), Ok(b"Man ".to_vec()));
    assert_eq!(decode("/Filter /A85", b"9~>"), Err(CosErrorKind::Malformed));
}

#[test]
fn run_length_decodes_literal_and_repeated_runs() {
    assert_eq!(
        decode(
            "/Filter /RunLengthDecode",
            &[2, b'a', b'b', b'c', 253, b'x', 0, b'!', 128, b'z']
        ),
        Ok(b"abcxxxx!".to_vec())
    );
    assert_eq!(
        decode("/Filter /RL", &[5, b'a']),
        Err(CosErrorKind::Malformed)
    );
}

#[test]
fn lzw_decodes_the_example_of_iso_32000() {
    let encoded = [0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01];
    assert_eq!(
        decode("/Filter /LZWDecode", &encoded),
        Ok(b"-----A---B".to_vec())
    );
}

#[test]
fn flate_without_a_zlib_header_still_decodes() {
    let data = b"raw deflate data, raw deflate data";
    let zlib = zlib(data);
    let raw = &zlib[2..zlib.len() - 4];
    assert_eq!(decode("/Filter /FlateDecode", raw), Ok(data.to_vec()));
    assert_eq!(
        decode("/Filter /FlateDecode", b"\x00\x01\x02"),
        Err(CosErrorKind::Malformed)
    );
}

#[test]
fn each_png_row_filter_reverses() {
    let data: Vec<u8> = (0..60u8)
        .map(|value| value.wrapping_mul(37) ^ 0x5A)
        .collect();
    for kind in [0u8, 1, 2, 3, 4] {
        let encoded = match kind {
            3 => average_encode(&data, 6),
            kind => png_encode(&data, 6, kind),
        };
        let dict = "/Filter /FlateDecode /DecodeParms << /Predictor 15 /Columns 6 >>";
        assert_eq!(
            decode(dict, &zlib(&encoded)),
            Ok(data.clone()),
            "row filter {kind}"
        );
    }
}

fn average_encode(data: &[u8], columns: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut previous = vec![0u8; columns];
    for row in data.chunks(columns) {
        out.push(3);
        for (index, &byte) in row.iter().enumerate() {
            let left = if index > 0 { row[index - 1] } else { 0 };
            let average = ((u16::from(left) + u16::from(previous[index])) / 2) as u8;
            out.push(byte.wrapping_sub(average));
        }
        previous.copy_from_slice(row);
    }
    out
}

#[test]
fn tiff_predictor_2_reverses_for_8_16_and_4_bit_components() {
    let dict = "/Filter /FlateDecode /DecodeParms << /Predictor 2 /Colors 3 /Columns 2 >>";
    assert_eq!(
        decode(dict, &zlib(&[10, 20, 30, 5, 5, 5])),
        Ok(vec![10, 20, 30, 15, 25, 35])
    );
    let dict =
        "/Filter /FlateDecode /DecodeParms << /Predictor 2 /BitsPerComponent 16 /Columns 2 >>";
    assert_eq!(
        decode(dict, &zlib(&[0x01, 0x00, 0x00, 0x02])),
        Ok(vec![0x01, 0x00, 0x01, 0x02])
    );
    let dict =
        "/Filter /FlateDecode /DecodeParms << /Predictor 2 /BitsPerComponent 4 /Columns 4 >>";
    assert_eq!(decode(dict, &zlib(&[0x12, 0x34])), Ok(vec![0x13, 0x6A]));
}

#[test]
fn predictor_parameters_out_of_range_are_malformed() {
    let dict = "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Colors 0 >>";
    assert_eq!(decode(dict, &zlib(b"data")), Err(CosErrorKind::Malformed));
    let dict = "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 2 >>";
    assert_eq!(
        decode(dict, &zlib(&[9, 1, 2])),
        Err(CosErrorKind::Malformed)
    );
}
