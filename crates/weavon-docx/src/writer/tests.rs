use weavon_ast::Pandoc;
use weavon_core::{BinaryWriter, Context, WriterOptions};

fn document_xml(bytes: &[u8], part: &str) -> String {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read(part).unwrap().unwrap()).unwrap()
}

fn on_two_mib_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

fn write_blocks(blocks: Vec<weavon_ast::Block>) -> String {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .unwrap();
    document_xml(&bytes, "word/document.xml")
}

/// Returns the paragraphs that are open at byte `at` of `xml`.
fn open_paragraphs(xml: &str, at: usize) -> usize {
    let before = &xml[..at];
    before.matches("<w:p>").count() - before.matches("</w:p>").count()
}

/// Writes an empty document with `reference` as the reference document and
/// returns its settings part.
fn settings_with_reference(reference: Vec<u8>) -> String {
    let host = weavon_core::PureHost {
        files: std::collections::BTreeMap::from([("ref.docx".into(), reference)]),
        ..weavon_core::PureHost::default()
    };
    let mut options = WriterOptions::default();
    options.reference_doc = Some("ref.docx".into());
    let bytes = super::DocxWriter
        .write(
            &Pandoc::default(),
            &options,
            &mut Context::new(Box::new(host)),
        )
        .unwrap();
    document_xml(&bytes, "word/settings.xml")
}

/// Returns `archive` with the entry `name` replaced by `xml`.
pub(super) fn replace_entry(archive: &[u8], name: &str, xml: &str) -> Vec<u8> {
    use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

    let mut source = Archive::open(archive, ArchiveLimits::default()).unwrap();
    let mut output = ArchiveWriter::new();
    let names: Vec<String> = source
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for entry in names {
        let bytes = if entry == name {
            xml.as_bytes().to_vec()
        } else {
            source.read(&entry).unwrap().unwrap()
        };
        output.write_deflated(&entry, &bytes).unwrap();
    }
    output.finish().unwrap()
}

/// The largest extent that ECMA-376 permits (`ST_PositiveCoordinate`).
const MAX_EMU: i64 = 27_273_042_316_900;

/// The `cx` and `cy` values of an image.
type Extent = (i64, i64);

/// An image, its attributes and its extent.
type SizeCase<'a> = (&'a str, &'a [(&'a str, &'a str)], Extent);

/// Returns the header of a PNG file: `IHDR`, an optional `pHYs` chunk in
/// dots per meter, `IDAT` and `IEND`. The writer reads only the header.
fn png(width: u32, height: u32, density: Option<(u32, u32)>) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, name: &[u8], data: &[u8]) {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    if let Some((x, y)) = density {
        let mut data = Vec::new();
        data.extend_from_slice(&x.to_be_bytes());
        data.extend_from_slice(&y.to_be_bytes());
        data.push(1);
        chunk(&mut out, b"pHYs", &data);
    }
    chunk(&mut out, b"IDAT", &[]);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Returns the header of a JPEG file with a JFIF segment (`unit` 1 is dots
/// per inch, 2 is dots per centimeter) and a frame header.
fn jpeg(width: u16, height: u16, unit: u8, density: u16) -> Vec<u8> {
    let mut out = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01".to_vec();
    out.push(unit);
    out.extend_from_slice(&density.to_be_bytes());
    out.extend_from_slice(&density.to_be_bytes());
    out.extend_from_slice(b"\x00\x00\xff\xc0\x00\x11\x08");
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(b"\x03\x01\x11\x00\x02\x11\x01\x03\x11\x01\xff\xd9");
    out
}

/// The images of the size tests. The pixel sizes and resolutions are those
/// of the files that gave the <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> measurements.
fn size_test_images() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        // 3779 dots per meter: Pandoc reads 96 dpi.
        ("odd.png", png(333, 77, Some((3779, 3779)))),
        // 2834 dots per meter: Pandoc reads 72 dpi.
        ("big.png", png(4000, 3000, Some((2834, 2834)))),
        ("aniso.png", png(300, 200, Some((2834, 5669)))),
        ("plain.png", png(300, 200, None)),
        // 119 dots per meter: Pandoc reads 3 dpi.
        ("small.png", png(11, 13, Some((119, 119)))),
        // 59 dots per centimeter: Pandoc reads 149 dpi.
        ("cm.jpg", jpeg(300, 200, 2, 59)),
    ]
}

