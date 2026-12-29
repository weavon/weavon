//! A reader gets less I/O than it would need for one copy of the archive.

#![cfg(feature = "format-office")]

use weavon::byte_source::{BoundedByteSource, SliceSource};
use weavon::{CompatMode, Context, Reader, ReaderOptions};
use weavon_archive::zip::ArchiveWriter;

#[test]
fn office_readers_skip_unreferenced_parts() -> Result<(), Box<dyn std::error::Error>> {
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    for (format, main, filler) in [
        ("xlsx", "xl/workbook.xml", 0),
        ("docx", "word/document.xml", 0),
        ("xlsx", "xl/workbook.xml", 1 << 20),
        ("docx", "word/document.xml", 1 << 20),
    ] {
        let mut zip = ArchiveWriter::new();
        zip.write_stored("unused.bin", &vec![0; filler])?;
        zip.write_deflated("_rels/.rels", format!(r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{R}/officeDocument" Target="{main}"/></Relationships>"#).as_bytes())?;
        if format == "docx" {
            zip.write_deflated(main, br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#)?;
        } else {
            zip.write_deflated(main, format!(r#"<workbook xmlns="{SHEET}" xmlns:r="{R}"><sheets><sheet name="Test" r:id="r1"/></sheets></workbook>"#).as_bytes())?;
            zip.write_deflated("xl/_rels/workbook.xml.rels", format!(r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{R}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#).as_bytes())?;
            zip.write_deflated("xl/worksheets/sheet1.xml", format!(r#"<worksheet xmlns="{SHEET}"><sheetData><row r="1"><c r="A1"><v>42</v></c></row></sheetData></worksheet>"#).as_bytes())?;
        }
        let bytes = zip.finish()?;
        let Some(Reader::Binary(reader)) =
            weavon::formats::reader_with_mode(format, CompatMode::Native)
        else {
            return Err(format!("no {format} reader").into());
        };
        let mut context = Context::pure();
        context.set_compat_mode(CompatMode::Native);
        let options = ReaderOptions::default();
        let expected = reader.read(&bytes, &options, &mut context)?;
        assert!(!expected.blocks.is_empty());
        let source = BoundedByteSource::new(OffsetOnly(&bytes), 192 << 10);
        let actual = reader.read_source(&source, &options, &mut context)?;
        assert_eq!(actual, expected);
        assert!(context.office_shadow().is_none());
        if format == "docx" {
            context.set_preserve_office_shadow(true);
            assert_eq!(
                reader.read_source(&SliceSource(&bytes), &options, &mut context)?,
                expected
            );
            assert!(context.office_shadow().is_some());
            context.limits.max_archive_size = bytes.len() as u64;
            assert!(
                reader
                    .read_source(&SliceSource(&bytes), &options, &mut context)
                    .is_err()
            );
            context.limits.max_archive_size -= 1;
            let untouched = BoundedByteSource::new(SliceSource(&bytes), 0);
            let error = reader
                .read_source(&untouched, &options, &mut context)
                .unwrap_err();
            assert!(error.to_string().contains("shadow"), "{error}");
        }
    }
    Ok(())
}

struct OffsetOnly<'a>(&'a [u8]);

impl weavon::byte_source::ByteSource for OffsetOnly<'_> {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, dst: &mut [u8]) -> std::io::Result<usize> {
        if dst.len() >= self.0.len() {
            return Err(std::io::Error::other("whole input requested"));
        }
        weavon::byte_source::SliceSource(self.0).read_at(offset, dst)
    }
}
