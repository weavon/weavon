use super::*;

#[test]
fn reports_each_local_image_once_as_a_loaded_resource() {
    use weavon_ast::{Attr, Block, Inline, Target};
    use weavon_core::LogMessage;

    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xf9\x04\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x01\x44\x00\x3b";
    let image = |url: &str| {
        Inline::image(
            Attr::default(),
            vec![Inline::Str("alt".into())],
            Target {
                url: url.into(),
                title: weavon_ast::Text::default(),
            },
        )
    };
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![
            image("chap1/spider.gif"),
            image("chap1/spider.gif"),
            image("moon.gif"),
            image("data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"),
        ])],
        ..Pandoc::default()
    };
    let host = weavon_core::PureHost {
        files: std::collections::BTreeMap::from([
            ("chap1/spider.gif".into(), GIF.to_vec()),
            ("images/moon.gif".into(), GIF.to_vec()),
        ]),
        ..weavon_core::PureHost::default()
    };
    let mut context = Context::new(Box::new(host));
    context.state.resource_path = vec![".".into(), "images".into()];
    super::super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let loaded: Vec<_> = context
        .log()
        .iter()
        .filter(|message| matches!(message, LogMessage::LoadedResource(..)))
        .cloned()
        .collect();
    assert_eq!(
        loaded,
        [
            LogMessage::LoadedResource("chap1/spider.gif".into(), "chap1/spider.gif".into()),
            LogMessage::LoadedResource("moon.gif".into(), "images/moon.gif".into()),
        ]
    );
}

#[test]
fn native_mode_keeps_svg_with_a_2x_png_copy_and_compat_mode_needs_rsvg_convert() {
    use weavon_archive::media::image_size_and_mime;
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_ast::{Attr, Block, Inline, Target};
    use weavon_core::{CompatMode, MediaItem};

    let svg =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60" viewBox="0 0 120 60">
<defs><filter id="blur"/></defs>
<rect x="4" y="4" width="112" height="52" rx="6" fill="#2563eb" filter="url(#blur)"/>
</svg>"##;

    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str("diagram".into())],
            Target::new("media/diagram-1.svg", ""),
        )])],
        ..Pandoc::default()
    };

    let mut native_ctx = Context::pure();
    native_ctx.set_compat_mode(CompatMode::Native);
    native_ctx.media.insert(
        "media/diagram-1.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.to_vec(),
        },
    );
    let native_docx = super::super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut native_ctx)
        .unwrap();
    let mut archive = Archive::open(&native_docx, ArchiveLimits::default()).unwrap();
    let png_name = archive
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("word/media/") && name.ends_with(".png"))
        .map(str::to_owned)
        .unwrap();
    let native_svg = archive
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("word/media/") && name.ends_with(".svg"))
        .map(str::to_owned)
        .unwrap();
    assert_eq!(archive.read(&native_svg).unwrap().unwrap(), svg);
    let document = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(document.contains("<asvg:svgBlip"), "{document}");
    let png_bytes = archive.read(&png_name).unwrap().unwrap();
    let (dims, mime) = image_size_and_mime(&png_bytes, None);
    assert_eq!(mime, Some("image/png"));
    assert_eq!(dims, Some((240, 120)));
    let types = String::from_utf8(archive.read("[Content_Types].xml").unwrap().unwrap()).unwrap();
    assert!(
        types.contains(&format!(
            "PartName=\"/{png_name}\" ContentType=\"image/png\""
        )),
        "{types}"
    );
    assert!(
        native_ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_SVG_FEATURE_UNSUPPORTED"),
        "expected W_SVG_FEATURE_UNSUPPORTED diagnostic, got {:?}",
        native_ctx.diagnostics()
    );

    // The pure host runs no `rsvg-convert`. <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> then writes no PNG
    // copy and gives a warning.
    let mut compat_ctx = Context::pure();
    compat_ctx.set_compat_mode(CompatMode::Pandoc3_14);
    compat_ctx.media.insert(
        "media/diagram-1.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.to_vec(),
        },
    );
    let compat_docx = super::super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut compat_ctx)
        .unwrap();
    let mut compat_archive = Archive::open(&compat_docx, ArchiveLimits::default()).unwrap();
    let svg_name = compat_archive
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("word/media/") && name.ends_with(".svg"))
        .map(str::to_owned)
        .unwrap();
    assert_eq!(compat_archive.read(&svg_name).unwrap().unwrap(), svg);
    assert!(
        !compat_archive
            .entry_names()
            .iter()
            .any(|name| name.ends_with(".png"))
    );
    assert!(compat_ctx.diagnostics().is_empty());
    assert!(
        matches!(
            compat_ctx.log(),
            [weavon_core::LogMessage::CouldNotConvertImage(source, _)] if source == "media/diagram-1.svg"
        ),
        "{:?}",
        compat_ctx.log()
    );
}

