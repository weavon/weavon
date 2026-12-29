//! The headers of the figure files that a journal takes.
#![forbid(unsafe_code)]
#[path = "common/figure_files.rs"]
mod figure_files;

use figure_files::*;
use weavon_for_inspect::{
    Check, Element, ExtractedFactSet, FactValue, FileKind, ImageFacts, InspectError, Limits, Unit,
    inspect, inspect_image,
};

type Test = Result<(), Box<dyn std::error::Error>>;

fn figure(bytes: &[u8]) -> Result<ExtractedFactSet, InspectError> {
    inspect(bytes, FileKind::Figure, Limits::default())
}

fn header(bytes: &[u8]) -> Result<ImageFacts, InspectError> {
    inspect_image(bytes, Limits::default())
}

fn name(set: &ExtractedFactSet, check: Check) -> Option<&str> {
    match set.values(check).next()? {
        FactValue::Name(name) => Some(name),
        _ => None,
    }
}

fn number(set: &ExtractedFactSet, check: Check, unit: Unit) -> Option<f64> {
    match set.values(check).next()? {
        FactValue::Measure(value, found) if *found == unit => Some(*value),
        _ => None,
    }
}

fn flag(set: &ExtractedFactSet, check: Check) -> Option<bool> {
    match set.values(check).next()? {
        FactValue::Flag(flag) => Some(*flag),
        _ => None,
    }
}

fn is_close(found: Option<f64>, expected: f64) -> bool {
    found.is_some_and(|found| (found - expected).abs() < 1e-3)
}

#[test]
fn a_tiff_of_either_byte_order_gives_each_fact_of_a_journal() -> Test {
    for writer in BOTH {
        let set = figure(&writer.file(&[accepted_page()]))?;
        assert_eq!(set.file_kind, FileKind::TiffFigure);
        assert_eq!(name(&set, Check::FileFormat), Some("tiff"));
        assert_eq!(name(&set, Check::ImageCompression), Some("lzw"));
        assert_eq!(name(&set, Check::ColorSpace), Some("rgb"));
        assert_eq!(number(&set, Check::ResolutionDpi, Unit::Dpi), Some(300.0));
        assert_eq!(number(&set, Check::ImageWidth, Unit::Inch), Some(6.0));
        assert_eq!(number(&set, Check::ImageHeight, Unit::Inch), Some(4.0));
        assert_eq!(
            number(&set, Check::ImagePixelWidth, Unit::Pixel),
            Some(1800.0)
        );
        assert_eq!(number(&set, Check::ColorBitDepth, Unit::Count), Some(8.0));
        for check in [
            Check::ImageMultipage,
            Check::ImageAlphaChannel,
            Check::ImageLayers,
        ] {
            assert_eq!(flag(&set, check), Some(false), "{check}");
        }
    }
    Ok(())
}

#[test]
fn a_tiff_tells_its_color_and_its_compression() -> Test {
    for writer in BOTH {
        for (change, check, expected) in [
            ((262, SHORT, vec![5]), Check::ColorSpace, "cmyk"),
            ((262, SHORT, vec![1]), Check::ColorSpace, "grayscale"),
            ((259, SHORT, vec![1]), Check::ImageCompression, "none"),
            ((259, SHORT, vec![7]), Check::ImageCompression, "jpeg"),
            ((259, SHORT, vec![8]), Check::ImageCompression, "zip"),
        ] {
            let set = figure(&writer.file(&[changed(&[change])]))?;
            assert_eq!(name(&set, check), Some(expected));
        }
    }
    Ok(())
}

#[test]
fn a_tiff_resolution_can_be_in_centimeters_or_only_a_ratio() -> Test {
    for writer in BOTH {
        let metric = changed(&[
            (282, RATIONAL, vec![11811, 100]),
            (283, RATIONAL, vec![11811, 100]),
            (296, SHORT, vec![3]),
        ]);
        let set = figure(&writer.file(&[metric]))?;
        let dpi = number(&set, Check::ResolutionDpi, Unit::Dpi);
        assert!(is_close(dpi, 299.9994), "{dpi:?}");

        let set = figure(&writer.file(&[changed(&[(296, SHORT, vec![1])])]))?;
        assert!(set.gap(Check::ResolutionDpi).is_some());
        assert!(set.gap(Check::ImageWidth).is_some());
    }
    Ok(())
}

