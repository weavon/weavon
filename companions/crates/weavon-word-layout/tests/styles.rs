pub mod common;
use common::*;
use weavon_word_layout::*;

#[test]
fn cyclic_style_base_numbering_and_direct_size() {
    let styles = format!(
        r#"<w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:styleId="A" w:type="paragraph"><w:basedOn w:val="B"/><w:rPr><w:b/></w:rPr></w:style><w:style w:styleId="B" w:type="paragraph"><w:basedOn w:val="A"/><w:rPr><w:sz w:val="30"/></w:rPr></w:style></w:styles>"#
    );
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="8"><w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:start="280"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="8"/></w:num></w:numbering>"#
    );
    let item = r#"<w:p><w:pPr><w:pStyle w:val="A"/><w:numPr><w:numId w:val="2"/></w:numPr><w:ind w:start="400"/></w:pPr><w:r><w:t>X</w:t></w:r><w:r><w:rPr><w:sz w:val="40"/><w:b w:val="0"/></w:rPr><w:t>Y</w:t></w:r></w:p>"#;
    let r = render(&doc(
        &format!("{}{item}{item}", p("a")),
        "",
        &[
            ("word/styles.xml", &styles),
            ("word/numbering.xml", &numbering),
        ],
    ));
    let width = |text: &str| {
        r.atoms
            .iter()
            .find(|a| a.text == text)
            .unwrap()
            .bbox
            .width
            .0
    };
    assert_eq!(width("a"), 6 * PT);
    assert_eq!(width("X"), 21 * PT / 2);
    assert_eq!(width("Y"), 12 * PT);
    assert_eq!(r.replay.lines[1].x_left_sp.0, 92 * PT);
    assert_eq!(string(&r), "a3.\tXY4.\tXY");
}

#[test]
fn theme_and_font_alias_set_the_requested_face() {
    let theme = format!(
        r#"<a:theme xmlns:a="{A}"><a:themeElements><a:fontScheme><a:minorFont><a:latin typeface="short"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#
    );
    let fonts = format!(
        r#"<w:fonts xmlns:w="{W}"><w:font w:name="Full family"><w:altName w:val="short"/></w:font></w:fonts>"#
    );
    let body =
        r#"<w:p><w:r><w:rPr><w:rFonts w:asciiTheme="minorHAnsi"/></w:rPr><w:t>A</w:t></w:r></w:p>"#;
    let bytes = doc(
        body,
        "",
        &[
            ("word/theme/theme1.xml", &theme),
            ("word/fontTable.xml", &fonts),
        ],
    );
    let err = layout_docx(
        &bytes,
        &WordLayoutConfig::default(),
        &mut SfntShaper::default(),
        &mut Shapes,
        &mut default_fuel(),
    )
    .unwrap_err();
    assert!(
        matches!(err,WordLayoutError::MissingRequiredFont(ref name) if name=="Full family"),
        "{err:?}"
    );
    let config = WordLayoutConfig {
        strict_missing_fonts: false,
        ..Default::default()
    };
    let fallback = layout_docx(
        &bytes,
        &config,
        &mut SfntShaper::default(),
        &mut Shapes,
        &mut default_fuel(),
    )
    .unwrap();
    assert_eq!(string(&fallback), "A");
}

#[test]
fn toc_collects_text_across_runs() {
    let body = r#"<w:p><w:fldSimple w:instr="TOC \u"><w:r><w:t>old</w:t></w:r></w:fldSimple></w:p><w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Chapter </w:t></w:r><w:r><w:t>one</w:t></w:r></w:p>"#;
    let r = run(body, "");
    assert_eq!(r.fields[0].state, FieldState::Live);
    assert!(r.fields[0].value.contains("Chapter one"), "{:?}", r.fields);
    assert!(r.fields[0].value.ends_with('1'));
}

#[test]
fn visible_text_alone_cannot_infer_paragraph_mark_height() {
    let first = |pr: &str| {
        format!(
            "<w:p><w:pPr>{pr}</w:pPr><w:r><w:t>body</w:t></w:r></w:p>{}",
            p("next")
        )
    };
    let normal = run(&first(""), "");
    let large = run(&first(r#"<w:rPr><w:sz w:val="48"/></w:rPr>"#), "");
    assert_eq!(string(&normal), string(&large));
    assert_eq!(normal.atoms[0].paint_digest, large.atoms[0].paint_digest);
    assert!(large.replay.lines[1].y_top_sp.0 - normal.replay.lines[1].y_top_sp.0 > 13 * PT);
}

#[test]
fn header_and_footer_use_shaped_text_and_preserve_field_neighbors() {
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h" Target="header1.xml" Type="{R}/header"/></Relationships>"#
    );
    let header = format!(
        r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:rPr><w:sz w:val="90"/></w:rPr><w:t>p</w:t></w:r><w:fldSimple w:instr="PAGE"><w:r><w:t>9</w:t></w:r></w:fldSimple><w:r><w:t>/</w:t></w:r><w:fldSimple w:instr="NUMPAGES"/></w:p></w:hdr>"#
    );
    let body = format!(
        r#"{}<w:sectPr><w:headerReference r:id="h"/></w:sectPr>"#,
        p("body")
    );
    let r = render(&doc(
        &body,
        "",
        &[
            ("word/_rels/document.xml.rels", &rels),
            ("word/header1.xml", &header),
        ],
    ));
    assert_eq!(string(&r), "p1/1body");
    assert!(r.atoms[0].bbox.height.0 > 45 * PT);
    assert!(r.replay.lines[0].y_top_sp.0 > 72 * PT);
}