#[test]
fn sandboxed_compat_docx_never_spawns_rsvg_convert_for_svg_images() {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_ast::{Attr, Block, Inline, Target};
    use weavon_core::{CompatMode, Host, MediaItem, ProcessOutput, ProcessRequest};

    struct SandboxedNoProcessHost;
    impl Host for SandboxedNoProcessHost {
        fn is_sandboxed(&self) -> bool {
            true
        }
        fn run_process_with(
            &mut self,
            request: &ProcessRequest<'_>,
        ) -> std::io::Result<ProcessOutput> {
            panic!("sandboxed DOCX writer spawned process: {}", request.program);
        }
    }

    let svg =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><text>OK</text></svg>"##;
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str("a".into())],
            Target::new("media/diagram.svg", ""),
        )])],
        ..Pandoc::default()
    };
    let mut ctx = Context::new(Box::new(SandboxedNoProcessHost));
    ctx.set_compat_mode(CompatMode::Pandoc3_14);
    ctx.media.insert(
        "media/diagram.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.to_vec(),
        },
    );
    let bytes = super::super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut ctx)
        .expect("sandboxed compat DOCX should succeed without spawning rsvg-convert");
    assert!(
        ctx.log().is_empty(),
        "expected no conversion warning in sandbox mode, got {:?}",
        ctx.log()
    );
    let mut archive = Archive::open(&bytes, ArchiveLimits::default()).unwrap();
    let document = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(document.contains("<asvg:svgBlip"), "{document}");
}

/// Each case gives an image, its attributes and the `cx` and `cy` values of
/// `pandoc -t docx` of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> with the default reference document (a text width
/// of 420 points). Pandoc truncates; a percentage has priority over an
/// absolute size; one em is 11/64 inch; a number must have digits on both
/// sides of a point; spaces can come between the number and the unit.
#[test]
fn compat_image_extents_match_pandoc() {
    use weavon_ast::Block;
    use weavon_core::CompatMode;

    const NATURAL: (i64, i64) = (3_171_825, 733_425);
    let huge = format!("1{}in", "0".repeat(400));
    let cases: &[SizeCase] = &[
        ("odd.png", &[], NATURAL),
        ("odd.png", &[("width", "2in")], (1_828_800, 422_875)),
        ("odd.png", &[("width", "5cm")], (1_799_999, 416_216)),
        ("odd.png", &[("width", "13.37mm")], (481_319, 111_296)),
        ("odd.png", &[("width", "7.3pt")], (92_710, 21_437)),
        ("odd.png", &[("width", "1.1pc")], (167_640, 38_763)),
        ("odd.png", &[("width", "1em")], (157_162, 36_340)),
        ("odd.png", &[("height", "1em")], (679_676, 157_162)),
        ("odd.png", &[("width", "1.5em")], (235_743, 54_511)),
        ("odd.png", &[("height", "120px")], (4_943_103, 1_143_000)),
        ("odd.png", &[("width", "120.5px")], (1_143_000, 264_297)),
        ("odd.png", &[("width", "50%")], (2_667_000, 616_693)),
        ("odd.png", &[("width", "33.3%")], (1_776_221, 410_717)),
        ("odd.png", &[("height", "50%")], (5_334_000, 1_233_387)),
        (
            "odd.png",
            &[("width", "1in"), ("height", "50%")],
            (5_334_000, 1_233_387),
        ),
        (
            "odd.png",
            &[("width", "4in"), ("height", "20em")],
            (3_657_600, 3_143_250),
        ),
        ("odd.png", &[("width", "0in")], (0, 0)),
        ("odd.png", &[("width", "200%")], (5_334_000, 1_233_387)),
        ("odd.png", &[("width", ".5in")], NATURAL),
        ("odd.png", &[("width", "2.in")], NATURAL),
        ("odd.png", &[("width", "1e3px")], NATURAL),
        ("odd.png", &[("width", "-2in")], NATURAL),
        ("odd.png", &[("width", "2 in")], (1_828_800, 422_875)),
        ("odd.png", &[("width", "2.5 \t in")], (2_286_000, 528_594)),
        ("odd.png", &[("width", "120 px")], (1_143_000, 264_297)),
        ("odd.png", &[("width", "2.5\u{a0}%")], (133_350, 30_834)),
        ("odd.png", &[("width", "2in ")], NATURAL),
        ("odd.png", &[("width", "2\u{2028}in")], NATURAL),
        ("odd.png", &[("width", "3foo")], NATURAL),
        ("big.png", &[], (5_334_000, 4_000_500)),
        ("big.png", &[("height", "50%")], (3_556_000, 2_667_000)),
        ("aniso.png", &[], (3_810_000, 1_270_000)),
        ("aniso.png", &[("height", "1in")], (1_371_600, 914_400)),
        ("aniso.png", &[("height", "10%")], (1_600_200, 533_400)),
        ("plain.png", &[], (3_810_000, 2_540_000)),
        ("small.png", &[], (3_352_800, 3_962_400)),
        ("small.png", &[("width", "1in")], (914_400, 1_080_654)),
        ("cm.jpg", &[], (1_841_073, 1_227_382)),
        // Pandoc writes 91439999999085600, which Word cannot read.
        (
            "odd.png",
            &[("width", "1in"), ("height", "99999999999in")],
            (914_400, MAX_EMU),
        ),
        // Pandoc writes a value of 309 digits, which Word cannot read.
        ("odd.png", &[("width", huge.as_str())], (5_334_000, 0)),
    ];
    let images = cases
        .iter()
        .map(|(url, attributes, _)| sized_image(url, attributes))
        .collect();
    let xml = sized_document(
        vec![Block::Para(images)],
        &WriterOptions::default(),
        CompatMode::Pandoc3_14,
        None,
    );
    let expected: Vec<_> = cases.iter().map(|(_, _, extent)| *extent).collect();
    assert_eq!(extents(&xml), expected);
    let a_ext = attribute_values(&xml, "a:ext", "cx");
    assert_eq!(a_ext, attribute_values(&xml, "wp:extent", "cx"));
}