#[test]
fn a_tiff_tells_its_extra_pages_channels_and_layers() -> Test {
    let layers = |key: &[u8; 4], count: u32| {
        let mut data = b"Adobe Photoshop Document Data Block\08BIM".to_vec();
        data.extend(key);
        data.extend(4_u32.to_be_bytes());
        data.extend(count.to_be_bytes());
        let bytes = data.into_iter().map(u32::from).collect();
        changed(&[(37724, UNDEFINED, bytes)])
    };
    let thumbnail = changed(&[(254, LONG, vec![1])]);
    let alpha = changed(&[
        (258, SHORT, vec![8, 8, 8, 8]),
        (277, SHORT, vec![4]),
        (338, SHORT, vec![2]),
    ]);
    let [_, big_endian] = BOTH;
    for (pages, multipage, has_alpha, has_layers) in [
        (vec![accepted_page(), accepted_page()], true, false, false),
        (vec![accepted_page(), thumbnail], false, false, false),
        (vec![alpha], false, true, false),
        (vec![layers(b"Layr", 0x0002_0000)], false, false, true),
        // Photoshop writes the block for a flat image too.
        (vec![layers(b"Layr", 0)], false, false, false),
        (vec![layers(b"Patt", 0x0002_0000)], false, false, false),
    ] {
        let set = figure(&big_endian.file(&pages))?;
        assert_eq!(flag(&set, Check::ImageMultipage), Some(multipage));
        assert_eq!(flag(&set, Check::ImageAlphaChannel), Some(has_alpha));
        assert_eq!(flag(&set, Check::ImageLayers), Some(has_layers));
    }
    Ok(())
}

#[test]
fn a_tiff_with_a_directory_loop_is_an_error() {
    let mut file = BOTH[0].file(&[changed(&[(258, SHORT, vec![8])])]);
    file[8 + 2 + 9 * 12] = 8;
    assert!(matches!(header(&file), Err(InspectError::Damaged(_))));
}

#[test]
fn a_png_tells_its_resolution_and_its_alpha_channel() -> Test {
    let density = |x: u32, unit: u8| {
        let mut data = [x.to_be_bytes(), x.to_be_bytes()].concat();
        data.push(unit);
        chunk(b"pHYs", &data)
    };
    for (bits, color, more, space, has_alpha) in [
        (8, 0, vec![], "grayscale", false),
        (8, 2, vec![], "rgb", false),
        (8, 4, vec![], "grayscale", true),
        (16, 6, vec![], "rgb", true),
        (8, 2, vec![chunk(b"tRNS", &[0; 6])], "rgb", true),
        (1, 0, vec![], "monochrome", false),
    ] {
        let more = [vec![density(11811, 1)], more].concat();
        let set = figure(&png(bits, color, &more))?;
        assert_eq!(name(&set, Check::ColorSpace), Some(space));
        assert_eq!(flag(&set, Check::ImageAlphaChannel), Some(has_alpha));
        assert_eq!(
            number(&set, Check::ColorBitDepth, Unit::Count),
            Some(f64::from(bits))
        );
        let dpi = number(&set, Check::ResolutionDpi, Unit::Dpi);
        assert!(is_close(dpi, 299.9994), "{dpi:?}");
        let width = number(&set, Check::ImageWidth, Unit::Inch);
        assert!(is_close(width, 4.0), "{width:?}");
    }
    let set = figure(&png(8, 2, &[density(1, 0)]))?;
    assert!(set.gap(Check::ResolutionDpi).is_some());
    Ok(())
}

