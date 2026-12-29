use super::*;

#[test]
fn pptx_native_accepts_both_false_slide_visibility_values() {
    for (attribute, native_hidden, compat_hidden) in [
        (r#"show="0""#, true, true),
        (r#"show="false""#, true, false),
        (r#"show="1""#, false, false),
        (r#"show="true""#, false, false),
        ("", false, false),
    ] {
        let bytes = zipped(&[
            (
                "ppt/presentation.xml",
                &format!(
                    r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#
                ),
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                &format!(
                    r#"<Relationships xmlns="{RELS}"><Relationship Id="rId1" Type="{R}/slide" Target="slides/slide1.xml"/></Relationships>"#
                ),
            ),
            (
                "ppt/slides/slide1.xml",
                &format!(
                    r#"<p:sld xmlns:p="{P}" {attribute}><p:cSld><p:spTree/></p:cSld></p:sld>"#
                ),
            ),
        ]);
        for (mut context, hidden) in [(native(), native_hidden), (Context::pure(), compat_hidden)] {
            let mut options = ReaderOptions::default();
            if context.compat_mode().is_native() {
                assert_eq!(
                    read("pptx", &bytes, &mut context)
                        .unwrap()
                        .blocks
                        .is_empty(),
                    hidden
                );
                options.extensions.enable(weavon_core::Extension::XHidden);
            }
            let doc = read_with_options("pptx", &bytes, &mut context, options).unwrap();
            let [Block::Header(header)] = doc.blocks.as_slice() else {
                panic!("expected one slide heading");
            };
            assert_eq!(
                header.1.classes.iter().any(|class| class == "hidden"),
                hidden,
                "{attribute}"
            );
        }
    }
}

#[test]
fn pptx_writer_hides_slides_with_hidden_class_and_prefixes_list_code_items() {
    let doc = Pandoc {
        blocks: vec![
            Block::header(
                1,
                Attr::new("sec", vec!["hidden".into()], vec![]),
                vec![Inline::Str("Secret".into())],
            ),
            Block::header(
                2,
                Attr::new("s1", vec!["hidden".into()], vec![]),
                vec![Inline::Str("Hidden".into())],
            ),
            Block::BulletList(vec![vec![Block::Plain(vec![Inline::code(
                Attr::default(),
                "item".into(),
            )])]]),
            Block::OrderedList(Box::new((
                ListAttributes::default(),
                vec![vec![Block::Plain(vec![Inline::code(
                    Attr::default(),
                    "first".into(),
                )])]],
            ))),
            Block::header(2, Attr::default(), vec![Inline::Str("Visible".into())]),
            Block::Para(vec![Inline::code(Attr::default(), "plain".into())]),
        ],
        ..Pandoc::default()
    };
    let bytes = write(&doc, &WriterOptions::default(), &mut Context::pure()).unwrap();
    let parts = pptx_parts(&bytes);
    let slide1 = std::str::from_utf8(&parts["ppt/slides/slide1.xml"]).unwrap();
    let slide2 = std::str::from_utf8(&parts["ppt/slides/slide2.xml"]).unwrap();
    let slide3 = std::str::from_utf8(&parts["ppt/slides/slide3.xml"]).unwrap();
    assert!(slide1.contains(r#"<p:sld show="0" "#), "{slide1}");
    assert!(slide2.contains(r#"<p:sld show="0" "#), "{slide2}");
    assert!(!slide3.contains(r#"show="0""#), "{slide3}");
    assert!(
        slide2.contains("<a:t>\u{200b}</a:t></a:r><a:r><a:rPr"),
        "{slide2}"
    );
    assert!(
        slide2.contains(r#"indent="-342900" marL="342900"><a:buAutoNum type="arabicPeriod" />"#),
        "{slide2}"
    );
    assert!(!slide3.contains('\u{200b}'), "{slide3}");

    let round_trip = read("pptx", &bytes, &mut Context::pure()).unwrap();
    let hidden_count = round_trip
        .blocks
        .iter()
        .filter(|block| matches!(block, Block::Header(h) if h.1.has_class("hidden")))
        .count();
    assert_eq!(hidden_count, 2);
}

#[test]
fn pptx_ordered_list_indents_follow_reference_other_style() {
    let ref_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/fixtures/writer-baseline/reference.pptx");
    let ref_bytes = std::fs::read(&ref_path).unwrap();
    let doc = Pandoc {
        blocks: vec![Block::OrderedList(Box::new((
            ListAttributes {
                start: 3,
                ..ListAttributes::default()
            },
            vec![vec![Block::Plain(vec![Inline::Str("Item".into())])]],
        )))],
        ..Pandoc::default()
    };
    let mut host = weavon_core::PureHost::default();
    host.files.insert("ref.pptx".into(), ref_bytes);
    let mut ctx = Context::new(Box::new(host));
    let mut options = WriterOptions::default();
    options.reference_doc = Some("ref.pptx".into());
    let bytes = write(&doc, &options, &mut ctx).unwrap();
    let parts = pptx_parts(&bytes);
    let slide1 = std::str::from_utf8(&parts["ppt/slides/slide1.xml"]).unwrap();
    assert!(
        slide1
            .contains(r#"<a:pPr lvl="0"><a:buAutoNum startAt="3" type="arabicPeriod" /></a:pPr>"#),
        "{slide1}"
    );
}

#[test]
fn capture_uses_slide_relationship_order_visibility_rotation_and_block_keys() {
    use weavon_scene::SceneContext as _;
    let slide = |text: &str, visible: u8| {
        format!(
            r#"<p:sld xmlns:p="{P}" xmlns:a="{A}" show="{visible}"><p:cSld><p:spTree>
        <p:sp><p:spPr><a:xfrm rot="900000"><a:off x="127000" y="254000"/><a:ext cx="2500000" cy="500000"/></a:xfrm>
        <a:prstGeom prst="rect"/></p:spPr><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>
        </p:spTree></p:cSld></p:sld>"#
        )
    };
    let bytes = zipped(&[
        (
            "ppt/presentation.xml",
            &format!(
                r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId r:id="b"/><p:sldId r:id="c"/><p:sldId r:id="a"/></p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            &format!(
                r#"<Relationships xmlns="{RELS}"><Relationship Id="a" Type="{R}/slide" Target="slides/slide1.xml"/><Relationship Id="b" Type="{R}/slide" Target="slides/slide2.xml"/><Relationship Id="c" Type="{R}/slide" Target="slides/slide3.xml"/></Relationships>"#
            ),
        ),
        ("ppt/slides/slide1.xml", &slide("Third", 1)),
        ("ppt/slides/slide2.xml", &slide("First", 1)),
        ("ppt/slides/slide3.xml", &slide("Hidden", 0)),
    ]);
    let mut cx = native();
    cx.set_capture_scene(true);
    let mut doc = read("pptx", &bytes, &mut cx).unwrap();
    let scene = cx.scene().unwrap();
    assert_eq!(scene.sections().len(), 3);
    for i in 0..3 {
        let slide = scene.slide(scene.section_id(i).unwrap()).unwrap();
        assert_eq!(slide.hidden, i == 1);
        assert_eq!(slide.size.unwrap().width.get().half_emu(), 24_384_000);
        assert_eq!(scene.drawing(slide.shapes[0]).rotation.angle, 900000);
    }
    assert_eq!(doc.blocks[1], para("First"));
    let keys = |doc: &Pandoc| {
        weavon_scene::tree::nodes(doc)
            .iter()
            .map(|n| n.key)
            .collect::<Vec<_>>()
    };
    let before = keys(&doc);
    assert_eq!(
        before,
        scene.mirror().iter().map(|n| n.key).collect::<Vec<_>>()
    );
    doc.blocks[1] = para("Edited");
    assert_ne!(before, keys(&doc));
    cx.set_capture_scene(false);
    read("pptx", &bytes, &mut cx).unwrap();
    assert!(cx.scene().is_none());
}