/// `--dpi` changes only pixel sizes, not the resolution of an image file.
#[test]
fn compat_image_pixels_follow_the_dpi_option() {
    use weavon_ast::Block;
    use weavon_core::CompatMode;

    for (dpi, width, plain) in [
        (72, "100px", (1_270_000, 846_666)),
        (150, "100px", (609_600, 406_400)),
        (7, "10px", (1_306_285, 870_857)),
        (7, "100px", (5_334_000, 3_556_000)),
    ] {
        let mut options = WriterOptions::default();
        options.dpi = dpi;
        let xml = sized_document(
            vec![Block::Para(vec![
                sized_image("plain.png", &[("width", width)]),
                sized_image("odd.png", &[]),
            ])],
            &options,
            CompatMode::Pandoc3_14,
            None,
        );
        assert_eq!(extents(&xml), [plain, (3_171_825, 733_425)], "dpi {dpi}");
    }
}

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> takes the text width for images from the first `w:sectPr` of
/// the reference document, in document order: the page width less the left
/// and right margins, divided by 20 and rounded down. Without all three
/// integers, the width is 420 points. Table grids do not change.
#[test]
fn compat_image_text_width_follows_the_first_section_of_the_reference() {
    use weavon_ast::{Block, Inline};
    use weavon_core::CompatMode;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let base = super::super::DocxWriter
        .write(
            &Pandoc::default(),
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let section = |page: &str, left: &str, right: &str| {
        format!(
            r#"<w:sectPr><w:pgSz w:w="{page}" w:h="15840"/><w:pgMar w:left="{left}" w:right="{right}"/></w:sectPr>"#
        )
    };
    let paragraph = format!(
        "<w:p><w:pPr>{}</w:pPr></w:p>",
        section("15840", "720", "720")
    );
    let cases = [
        (section("12240", "1440", "1440"), (5_943_600, 4_457_700)),
        (section("12250", "1450", "1450"), (5_930_900, 4_448_175)),
        (section(" 12240 ", "1440", "-1440"), (7_772_400, 5_829_300)),
        (section("12240", "1440", "+1440"), (5_334_000, 4_000_500)),
        (
            r#"<w:sectPr><w:pgSz w:w="11906"/></w:sectPr>"#.to_owned(),
            (5_334_000, 4_000_500),
        ),
        (
            format!("{paragraph}{}", section("12240", "1440", "1440")),
            (9_144_000, 6_858_000),
        ),
        (section("3000", "1440", "1440"), (76_200, 57_150)),
        // Pandoc writes a negative extent, which Word cannot read.
        (section("2000", "1440", "1440"), (0, 0)),
    ];
    for (body, expected) in cases {
        let document =
            format!(r#"<w:document xmlns:w="{W}"><w:body><w:p/>{body}</w:body></w:document>"#);
        let reference = replace_entry(&base, "word/document.xml", &document);
        let table = weavon_ast::Table {
            col_specs: vec![weavon_ast::ColSpec::default(); 2],
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row::default()],
                ..weavon_ast::TableBody::default()
            }],
            ..weavon_ast::Table::default()
        };
        let xml = sized_document(
            vec![
                Block::Para(vec![sized_image("big.png", &[]), Inline::Space]),
                Block::Table(Box::new(table)),
            ],
            &WriterOptions::default(),
            CompatMode::Pandoc3_14,
            Some(reference),
        );
        assert_eq!(extents(&xml), [expected], "{body}");
        assert_eq!(grid(&xml), [3960, 3960], "{body}");
    }
}

