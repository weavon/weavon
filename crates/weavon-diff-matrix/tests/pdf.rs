use weavon_base::deflate::{Encoding, encode_zlib};
use weavon_diff_matrix::*;

fn read(data: &[u8]) -> Result<Metadata> {
    extract(
        Format::Pdf,
        data,
        None,
        &mut Fuel::new(32 << 20, 32 << 20, 64),
    )
}

const XMP: &str =
    r#"<m xmlns:d="http://ns.adobe.com/xap/1.0/" d:ModifyDate="2024-06-01T08:00:00Z"/>"#;

#[test]
fn catalog_only_and_xref_stream() -> Result<()> {
    let pdf = format!(
        "%PDF-1.7\n1 0 obj <</Type /Catalog /Names <</Metadata 3 0 R>> /Metadata 2 0 R>> endobj\n2 0 obj <</Type/Metadata/Subtype/XML>>stream\n{XMP}\nendstream\nendobj\n3 0 obj <</Type/Metadata/Subtype/XML>>stream\n<bad\nendstream\nendobj\n4 0 obj <</Type/XRef/Root 1 0 R /Length 0>> stream\n\nendstream\nendobj"
    );
    assert_eq!(
        read(pdf.as_bytes())?.reliable(),
        Some(Utc::parse("2024-06-01T08:00:00Z")?)
    );
    for removed in ["/Root 1 0 R", "/Subtype/XML", "/Type/Metadata"] {
        assert_eq!(read(pdf.replace(removed, "").as_bytes())?.modified, None);
    }
    Ok(())
}

#[test]
fn generation_and_one_step_references_only() -> Result<()> {
    let pdf = b"%PDF-1.7\n1 0 obj <</ModDate (D:2000)>> endobj\n1 1 obj <</ModDate 2 0 R /CreationDate 3 0 R>> endobj\n2 0 obj 3 0 R endobj\n3 0 obj (D:2024\\\r\n0601080000Z) endobj\ntrailer <</Info 1 1 R>>";
    let m = read(pdf)?;
    assert!(m.invalid);
    assert_eq!(m.created, Some(Utc::parse("2024-06-01T08:00:00Z")?));
    assert_eq!(m.modified, None);
    let mut stale = pdf.to_vec();
    stale.extend(b"\ntrailer <</Info 1 0 R>>");
    assert_eq!(read(&stale)?.modified, None);
    Ok(())
}

#[test]
fn malformed_catalog_packet_keeps_info_without_directing_an_edge() -> Result<()> {
    let data = b"%PDF-1.7\n1 0 obj <</Type/Catalog/Metadata 2 0 R>> endobj\n2 0 obj <</Type/Metadata/Subtype/XML>>stream\n<bad>\nendstream\nendobj\n3 0 obj <</ModDate(D:20240601080000Z)>> endobj\ntrailer <</Root 1 0 R/Info 3 0 R>>";
    let d = Document {
        label: "a",
        format: Format::Pdf,
        bytes: data,
        text: "old",
        fallback: None,
    };
    let m = compare(
        &[
            d,
            Document::markdown("b", "---\nmodified: 2025-01-01T00:00:00Z\n---\nnew"),
        ],
        Options::default(),
        &mut Fuel::new(1 << 20, 1 << 20, 64),
    )?;
    assert_eq!(
        m.versions()[0].dates.modified,
        Some(Utc::parse("2024-06-01T08:00:00Z")?)
    );
    assert!(m.versions()[0].dates.invalid);
    assert!(!m.lineage().tree[0].directed);
    Ok(())
}

#[test]
fn no_length_verified_flate_endings() -> Result<()> {
    let raw = encode_zlib(
        XMP.as_bytes(),
        Encoding::Fixed,
        &mut Fuel::new(1 << 20, 1 << 20, 64),
    )
    .map_err(|_| Error::InvalidMetadata)?;
    for line in [b"\r".as_slice(), b"\n", b"\r\n"] {
        let input = [b"%PDF-1.7\n1 0 obj <</Type/Catalog/Metadata 2 0 R>> endobj\n2 0 obj <</Type/Metadata/Subtype/XML/Filter [/FlateDecode]>>stream\n".as_slice(), &raw,line,b"endstream\nendobj\ntrailer <</Root 1 0 R>>"].concat();
        assert_eq!(
            read(&input)?.reliable(),
            Some(Utc::parse("2024-06-01T08:00:00Z")?)
        );
    }
    Ok(())
}

#[test]
fn compressed_catalog_info_and_indirect_value() -> Result<()> {
    let objects = [
        "<</Type/Catalog/Metadata 5 0 R>>",
        "<</ModDate 3 0 R>>",
        "(D:20240601080000Z)",
    ];
    let header = format!(
        "1 0 2 {} 3 {} ",
        objects[0].len(),
        objects[0].len() + objects[1].len()
    );
    let data = format!(
        "%PDF-1.7\n4 0 obj <</Type/ObjStm/N 3/First {}>>stream\n{header}{}\nendstream\nendobj\n5 0 obj <</Type/Metadata/Subtype/XML>>stream\n{XMP}\nendstream\nendobj\ntrailer <</Root 1 0 R/Info 2 0 R>>",
        header.len(),
        objects.concat()
    );
    let m = read(data.as_bytes())?;
    assert_eq!(m.reliable(), Some(Utc::parse("2024-06-01T08:00:00Z")?));
    let newer =
        format!("{data}\n2 0 obj <</ModDate(D:20300101000000Z)>> endobj\ntrailer <</Info 2 0 R>>");
    assert_eq!(
        read(newer.as_bytes())?.reliable(),
        Some(Utc::parse("2030-01-01")?)
    );
    Ok(())
}

#[test]
fn checksum_byte_is_data_and_a_bad_checksum_is_invalid() -> Result<()> {
    let mut packed = Vec::new();
    for n in 0..256 {
        let packet = format!("{XMP}<!--{}-->", "a".repeat(n));
        packed = encode_zlib(
            packet.as_bytes(),
            Encoding::Stored,
            &mut Fuel::new(1 << 20, 1 << 20, 64),
        )
        .map_err(|_| Error::InvalidMetadata)?;
        if packed.ends_with(b"\r") {
            break;
        }
    }
    assert!(packed.ends_with(b"\r"));
    let extract_packet = |data: &[u8], length: &str| {
        let header = format!(
            "%PDF-1.7\n1 0 obj <</Type/Catalog/Metadata 2 0 R>> endobj\n2 0 obj <</Type/Metadata/Subtype/XML/Filter/FlateDecode {length}>>stream\n"
        );
        let raw = [
            header.as_bytes(),
            data,
            b"\nendstream\nendobj\ntrailer <</Root 1 0 R>>",
        ]
        .concat();
        read(&raw)
    };
    for length in ["", "/Length 1", &format!("/Length {}", packed.len())] {
        assert_eq!(
            extract_packet(&packed, length)?.reliable(),
            Some(Utc::parse("2024-06-01T08:00:00Z")?)
        );
    }
    packed.pop();
    packed.push(14);
    assert!(extract_packet(&packed, "")?.invalid);
    Ok(())
}

#[test]
fn encryption_and_unselected_streams() -> Result<()> {
    let encrypted = b"%PDF-1.7\ntrailer <</Encrypt 10 0 R>>";
    assert_eq!(read(encrypted), Err(Error::InvalidMetadata));
    let orphan =
        format!("%PDF-1.7\n1 0 obj <</Type/Metadata/Subtype/XML>>stream\n{XMP}\nendstream\nendobj");
    assert_eq!(read(orphan.as_bytes())?, Metadata::default());
    Ok(())
}
