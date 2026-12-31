//! Read the ZIP records independently of the writer.

use crate::common::{package, sample};
use weavon_scene_docx::{Package, Part};

fn u16_at(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap()))
}

fn u32_at(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

#[test]
fn central_directory_points_to_each_file_and_its_checksum() {
    let mut doc = package(&sample());
    doc.add_root_part(
        Part {
            name: "custom/data.bin".into(),
            content_type: "application/octet-stream".into(),
            bytes: b"123456789".to_vec(),
        },
        "custom",
    )
    .unwrap();
    let bytes = doc.to_docx().unwrap();
    assert_eq!(bytes, doc.to_docx().unwrap());
    let end = bytes.len() - 22;
    assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
    let files = doc.files();
    assert_eq!(u16_at(&bytes, end + 8), files.len());
    assert_eq!(u16_at(&bytes, end + 10), files.len());
    let mut central = u32_at(&bytes, end + 16);
    let mut local = 0;
    assert_eq!(central + u32_at(&bytes, end + 12), end);
    for (name, data) in files {
        assert_eq!(&bytes[central..central + 4], b"PK\x01\x02");
        assert_eq!(u32_at(&bytes, central + 42), local);
        assert_eq!(&bytes[local..local + 4], b"PK\x03\x04");
        assert_eq!(
            &bytes[local + 4..local + 30],
            &bytes[central + 6..central + 32]
        );
        assert_eq!(u16_at(&bytes, local + 8), 0);
        assert_eq!(u32_at(&bytes, local + 10), 0x0021_0000);
        if name == "custom/data.bin" {
            assert_eq!(u32_at(&bytes, local + 14), 0xcbf4_3926);
        }
        assert_eq!(u32_at(&bytes, local + 18), data.len());
        assert_eq!(u32_at(&bytes, local + 22), data.len());
        assert_eq!(u16_at(&bytes, local + 26), name.len());
        assert_eq!(&bytes[local + 30..local + 30 + name.len()], name.as_bytes());
        assert_eq!(
            &bytes[central + 46..central + 46 + name.len()],
            name.as_bytes()
        );
        central += 46 + name.len();
        local += 30 + name.len();
        assert_eq!(&bytes[local..local + data.len()], data);
        local += data.len();
    }
    assert_eq!(local, u32_at(&bytes, end + 16));
    assert_eq!(central, end);
}

#[test]
fn invalid_parts_cannot_change_the_archive() {
    assert!(Package::default().to_docx().is_err());
    let mut doc = package(&sample());
    let before = doc.files();
    for name in [
        "",
        "word/DOCUMENT.xml",
        "[Content_Types].xml",
        "_rels/.rels",
        "a/../b.xml",
        "a//b.xml",
        "/root",
        "a\0b",
        "a\\b",
        "x?y",
        "x#y",
        "docProps/bad.xml",
    ] {
        let part = Part {
            name: name.into(),
            content_type: "application/xml".into(),
            bytes: if name == "docProps/bad.xml" {
                b"<broken>".to_vec()
            } else {
                b"<valid/>".to_vec()
            },
        };
        assert!(doc.add_root_part(part, "custom").is_err(), "{name}");
    }
    assert_eq!(doc.files(), before);
}

#[test]
fn custom_image_metadata_cannot_change_a_document_image_type() {
    let mut doc = package(&sample());
    let image = Part {
        name: "thumb.png".into(),
        content_type: "image/jpeg".into(),
        bytes: b"\xff\xd8\xff".to_vec(),
    };
    doc.add_root_part(image, "thumbnail").unwrap();
    let files = doc.files();
    let manifest = String::from_utf8_lossy(&files[0].1);
    assert!(manifest.contains(r#"Extension="png" ContentType="image/png""#));
    assert!(manifest.contains(r#"PartName="/thumb.png" ContentType="image/jpeg""#));
}