/// In a figure with `n` blocks, <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> scales each image by `1 / n`: a
/// missing width becomes `100 / n` percent. Pandoc writes the scaled length
/// with 5 decimals (rounded half to even) and reads it again, and it rounds
/// pixels half to even. The grid columns are `7920 / n` twips, rounded down.
#[test]
fn compat_figure_images_scale_with_the_number_of_blocks() {
    use weavon_ast::{Attr, Block, Caption, Inline};
    use weavon_core::CompatMode;

    let caption = Caption {
        short: None,
        long: vec![Block::Plain(vec![Inline::Str("cap".into())])],
    };
    let figure = |blocks: Vec<Block>| Block::figure(Attr::default(), caption.clone(), blocks);
    let plain =
        |attributes: &[(&str, &str)]| Block::Plain(vec![sized_image("odd.png", attributes)]);
    let cases: Vec<(Block, Vec<i64>, Vec<Extent>)> = vec![
        (
            figure(vec![plain(&[]), plain(&[]), plain(&[])]),
            vec![2640; 3],
            vec![(1_777_999, 411_129); 3],
        ),
        (
            figure(vec![plain(&[("width", "1in")]); 3]),
            vec![2640; 3],
            vec![(304_796, 70_478); 3],
        ),
        (
            figure(vec![plain(&[("height", "1in")]); 3]),
            vec![2640; 3],
            vec![(1_777_999, 411_129); 3],
        ),
        (
            figure(vec![plain(&[("width", "6pc")]); 3]),
            vec![2640; 3],
            vec![(304_800, 70_479); 3],
        ),
        (
            figure(vec![plain(&[("width", "101px")]); 2]),
            vec![3960; 2],
            vec![(476_250, 110_123); 2],
        ),
        (
            figure(vec![plain(&[("width", "103px")]); 2]),
            vec![3960; 2],
            vec![(495_300, 114_528); 2],
        ),
        // 0.2% / 3 has the scientific form 6.666666666666667e-2%, so Pandoc
        // ignores it.
        (
            figure(vec![plain(&[("width", "0.2%")]); 3]),
            vec![2640; 3],
            vec![(3_171_825, 733_425); 3],
        ),
        (
            figure(vec![Block::Plain(vec![
                sized_image("odd.png", &[("width", "0.123455in")]),
                sized_image("odd.png", &[("width", "0.123445in")]),
                sized_image("odd.png", &[("width", "1.234565cm")]),
            ])]),
            vec![7920],
            vec![(112_891, 26_104), (112_873, 26_099), (444_441, 102_768)],
        ),
        (
            figure(vec![figure(vec![plain(&[]), plain(&[])]), plain(&[])]),
            vec![3960, 3960, 3960, 3960],
            vec![
                (1_333_500, 308_346),
                (1_333_500, 308_346),
                (2_667_000, 616_693),
            ],
        ),
        (
            figure(vec![Block::Para(vec![Inline::Str("t".into())]); 17]),
            vec![465; 17],
            vec![],
        ),
    ];
    for (index, (block, columns, expected)) in cases.into_iter().enumerate() {
        let xml = sized_document(
            vec![block],
            &WriterOptions::default(),
            CompatMode::Pandoc3_14,
            None,
        );
        assert_eq!(grid(&xml), columns, "case {index}");
        assert_eq!(extents(&xml), expected, "case {index}");
    }
}

/// Native mode keeps its own sizes: the resolution without truncation, the
/// text width of the reference document, and rounding. Only a value outside
/// the range of `ST_PositiveCoordinate` changes.
#[test]
fn native_image_sizes_stay_and_stay_in_range() {
    use weavon_ast::{Attr, Block, Caption};
    use weavon_core::CompatMode;

    let xml = sized_document(
        vec![
            Block::Para(vec![
                sized_image("odd.png", &[]),
                sized_image("odd.png", &[("width", "1em")]),
                sized_image("odd.png", &[("width", "1in"), ("height", "99999999999in")]),
            ]),
            Block::figure(
                Attr::default(),
                Caption::default(),
                vec![Block::Plain(vec![sized_image("odd.png", &[])]); 2],
            ),
        ],
        &WriterOptions::default(),
        CompatMode::Native,
        None,
    );
    assert_eq!(
        extents(&xml),
        [
            (3_172_268, 733_527),
            (3_172_268, 733_527),
            (914_400, MAX_EMU),
            (3_172_268, 733_527),
            (3_172_268, 733_527),
        ]
    );
    assert_eq!(grid(&xml), [3960, 3960]);
}
