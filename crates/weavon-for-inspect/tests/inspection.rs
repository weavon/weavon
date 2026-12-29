//! Measurements at the public inspection boundary.
#![forbid(unsafe_code)]
mod common;
use common::*;
use weavon_for_inspect::{
    Check::*,
    Element, ExtractedFactSet,
    FactValue::{self, Flag, Measure, Name},
    FileKind, InspectError, Limits, TextRole,
    Unit::*,
    inspect, inspect_docx, inspect_docx_parts, inspect_image, inspect_pdf,
};
type Test = Result<(), Box<dyn std::error::Error>>;

fn values(
    set: &ExtractedFactSet,
    check: weavon_for_inspect::Check,
    element: Element,
) -> Vec<&FactValue> {
    set.facts
        .iter()
        .filter(|f| f.check == check && f.element == element)
        .map(|f| &f.value)
        .collect()
}

fn document(body: &str) -> String {
    format!(
        "<w:document xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'><w:body>{body}</w:body></w:document>"
    )
}

fn parts(xml: &str) -> Result<ExtractedFactSet, InspectError> {
    let raw = inspect_docx_parts([("word/document.xml", xml.as_bytes())], Limits::default())?;
    Ok(ExtractedFactSet::from_docx(&raw, FileKind::Document))
}

