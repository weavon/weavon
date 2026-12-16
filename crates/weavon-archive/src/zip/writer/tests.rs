use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use super::{ArchiveWriter, deflate_into};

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
        deflate_into(&mut data, &bytes, &mut || {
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
