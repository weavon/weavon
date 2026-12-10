//! Compat mode names each media file from the type of its source extension,
//! as <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> does.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed command or temp file operation stops the test"
)]

use std::fs;
use std::process::{Command, Stdio};

use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x04\0\0\0\x02\x08\x02\0\0\0";

fn docx(image: &str) -> Vec<u8> {
    let document = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body><w:p><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="P"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="1" name="P"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId9"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#,
    );
    let mut zip = ArchiveWriter::new();
    let parts = [
        ("[Content_Types].xml", r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="bin" ContentType="image/x-wmf"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned()),
        ("_rels/.rels", r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned()),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", format!(r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/{image}"/></Relationships>"#)),
    ];
    for (name, text) in parts {
        zip.write_deflated(name, text.as_bytes()).unwrap();
    }
    zip.write_stored(&format!("word/media/{image}"), PNG)
        .unwrap();
    zip.finish().unwrap()
}

/// Converts a DOCX file with one image in compat mode and returns the names
/// of the files under `folder` in the output package.
fn media(label: &str, image: &str, output: &str, folder: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!(
        "weavon-compat-media-{label}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("in.docx"), docx(image)).unwrap();
    let out = Command::new(WEAVON)
        .args(["--compat=pandoc-3.14", "in.docx", "-o", output])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = fs::read(dir.join(output)).unwrap();
    let _ = fs::remove_dir_all(&dir);
    let archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    archive
        .entry_names()
        .into_iter()
        .filter_map(|name| name.strip_prefix(folder).map(str::to_owned))
        .collect()
}

#[test]
fn compat_media_files_take_the_extension_of_their_type() {
    for (image, docx, epub, odt) in [
        ("image.bin", "rId9.so", "file0.so", "0.so"),
        ("image", "rId9.so", "file0.so", "0.so"),
        ("image.jpg", "rId9.jpg", "file0.jpg", "0.jpg"),
        ("image.png", "rId9.png", "file0.png", "0.png"),
    ] {
        assert_eq!(
            media("docx", image, "out.docx", "word/media/"),
            [docx],
            "{image}"
        );
        assert_eq!(
            media("epub", image, "out.epub", "EPUB/media/"),
            [epub],
            "{image}"
        );
        assert_eq!(
            media("odt", image, "out.odt", "Pictures/"),
            [odt],
            "{image}"
        );
    }
}
