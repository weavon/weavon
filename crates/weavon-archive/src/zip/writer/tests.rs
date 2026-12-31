use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use super::{ArchiveWriter, Deflater};

/// Large enough that a split of the input changes the deflated bytes.
const LARGE: usize = 5 << 19;

fn xml(len: usize) -> Vec<u8> {
    (0..)
        .flat_map(|index| format!("<w:p><w:t>{index}</w:t></w:p>").into_bytes())
        .take(len)
        .collect()
}

fn deflated_in_one_write(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn a_checked_write_keeps_the_deflated_bytes() {
    for len in [0, 1, 300 << 10, LARGE] {
        let bytes = xml(len);
        let mut checks = 0;
        let mut data = Vec::new();
        Deflater::new()
            .append(&mut data, &bytes, &mut || {
                checks += 1;
                false
            })
            .unwrap();
        assert_eq!(data, deflated_in_one_write(&bytes), "{len} bytes");
        assert!(checks >= 1, "{len} bytes");

        let mut plain = ArchiveWriter::new();
        plain.write_deflated("word/document.xml", &bytes).unwrap();
        let mut checked = ArchiveWriter::new();
        let written =
            checked.write_deflated_checked("word/document.xml", &bytes, None, || Ok::<(), ()>(()));
        assert_eq!(written, Ok(Ok(())));
        assert_eq!(checked.finish(), plain.finish(), "{len} bytes");
    }
}

#[test]
fn a_failed_check_stops_the_write_and_drops_the_entry() {
    let mut writer = ArchiveWriter::new();
    writer.write_deflated("a.xml", b"<a/>").unwrap();
    let mut checks = 0;
    let written = writer.write_deflated_checked("word/document.xml", &xml(LARGE), None, || {
        checks += 1;
        if checks == 2 {
            Err("cancelled")
        } else {
            Ok(())
        }
    });
    assert_eq!(written, Err("cancelled"));
    assert_eq!(checks, 2);
    writer
        .write_deflated("word/document.xml", b"<w:document/>")
        .unwrap();

    let mut expected = ArchiveWriter::new();
    expected.write_deflated("a.xml", b"<a/>").unwrap();
    expected
        .write_deflated("word/document.xml", b"<w:document/>")
        .unwrap();
    assert_eq!(writer.finish(), expected.finish());
}

#[test]
fn each_entry_has_the_bytes_that_it_has_alone_in_an_archive() {
    const CENTRAL_AND_END: usize = 46 + "000".len() + 22;
    let small = xml(300);
    let noise: Vec<u8> = (0..40_000_u32)
        .map(|index| (index.wrapping_mul(0x9E37_79B1) >> 24) as u8)
        .collect();
    let mut other = small.clone();
    other[299] ^= 1;
    let mut inputs = vec![small.clone(), xml(LARGE), noise, small, other, Vec::new()];
    inputs.extend((0..40).map(|len| xml(1000 + len)));
    inputs.extend_from_within(..);

    let mut shared = ArchiveWriter::new();
    let mut expected = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        let stopped = shared.write_deflated_checked("stopped", input, None, || Err(()));
        assert_eq!(stopped, Err(()));
        let name = format!("{index:03}");
        shared.write_deflated(&name, input).unwrap();
        let mut alone = ArchiveWriter::new();
        alone.write_deflated(&name, input).unwrap();
        let alone = alone.finish().unwrap();
        expected.extend_from_slice(&alone[..alone.len() - CENTRAL_AND_END]);
    }
    assert!(shared.finish().unwrap().starts_with(&expected));
}

#[test]
fn central_headers_keep_external_attributes_sizes_and_offsets() {
    use super::super::directory::parse_central_entry;
    use super::super::{Fields, le_u32};
    use super::{DEFLATED, FLAG_UTF8, Record, SENTINEL32};

    for external_attr in [0, 0o100755 << 16, u32::MAX] {
        for (zip64_sizes, offset) in [(false, 17), (true, SENTINEL32)] {
            let record = Record {
                method: DEFLATED,
                flags: FLAG_UTF8,
                time: 0,
                date: 0,
                crc: 0,
                compressed: 7,
                uncompressed: 11,
                offset,
                external_attr,
                zip64_sizes,
            };
            let mut header = Vec::new();
            record.central_header(b"a", 1, &mut header);
            let mut fields = Fields { rest: &header };
            let entry = parse_central_entry(&mut fields, 0).unwrap();
            assert!(fields.rest.is_empty());
            assert_eq!(le_u32(entry.central_header, 38), Some(external_attr));
            assert_eq!(entry.compressed, record.compressed);
            assert_eq!(entry.uncompressed, record.uncompressed);
            assert_eq!(entry.header_start, offset);
        }
    }
}
