//! Validates additional package parts.
use crate::common::{package, sample};
use weavon_scene_docx::Part;

#[test]
fn invalid_parts_cannot_change_the_archive() {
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