#[test]
fn files_match_the_consumer_vocabulary() -> Test {
    let table = include_str!("data/weavon-for-vocabulary.tsv");
    let names = table
        .lines()
        .filter_map(|line| line.split('\t').next())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        weavon_for_inspect::Check::ALL
            .iter()
            .map(|check| check.as_str())
            .collect::<Vec<_>>()
    );
    let book = pdf("/TrimBox [9 9 603 783]", DRAW);
    for bytes in [LETTER, DOCX, PNG, JPEG, TIFF, EPS, &book] {
        for kind in FileKind::ALL {
            let set = inspect(bytes, *kind, Limits::default())?;
            for check in weavon_for_inspect::Check::ALL {
                assert!(
                    set.gap(*check).is_some() || set.values(*check).next().is_some(),
                    "{check}"
                );
            }
            for fact in &set.facts {
                let mut row = table
                    .lines()
                    .find(|line| line.split('\t').next() == Some(fact.check.as_str()))
                    .ok_or("missing check")?
                    .split('\t')
                    .skip(1);
                let units = row
                    .next()
                    .ok_or("missing units")?
                    .split(',')
                    .collect::<Vec<_>>();
                let key = format!("{}/{}", fact.element, fact.file_kind);
                assert!(
                    row.next()
                        .ok_or("missing scope")?
                        .split(',')
                        .any(|scope| scope == key),
                    "{fact:?}"
                );
                match &fact.value {
                    Measure(value, unit) => {
                        assert!(
                            units.contains(&unit.as_str()) && value.is_finite() && *value >= 0.0,
                            "{fact:?}"
                        );
                        if matches!(unit, Count | Pixel | Pages | Words) {
                            assert_eq!(value.fract(), 0.0);
                        }
                    }
                    Name(name) => {
                        assert!(
                            units
                                .iter()
                                .any(|u| matches!(*u, "enum_str" | "string_list"))
                                && name.chars().any(char::is_alphanumeric)
                        );
                        if fact.check == TypefaceSpacing {
                            assert!(matches!(
                                name.as_str(),
                                "proportional" | "monospaced" | "mixed"
                            ));
                        }
                    }
                    Flag(_) => {
                        assert!(units.contains(&"bool") || fact.check == MarginContentPolicy)
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn visible_runs_supply_fonts_and_counts() -> Test {
    let raw = inspect_docx(DOCX, Limits::default())?;
    assert_eq!(raw.tracked_changes, 2);
    assert_eq!(
        raw.lengths
            .get(&TextRole::Body)
            .map(|l| (l.words, l.characters)),
        Some((3, 13))
    );
    let set = ExtractedFactSet::from_docx(&raw, FileKind::Document);
    // A style names `Unused Face`, and no text uses it. Only the family of a font counts there.
    assert_eq!(
        values(&set, FontFamily, Element::Body),
        [&Name("Arial".into()), &Name("Unused Face".into())]
    );
    assert_eq!(
        values(&set, FontFamily, Element::Heading),
        [&Name("Courier New".into())]
    );
    assert_eq!(
        values(&set, TypefaceSpacing, Element::Heading),
        [&Name("monospaced".into())]
    );
    assert_eq!(
        values(&set, TypefaceSpacing, Element::Body),
        [&Name("proportional".into())]
    );
    assert_eq!(
        values(&set, FontSize, Element::Body),
        [&Measure(12., Point)]
    );
    assert_eq!(
        values(&set, FontSize, Element::Heading),
        [&Measure(16., Point)]
    );
    assert_eq!(
        values(&set, WordLimit, Element::Document),
        [&Measure(4., Words)]
    );
    assert_eq!(
        values(&set, CharLimit, Element::Document),
        [&Measure(25., Count)]
    );
    assert_eq!(
        values(&set, LineSpacing, Element::Body),
        [&Name("double".into())]
    );
    assert!(set.gap(LineLimit).is_some());
    assert_eq!(set.values(TrackedChanges).next(), Some(&Flag(true)));
    assert_eq!(set.values(PageWidth).next(), Some(&Measure(8.5, Inch)));
    assert_eq!(set.values(MarginLeft).next(), Some(&Measure(1., Inch)));
    assert_eq!(set.values(TextAreaHeight).next(), Some(&Measure(9., Inch)));
    Ok(())
}

#[test]
fn docx_uses_the_placed_size_of_a_picture() -> Test {
    let set = inspect(DOCX, FileKind::Document, Limits::default())?;
    for (check, expected) in [
        (ResolutionDpi, Measure(150., Dpi)),
        (ImageWidth, Measure(2., Inch)),
        (ImageHeight, Measure(1., Inch)),
        (ImagePixelWidth, Measure(300., Pixel)),
        (ColorSpace, Name("rgb".into())),
    ] {
        assert_eq!(set.values(check).next(), Some(&expected), "{check}");
    }
    Ok(())
}

#[test]
fn revision_history_is_not_current_layout_or_text() -> Test {
    let xml = document(
        "<w:del><w:p><w:r><w:t>deleted</w:t></w:r></w:p></w:del><w:p><w:r><w:t>one</w:t></w:r></w:p><w:sectPr><w:pgSz w:w='8in' w:h='10in'/><w:sectPrChange><w:sectPr><w:pgSz w:w='5in' w:h='7in'/></w:sectPr></w:sectPrChange></w:sectPr>",
    );
    let set = parts(&xml)?;
    assert_eq!(
        set.values(PageWidth).collect::<Vec<_>>(),
        [&Measure(8., Inch)]
    );
    assert_eq!(set.values(WordLimit).next(), Some(&Measure(1., Words)));
    assert_eq!(set.values(TrackedChanges).next(), Some(&Flag(true)));
    Ok(())
}

#[test]
fn invalid_dimensions_and_empty_tokens_leave_gaps() -> Test {
    let xml = document(
        "<w:p><w:r><w:rPr><w:rFonts w:ascii='---'/></w:rPr><w:t>one</w:t></w:r></w:p><w:sectPr><w:pgSz w:w='1in' w:h='2in'/><w:pgMar w:top='0' w:left='1440' w:right='1440' w:bottom='0'/></w:sectPr>",
    );
    let set = parts(&xml)?;
    for check in [TextAreaWidth, FontFamily] {
        assert_eq!(set.values(check).next(), None);
        assert!(set.gap(check).is_some());
    }
    Ok(())
}

#[test]
fn malformed_parts_are_errors() {
    for xml in [
        "<other/>",
        "<w:document/>",
        "<a/><a/>",
        "<a>&#0;</a>",
        "<a>",
        "<a x='1' x='2'/>",
        "<a:b xmlns:a='urn:a'></b:b>",
        "<!DOCTYPE a><a/>",
        "<a/>junk",
    ] {
        assert!(parts(xml).is_err(), "{xml}");
    }
    for invalid in [
        "<w:p></x:p>",
        "<w:p w:val='1' w:val='2'/>",
        "<w:p>&#0;</w:p>",
        "<w:p><z:t/></w:p>",
    ] {
        assert!(parts(&document(invalid)).is_err(), "{invalid}");
    }
    let xml = document("");
    let part = ("word/document.xml", xml.as_bytes());
    assert!(inspect_docx_parts([part, part], Limits::default()).is_err());
    assert!(
        inspect_docx_parts(
            [("word/document.xml", &[255, 254, 60, 0, 62][..])],
            Limits::default()
        )
        .is_err()
    );
}

#[test]
fn truncated_files_do_not_supply_complete_facts() {
    for bytes in [DOCX, PNG, JPEG] {
        for end in 0..bytes.len() {
            assert!(
                inspect(&bytes[..end], FileKind::Figure, Limits::default()).is_err(),
                "{} of {}",
                end,
                bytes.len()
            );
        }
    }
    for bytes in [
        b"II+\0\x08\0\0\0\xff\xff\xff\xff\xff\xff\xff\xff".as_slice(),
        b"II*\0\x08\0\0\0\0\0\x08\0\0\0",
        b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: -1e308 0 1e308 5\n",
    ] {
        assert!(inspect_image(bytes, Limits::default()).is_err());
    }
}

#[test]
fn raster_headers_define_resolution_and_color() -> Test {
    for (data, dpi, color) in [
        (PNG, 299.9994, "rgb"),
        (JPEG, 150., "cmyk"),
        (TIFF, 300., "cmyk"),
    ] {
        let set = inspect(data, FileKind::Figure, Limits::default())?;
        assert_eq!(set.values(ColorSpace).next(), Some(&Name(color.into())));
        assert_eq!(
            set.values(ImagePixelHeight).next(),
            Some(&Measure(150., Pixel))
        );
        assert_eq!(set.values(ColorBitDepth).next(), Some(&Measure(8., Count)));
        assert!(
            matches!(set.values(ResolutionDpi).next(),Some(Measure(value,Dpi)) if (value-dpi).abs()<1e-8)
        );
        assert!(
            matches!(set.values(ImageWidth).next(),Some(Measure(value,Inch)) if (value-300./dpi).abs()<1e-8)
        );
    }
    Ok(())
}

#[test]
fn limits_apply_to_each_format() {
    let limits = Limits {
        items: 0,
        ..Limits::default()
    };
    for bytes in [PNG, JPEG, TIFF, EPS, DOCX, &pdf("", DRAW)] {
        assert!(inspect(bytes, FileKind::Figure, limits).is_err());
    }
    let limits = Limits {
        expanded_bytes: 8,
        ..Limits::default()
    };
    assert!(matches!(
        inspect_docx(DOCX, limits),
        Err(InspectError::OverLimit(_))
    ));
    let xml = document(&format!("{}{}", "<w:p>".repeat(200), "</w:p>".repeat(200)));
    let limits = Limits {
        depth: usize::MAX,
        ..Limits::default()
    };
    assert!(matches!(
        inspect_docx_parts([("word/document.xml", xml.as_bytes())], limits),
        Err(InspectError::OverLimit(_))
    ));
}

#[test]
fn tagged_pdf_has_distinct_fonts_bleed_and_effective_dpi() -> Test {
    let bytes = pdf("/TrimBox [0 9 603 783] /BleedBox [0 0 612 792]", DRAW);
    let set = inspect(&bytes, FileKind::Document, Limits::default())?;
    for (check, expected) in [
        (PageLimit, Measure(1., Pages)),
        (PageWidth, Measure(8.5, Inch)),
        (PageHeight, Measure(11., Inch)),
        (BleedTrimEdges, Measure(0.125, Inch)),
        (BleedBindEdge, Measure(0., Inch)),
        (MarginLeft, Measure(1., Inch)),
        (SpotOrIccColor, Flag(true)),
        (ResolutionDpi, Measure(300., Dpi)),
    ] {
        assert_eq!(
            set.values(check).collect::<Vec<_>>(),
            [&expected],
            "{check}"
        );
    }
    assert_eq!(
        set.values(FontEmbedding).collect::<Vec<_>>(),
        [&Flag(false), &Flag(false)]
    );
    assert_eq!(values(&set, FontSize, Element::Body), [&Measure(6., Point)]);
    assert_eq!(
        values(&set, FontSize, Element::Heading),
        [&Measure(18., Point)]
    );
    assert_eq!(
        values(&set, TypefaceSpacing, Element::Heading),
        [&Name("monospaced".into())]
    );
    assert_eq!(
        values(&set, TypefaceSpacing, Element::Body),
        [&Name("proportional".into())]
    );
    Ok(())
}

#[test]
fn malformed_pdf_boxes_do_not_create_default_measurements() {
    for boxes in [
        "/MediaBox [0 0 0 0]",
        "/TrimBox [0 0 1]",
        "/CropBox [700 800 900 1000]",
        "/UserUnit -1",
        "/Rotate 45",
        "/MediaBox [0 0 1oops 20]",
    ] {
        assert!(
            inspect_pdf(&pdf(boxes, ""), Limits::default()).is_err(),
            "{boxes}"
        );
    }
}

#[test]
fn rotated_boxes_and_bleed_obey_the_printed_edges() -> Test {
    let bytes = pdf(
        "/Rotate 90 /UserUnit 2 /TrimBox [0 0 612 792] /BleedBox [10 10 600 780]",
        "",
    );
    let set = inspect(&bytes, FileKind::Document, Limits::default())?;
    assert_eq!(set.values(PageWidth).next(), Some(&Measure(22., Inch)));
    for check in [BleedTrimEdges, BleedBindEdge] {
        assert!(
            set.values(check)
                .all(|value| matches!(value,Measure(value,Inch) if *value>=0.0))
        );
        assert!(set.gap(check).is_some());
    }
    Ok(())
}

#[test]
fn a_fractional_size_cannot_round_up_to_a_minimum() -> Test {
    let doc = pdf("", "BT /F1 6.999 Tf 10 20 Td (Small) Tj ET");
    let set = inspect(&doc, FileKind::Document, Limits::default())?;
    assert_eq!(set.values(FontSize).next(), Some(&Measure(6.999, Point)));
    Ok(())
}

#[test]
fn missing_resources_withdraw_incomplete_measurements() -> Test {
    for missing in ["BT /Unknown 12 Tf (Text) Tj ET", "/Missing Do", "(unclosed"] {
        let doc = pdf("", &format!("{DRAW}\n{missing}"));
        let set = inspect(&doc, FileKind::Document, Limits::default())?;
        assert_eq!(set.values(FontSize).next(), None, "{missing}");
        assert_eq!(set.values(ResolutionDpi).next(), None);
        assert!(set.gap(FontSize).is_some());
    }
    Ok(())
}

#[test]
fn bad_image_dimensions_are_not_evidence_of_an_absent_figure() -> Test {
    for size in ["-2", "0", "23.5", "4294967296"] {
        let doc =
            String::from_utf8(pdf("", DRAW))?.replace("/Width 600", &format!("/Width {size}"));
        let set = inspect(doc.as_bytes(), FileKind::Document, Limits::default())?;
        assert!(set.gap(ResolutionDpi).is_some(), "{size}");
        assert!(!set.absent_files.contains(&FileKind::Figure), "{size}");
    }
    Ok(())
}

#[test]
fn heading_alone_does_not_supply_a_body_font() -> Test {
    let doc = pdf("", "/H1 BMC BT /F2 18 Tf 72 720 Td (Heading) Tj ET EMC");
    let set = inspect(&doc, FileKind::Document, Limits::default())?;
    for check in [FontSize, FontFamily, MonospacedPitch, TypefaceSpacing] {
        assert!(values(&set, check, Element::Body).is_empty(), "{check}");
    }
    assert_eq!(
        values(&set, FontSize, Element::Heading),
        [&Measure(18., Point)]
    );
    Ok(())
}

#[test]
fn checksums_detect_corruption() -> Test {
    let mut png = PNG.to_vec();
    png[20] ^= 1;
    assert!(inspect_image(&png, Limits::default()).is_err());
    let mut file = DOCX.to_vec();
    let image = file
        .windows(PNG.len())
        .position(|data| data == PNG)
        .ok_or("missing picture")?;
    file[image + 20] ^= 1;
    assert!(inspect_docx(&file, Limits::default()).is_err());
    Ok(())
}

#[test]
fn styles_and_font_tables_in_separate_parts_keep_their_scope() -> Test {
    let body = document(
        "<w:p><w:pPr><w:pStyle w:val='Heading1'/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>",
    );
    let styles = "<w:styles xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'><w:style w:styleId='Heading1'><w:rPr><w:rFonts w:ascii='Custom'/><w:sz w:val='30'/></w:rPr></w:style></w:styles>";
    let fonts = "<w:fonts xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'><w:font w:name='Custom'><w:pitch w:val='fixed'/><w:family w:val='roman'/></w:font></w:fonts>";
    let raw = inspect_docx_parts(
        [
            ("word/document.xml", body.as_bytes()),
            ("word/styles.xml", styles.as_bytes()),
            ("word/fontTable.xml", fonts.as_bytes()),
        ],
        Limits::default(),
    )?;
    let set = ExtractedFactSet::from_docx(&raw, FileKind::Document);
    assert_eq!(
        values(&set, FontFamily, Element::Heading),
        [&Name("Custom".into())]
    );
    assert_eq!(
        values(&set, TypefaceSpacing, Element::Heading),
        [&Name("monospaced".into())]
    );
    assert_eq!(
        values(&set, FontSize, Element::Heading),
        [&Measure(15., Point)]
    );
    assert!(values(&set, FontFamily, Element::Body).is_empty());
    Ok(())
}

#[test]
fn cyclic_and_oversized_structures_are_bounded() -> Test {
    let looped = String::from_utf8(pdf("", DRAW))?.replace("/Kids [3 0 R]", "/Kids [2 0 R]");
    assert!(inspect_pdf(looped.as_bytes(), Limits::default()).is_err());
    let deep = pdf("", &"q ".repeat(1000));
    let raw = inspect_pdf(&deep, Limits::default())?;
    assert_eq!(
        raw.pages.first().and_then(|p| p.unread.as_ref()),
        Some(&weavon_for_inspect::Unread::OverLimit)
    );
    let data = pdf(
        "",
        &format!("{} 0 0 1 0 0 cm 100 0 0 1 0 0 cm", "9".repeat(308)),
    );
    let set = inspect(&data, FileKind::Document, Limits::default())?;
    assert!(set.gap(SpotOrIccColor).is_some());
    let deep = document(&format!(
        "{}{}",
        "<w:p>".repeat(5000),
        "</w:p>".repeat(5000)
    ));
    assert!(matches!(parts(&deep), Err(InspectError::OverLimit(_))));
    Ok(())
}

#[test]
fn an_embedded_font_descriptor_and_cmyk_paint_supply_facts() -> Test {
    let bytes = pdf("", "0.5 0.5 0 1 k BT /F1 12 Tf 80 80 Td (A) Tj ET");
    let mut doc=String::from_utf8(bytes)?.replace("/BaseFont /Helvetica","/BaseFont /ABCDEF+TestMono /FirstChar 65 /Widths [600] /FontDescriptor << /Flags 3 /FontFamily (Test Mono) /FontFile2 8 0 R >>");
    doc.push_str("\n8 0 obj << /Length 4 >> stream\nfont\nendstream\nendobj");
    let raw = inspect_pdf(doc.as_bytes(), Limits::default())?;
    let font = raw
        .fonts
        .iter()
        .find(|f| f.family == "Test Mono")
        .ok_or("missing font")?;
    assert!(font.is_subset && font.is_embedded);
    assert_eq!(font.is_monospaced, Some(true));
    assert_eq!(font.is_serif, Some(true));
    let set = ExtractedFactSet::from_pdf(&raw, FileKind::Document);
    assert_eq!(
        set.values(TotalInkCoverage).next(),
        Some(&Measure(200., Percent))
    );
    assert_eq!(set.values(ColorSpace).next(), Some(&Name("cmyk".into())));
    assert_eq!(set.values(MonospacedPitch).next(), Some(&Measure(10., Cpi)));
    Ok(())
}

#[test]
fn style_cycles_and_oversize_chains_cannot_supply_fonts() {
    let xml =
        document("<w:p><w:pPr><w:pStyle w:val='S0'/></w:pPr><w:r><w:t>Body</w:t></w:r></w:p>");
    for count in [2, 70] {
        let mut styles = String::from(
            "<w:styles xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'>",
        );
        for n in 0..count {
            let next = if count == 2 { (n + 1) % 2 } else { n + 1 };
            styles.push_str(&format!(
                "<w:style w:styleId='S{n}'><w:basedOn w:val='S{next}'/></w:style>"
            ));
        }
        styles.push_str("</w:styles>");
        assert!(
            inspect_docx_parts(
                [
                    ("word/document.xml", xml.as_bytes()),
                    ("word/styles.xml", styles.as_bytes())
                ],
                Limits::default()
            )
            .is_err()
        );
    }
}

#[test]
fn mixed_body_fonts_retain_both_classes_and_no_hidden_words() -> Test {
    let xml = document(
        "<w:p><w:r><w:rPr><w:rFonts w:ascii='Arial'/></w:rPr><w:t>one</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r><w:r><w:rPr><w:rFonts w:ascii='Courier New'/></w:rPr><w:tab/><w:t>two</w:t></w:r></w:p>",
    );
    let set = parts(&xml)?;
    assert_eq!(
        values(&set, TypefaceSpacing, Element::Body),
        [&Name("proportional".into()), &Name("monospaced".into())]
    );
    assert_eq!(set.values(WordLimit).next(), Some(&Measure(2., Words)));
    assert_eq!(set.values(HiddenContent).next(), Some(&Flag(true)));
    assert_eq!(set.values(TrackedChanges).next(), Some(&Flag(false)));
    Ok(())
}

#[test]
fn corrupt_tiff_resolution_has_no_print_size() -> Test {
    let mut bytes = b"II*\0\x08\0\0\0\x04\0".to_vec();
    for (tag, kind, value) in [
        (256u16, 4u16, 300u32),
        (257, 4, 150),
        (282, 5, 62),
        (283, 5, 62),
    ] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend(kind.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(300u32.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    let set = inspect(&bytes, FileKind::Figure, Limits::default())?;
    assert!(set.gap(ResolutionDpi).is_some());
    assert!(set.gap(ImageWidth).is_some());
    assert_eq!(
        set.values(ImagePixelWidth).next(),
        Some(&Measure(300., Pixel))
    );
    Ok(())
}

#[test]
fn only_complete_page_streams_supply_text_measurements() -> Test {
    let file = String::from_utf8(pdf("", DRAW))?;
    let truncated = file.split_once("endstream").ok_or("missing stream")?.0;
    assert!(inspect_pdf(truncated.as_bytes(), Limits::default()).is_err());
    let file = file.replacen("/Length", "/Filter /Unknown /Length", 1);
    let set = inspect(file.as_bytes(), FileKind::Document, Limits::default())?;
    assert_eq!(set.values(PageWidth).next(), Some(&Measure(8.5, Inch)));
    assert!(set.gap(FontFamily).is_some());
    assert!(set.gap(ResolutionDpi).is_some());
    Ok(())
}

#[test]
fn embedded_image_colors_have_figure_scope() -> Test {
    let set = inspect(&pdf("", DRAW), FileKind::Document, Limits::default())?;
    assert!(set.facts.iter().any(|fact| fact.check == ColorSpace
        && fact.file_kind == FileKind::Figure
        && fact.value == Name("rgb".into())));
    Ok(())
}

#[test]
fn repeated_streams_share_the_scan_limit() -> Test {
    let doc = String::from_utf8(pdf("", DRAW))?.replace(
        "/Contents 4 0 R",
        &format!("/Contents [{}]", "4 0 R ".repeat(100)),
    );
    let raw = inspect_pdf(
        doc.as_bytes(),
        Limits {
            expanded_bytes: 512,
            ..Limits::default()
        },
    )?;
    assert_eq!(
        raw.pages.first().and_then(|page| page.unread.as_ref()),
        Some(&weavon_for_inspect::Unread::OverLimit)
    );
    Ok(())
}

#[test]
fn a_compressed_pdf_uses_inherited_media_and_standard_widths() -> Test {
    let set = inspect(LETTER, FileKind::Document, Limits::default())?;
    assert_eq!(set.values(PageWidth).next(), Some(&Measure(8.5, Inch)));
    assert_eq!(set.values(MarginLeft).next(), Some(&Measure(1., Inch)));
    assert_eq!(set.values(FontSize).next(), Some(&Measure(12., Point)));
    assert_eq!(
        set.values(FontFamily).next(),
        Some(&Name("Helvetica".into()))
    );
    Ok(())
}

#[test]
fn a_cropped_picture_uses_only_the_visible_pixels_for_resolution() -> Test {
    let xml = document(
        "<w:p><w:r><w:drawing xmlns:wp='http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing' xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main' xmlns:r='http://schemas.openxmlformats.org/officeDocument/2006/relationships'><wp:extent cx='914400' cy='914400'/><a:blip r:embed='img'/><a:srcRect l='25000' r='25000'/></w:drawing></w:r></w:p>",
    );
    let rels = "<Relationships xmlns='http://schemas.openxmlformats.org/package/2006/relationships'><Relationship Id='img' Type='http://schemas.openxmlformats.org/officeDocument/2006/relationships/image' Target='media/image'/></Relationships>";
    for bytes in [JPEG, TIFF, PNG] {
        let raw = inspect_docx_parts(
            [
                ("word/document.xml", xml.as_bytes()),
                ("word/_rels/document.xml.rels", rels.as_bytes()),
                ("word/media/image", bytes),
            ],
            Limits::default(),
        )?;
        let set = ExtractedFactSet::from_docx(&raw, FileKind::Document);
        assert_eq!(
            set.values(ResolutionDpi).collect::<Vec<_>>(),
            [&Measure(150., Dpi)]
        );
        assert_eq!(set.values(ImageWidth).next(), Some(&Measure(1., Inch)));
    }
    Ok(())
}