fn sized_image(url: &str, attributes: &[(&str, &str)]) -> weavon_ast::Inline {
    use weavon_ast::{Attr, Inline, Target};

    let attributes = attributes
        .iter()
        .map(|(key, value)| ((*key).into(), (*value).into()))
        .collect();
    Inline::image(
        Attr::new("", vec![], attributes),
        vec![],
        Target::new(url, ""),
    )
}

/// Writes `blocks` with the size test images in the given mode and returns
/// `word/document.xml`.
fn sized_document(
    blocks: Vec<weavon_ast::Block>,
    options: &WriterOptions,
    mode: weavon_core::CompatMode,
    reference: Option<Vec<u8>>,
) -> String {
    let mut files: std::collections::BTreeMap<_, _> = size_test_images()
        .into_iter()
        .map(|(name, bytes)| (name.into(), bytes))
        .collect();
    let mut options = options.clone();
    if let Some(reference) = reference {
        files.insert("ref.docx".into(), reference);
        options.reference_doc = Some("ref.docx".into());
    }
    let host = weavon_core::PureHost {
        files: files.clone(),
        ..weavon_core::PureHost::default()
    };
    let mut context = Context::new(Box::new(host));
    context.set_compat_mode(mode);
    context.state.resource_path = vec![".".into()];
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let saved: Vec<_> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    crate::oracle_dump::writer_input(&doc, &options, &mut context, &saved);
    let bytes = super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap();
    document_xml(&bytes, "word/document.xml")
}

/// Returns the values of the attribute `name` of each element `tag`.
fn attribute_values(xml: &str, tag: &str, name: &str) -> Vec<String> {
    let open = format!("<{tag} ");
    let key = format!(" {name}=\"");
    xml.match_indices(&open)
        .map(|(start, _)| {
            let element = &xml[start..start + xml[start..].find('>').unwrap()];
            let value = &element[element.find(&key).unwrap() + key.len()..];
            value[..value.find('"').unwrap()].to_owned()
        })
        .collect()
}

fn extents(xml: &str) -> Vec<(i64, i64)> {
    let cx = attribute_values(xml, "wp:extent", "cx");
    let cy = attribute_values(xml, "wp:extent", "cy");
    cx.iter()
        .zip(&cy)
        .map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()))
        .collect()
}

fn grid(xml: &str) -> Vec<i64> {
    attribute_values(xml, "w:gridCol", "w:w")
        .iter()
        .map(|value| value.parse().unwrap())
        .collect()
}

mod document;
mod images;
mod links;
mod scripts;

#[test]
fn a_body_text_in_parts_is_the_same_literal_and_stops_on_a_cancel() {
    use super::metadata::{MIN_BODY_PART_BYTES, literal_with_deadline};
    use weavon_core::{CancelToken, Error};
    use weavon_layout::literal;

    let line = format!("<w:p>{}\u{e9}</w:p>\n", "x".repeat(90));
    let long = line.repeat(3 * MIN_BODY_PART_BYTES / line.len());
    let token = CancelToken::new();
    let mut context = Context::pure();
    context.set_cancel_token(Some(token.clone()));
    for xml in ["", "<w:p />", "\n\n", &long, long.trim_end()] {
        let text = literal_with_deadline(xml, &context).unwrap();
        assert_eq!(text.render(None), literal(xml).render(None));
    }

    token.cancel();
    let stopped = literal_with_deadline(&long, &context).map_err(|error| *error.0);
    assert!(matches!(stopped, Err(Error::Cancelled)));
}
