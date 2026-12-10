use weavon_archive::zip::{Archive, ArchiveLimits};
use weavon_ast::{Attr, Block, Inline, Pandoc, Target};
use weavon_core::{BinaryWriter, CompatMode, Context, MediaItem, WriterOptions};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x04\0\0\0\x02\x08\x02\0\0\0";

/// A placeable WMF header: 1440 by 720 units at 1440 units for each inch.
fn wmf() -> Vec<u8> {
    let mut bytes = vec![0xD7, 0xCD, 0xC6, 0x9A, 0, 0];
    for value in [0i16, 0, 1440, 720] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(1440u16.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend([1, 0, 9, 0, 0, 3]);
    bytes
}

/// An EMF header with a frame of 2540 by 1270 hundredths of a millimetre.
fn emf() -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in [1u32, 88] {
        bytes.extend(value.to_le_bytes());
    }
    for value in [0i32, 0, 96, 48, 0, 0, 2540, 1270] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(b" EMF");
    bytes.resize(88, 0);
    bytes
}

/// Writes one image from the media bag, with the type from its extension as
/// the compat reader stores it, and returns each media part with its content
/// type, and the first extent.
fn media_parts(name: &str, bytes: &[u8], mode: CompatMode) -> (Vec<(String, String)>, String) {
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![],
            Target::new(name, ""),
        )])],
        ..Pandoc::default()
    };
    let mut context = Context::pure().with_compat(mode);
    context.media.insert(
        name,
        MediaItem {
            mime_type: weavon_archive::mime::by_path(name)
                .unwrap_or(weavon_archive::media::OCTET_STREAM)
                .into(),
            contents: bytes.to_vec(),
        },
    );
    let out = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let mut archive = Archive::open(&out, ArchiveLimits::default()).unwrap();
    let mut read = |part: &str| String::from_utf8(archive.read(part).unwrap().unwrap()).unwrap();
    let types = read("[Content_Types].xml");
    let document = read("word/document.xml");
    let parts = types
        .split("<Override PartName=\"/word/media/")
        .skip(1)
        .map(|rest| {
            let (part, rest) = rest.split_once('"').unwrap();
            let mime = rest.split('"').nth(1).unwrap();
            (part.to_owned(), mime.to_owned())
        })
        .collect();
    let extent = document
        .split("<wp:extent ")
        .nth(1)
        .and_then(|rest| rest.split(" />").next())
        .unwrap_or_default()
        .to_owned();
    (parts, extent)
}

fn suffix_and_type(parts: &[(String, String)]) -> Vec<(&str, &str)> {
    parts
        .iter()
        .map(|(part, mime)| {
            (
                part.rsplit_once('.').map_or("", |(_, ext)| ext),
                mime.as_str(),
            )
        })
        .collect()
}

#[test]
fn native_mode_finds_the_image_type_from_the_bytes() {
    let cases: [(&str, Vec<u8>, &str, &str); 6] = [
        ("media/image1.bin", PNG.to_vec(), "png", "image/png"),
        ("media/image1.jpg", PNG.to_vec(), "png", "image/png"),
        ("media/image1", PNG.to_vec(), "png", "image/png"),
        ("media/image1.bin", wmf(), "wmf", "image/x-wmf"),
        ("media/image1.bin", emf(), "emf", "image/x-emf"),
        ("media/image1.png", emf(), "emf", "image/x-emf"),
    ];
    for (name, bytes, suffix, mime) in cases {
        let (parts, _) = media_parts(name, &bytes, CompatMode::Native);
        assert_eq!(suffix_and_type(&parts), [(suffix, mime)], "{name} {suffix}");
    }
}

#[test]
fn native_mode_sizes_a_metafile_from_its_header() {
    for bytes in [wmf(), emf()] {
        let (_, extent) = media_parts("media/image1.bin", &bytes, CompatMode::Native);
        assert_eq!(extent, r#"cx="914400" cy="457200""#);
    }
}

#[test]
fn native_mode_drops_bytes_that_are_not_an_image() {
    let (parts, _) = media_parts("media/notes.bin", b"plain text", CompatMode::Native);
    assert!(parts.is_empty(), "{parts:?}");
}

#[test]
fn compat_mode_finds_the_type_from_the_extension_as_pandoc_does() {
    let cases: [(&str, Vec<u8>, &str, &str); 6] = [
        (
            "media/image1.bin",
            PNG.to_vec(),
            "so",
            "application/octet-stream",
        ),
        ("media/image1.jpg", PNG.to_vec(), "jpg", "image/jpeg"),
        (
            "media/image1",
            PNG.to_vec(),
            "so",
            "application/octet-stream",
        ),
        ("media/image1.bin", wmf(), "so", "application/octet-stream"),
        ("media/image1.xyz", PNG.to_vec(), "xyz", "chemical/x-xyz"),
        ("media/image1.png", PNG.to_vec(), "png", "image/png"),
    ];
    for (name, bytes, suffix, mime) in cases {
        let (parts, _) = media_parts(name, &bytes, CompatMode::Pandoc3_14);
        assert_eq!(suffix_and_type(&parts), [(suffix, mime)], "{name}");
    }
}

#[test]
fn media_parts_follow_the_order_of_their_sources() {
    let sources = ["media/a.png", "media/c.png", "media/b.png"];
    let doc = Pandoc {
        blocks: vec![Block::Para(
            sources
                .iter()
                .map(|source| Inline::image(Attr::default(), vec![], Target::new(*source, "")))
                .collect(),
        )],
        ..Pandoc::default()
    };
    let mut context = Context::pure();
    for source in sources {
        context.media.insert(
            source,
            MediaItem {
                mime_type: "image/png".into(),
                contents: PNG.to_vec(),
            },
        );
    }
    let out = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let mut archive = Archive::open(&out, ArchiveLimits::default()).unwrap();
    let document = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    let embedded: Vec<&str> = document
        .split("r:embed=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let [a, c, b] = embedded.as_slice() else {
        panic!("{embedded:?}");
    };
    let parts: Vec<String> = archive
        .entry_names()
        .into_iter()
        .filter_map(|name| {
            name.strip_prefix("word/media/")?
                .split('.')
                .next()
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(parts, [*a, *b, *c], "{embedded:?}");
}