#[test]
fn a_jpeg_tells_its_resolution_and_its_color() -> Test {
    let jfif = |unit: u8, dots: u16| {
        let mut data = b"JFIF\0\x01\x02".to_vec();
        data.push(unit);
        data.extend([dots.to_be_bytes(), dots.to_be_bytes()].concat());
        data.extend([0, 0]);
        segment(0xe0, &data)
    };
    let adobe = segment(0xee, b"Adobe\0\x64\0\0\0\0\x02");
    for (frame, channels, before, space, dpi) in [
        (0xc0, 3, vec![jfif(1, 300)], "rgb", Some(300.0)),
        (0xc2, 3, vec![jfif(2, 118)], "rgb", Some(299.72)),
        (0xc0, 1, vec![jfif(0, 1)], "grayscale", None),
        (0xc2, 4, vec![adobe], "cmyk", None),
    ] {
        let set = figure(&jpeg(frame, channels, &before))?;
        assert_eq!(name(&set, Check::FileFormat), Some("jpeg"));
        assert_eq!(name(&set, Check::ColorSpace), Some(space));
        assert_eq!(
            number(&set, Check::ImagePixelWidth, Unit::Pixel),
            Some(1200.0)
        );
        match dpi {
            Some(dpi) => {
                let found = number(&set, Check::ResolutionDpi, Unit::Dpi);
                assert!(is_close(found, dpi), "{found:?}");
            }
            None => assert!(set.gap(Check::ResolutionDpi).is_some()),
        }
    }
    Ok(())
}

#[test]
fn an_eps_tells_which_fonts_it_embeds() -> Test {
    let font = "%%BeginFont: Arial-BoldMT\n/FontName /Arial-BoldMT def\n%%EndFont\n";
    for (comments, program, expected) in [
        (
            "%%DocumentFonts: Helvetica\n",
            "",
            vec![("Helvetica", false)],
        ),
        ("", "%%IncludeFont: Times-Roman", vec![("Times", false)]),
        (
            "%%DocumentNeededResources: font Helvetica\n%%+ font Symbol\n",
            "",
            vec![("Helvetica", false), ("Symbol", false)],
        ),
        ("%%DocumentFonts: (atend)\n", font, vec![("Arial", true)]),
        (
            "",
            "/Courier findfont 10 scalefont setfont",
            vec![("Courier", false)],
        ),
        ("", "0 0 moveto 9 9 lineto stroke", vec![]),
    ] {
        let file = eps(comments, program);
        let fonts = header(&file)?.fonts.ok_or("a font has no name")?;
        let fonts: Vec<(&str, bool)> = fonts
            .iter()
            .map(|font| (font.family.as_str(), font.is_embedded))
            .collect();
        assert_eq!(fonts, expected);
        let set = figure(&file)?;
        let is_complete = expected.iter().all(|(_, is_embedded)| *is_embedded);
        assert_eq!(flag(&set, Check::FontEmbedding), Some(is_complete));
        assert!(
            set.facts
                .iter()
                .filter(|fact| fact.check == Check::FontFamily)
                .all(|fact| fact.element == Element::FigureText)
        );
    }
    Ok(())
}

#[test]
fn an_eps_tells_its_size_its_program_and_its_color() -> Test {
    let set = figure(&eps("%%Creator: dvips(k) 2024.1\n", "1 0 0 0 setcmykcolor"))?;
    assert_eq!(set.file_kind, FileKind::EpsFigure);
    assert_eq!(number(&set, Check::ImageWidth, Unit::Inch), Some(6.0));
    assert_eq!(number(&set, Check::ImageHeight, Unit::Inch), Some(3.0));
    assert_eq!(name(&set, Check::FigureGeneratorTool), Some("LaTeX"));
    assert_eq!(name(&set, Check::ColorSpace), Some("cmyk"));

    // A procedure that the drawing never calls has no color.
    let unused = "/k { setcmykcolor } bind def\n1 0 0 setrgbcolor";
    let set = figure(&eps("%%Creator: Inkscape 1.4\n", unused))?;
    assert_eq!(name(&set, Check::ColorSpace), Some("rgb"));
    assert_eq!(name(&set, Check::FigureGeneratorTool), Some("Inkscape 1.4"));

    let called = format!("{unused}\n0 0 0 1 k");
    let set = figure(&eps("", &called))?;
    assert_eq!(set.values(Check::ColorSpace).count(), 2);
    Ok(())
}

#[test]
fn each_cut_of_a_figure_file_ends_with_an_answer() -> Test {
    let files = [
        BOTH[0].file(&[accepted_page(), accepted_page()]),
        BOTH[1].file(&[accepted_page()]),
        png(8, 6, &[]),
        jpeg(0xc2, 4, &[]),
        eps("%%DocumentFonts: Helvetica\n", "1 0 0 setrgbcolor"),
    ];
    for file in &files {
        header(file)?;
        for len in 0..file.len() {
            if let Ok(facts) = header(&file[..len]) {
                assert!(!facts.pages.is_empty());
            }
        }
    }
    Ok(())
}
