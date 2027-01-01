use super::*;

#[test]
fn native_ruby_keeps_the_base_text() {
    let bytes = docx(
        r#"<w:p><w:r><w:t>次は</w:t></w:r>
           <w:r><w:ruby>
             <w:rubyPr><w:rubyAlign w:val="center"/><w:hps w:val="12"/><w:hpsRaise w:val="22"/>
               <w:hpsBaseText w:val="20"/><w:lid w:val="ja-JP"/></w:rubyPr>
             <w:rt><w:r><w:t>とうきょう</w:t></w:r></w:rt>
             <w:rubyBase><w:r><w:t>東</w:t></w:r><w:r><w:t>京</w:t></w:r></w:rubyBase>
           </w:ruby></w:r><w:r><w:t>駅です。</w:t></w:r></w:p>"#,
        &Parts::default(),
    );
    let mut context = Context::pure();
    context.set_compat_mode(weavon_core::CompatMode::Native);
    let native =
        crate::oracle_dump::read_docx(&bytes, &ReaderOptions::default(), &mut context).unwrap();
    assert_eq!(native.blocks, [para("次は東京駅です。")]);
    assert_eq!(
        read_with(&bytes, &ReaderOptions::default()),
        [para("次は東京(とうきょう)駅です。")]
    );
}

#[test]
fn table_uses_tbl_grid_width_when_first_row_has_fewer_columns() {
    let body = concat!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/><w:gridCol w:w="1000"/></w:tblGrid>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:r><w:t>d</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    );
    let blocks = read(body, &Parts::default());
    let [Block::Table(table)] = blocks.as_slice() else {
        panic!("expected a single table, got {blocks:?}");
    };
    assert_eq!(table.col_specs.len(), 3);
    assert_eq!(table.bodies[0].body.len(), 2);
    assert_eq!(table.bodies[0].body[0].cells.len(), 3);
    assert_eq!(table.bodies[0].body[1].cells.len(), 3);
    assert!(table.bodies[0].body[0].cells[1].content.is_empty());
    assert_eq!(
        table.bodies[0].body[1].cells[2].content,
        [Block::Plain(vec![Inline::Str("d".into())])]
    );
}

#[test]
fn dir_and_bdo_wrap_inlines_with_dir_attribute() {
    let body = concat!(
        r#"<w:p><w:dir w:val="rtl"><w:r><w:t>abc</w:t></w:r></w:dir>"#,
        r#"<w:bdo w:val="ltr"><w:r><w:t>def</w:t></w:r></w:bdo>"#,
        r#"<w:dir w:val="auto"><w:r><w:t>plain</w:t></w:r></w:dir></w:p>"#,
    );
    let blocks = read(body, &Parts::default());
    assert_eq!(
        blocks,
        [Block::Para(vec![
            Inline::span(
                Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
                vec![Inline::Str("abc".into())],
            ),
            Inline::span(
                Attr::new("", vec![], vec![("dir".into(), "ltr".into())]),
                vec![Inline::Str("def".into())],
            ),
            Inline::Str("plain".into()),
        ])]
    );
}

#[test]
fn skipped_unknown_elements_report_skipped_content_with_preview() {
    let long = "a".repeat(45);
    let body = format!(
        r#"<w:p><w:foo><w:r><w:t>lost</w:t></w:r></w:foo><w:bar/><w:baz><w:r><w:t>{long}</w:t></w:r></w:baz><w:r><w:t>kept</w:t></w:r></w:p>"#
    );
    let bytes = docx(&body, &Parts::default());
    let mut context = Context::pure();
    context.state.verbosity = weavon_core::Verbosity::Info;
    let doc = crate::oracle_dump::read_docx(&bytes, &ReaderOptions::default(), &mut context)
        .expect("read docx");
    assert_eq!(doc.blocks, [para("kept")]);
    let rendered: Vec<String> = context
        .log()
        .iter()
        .map(|msg| msg.render().into_string())
        .collect();
    assert_eq!(
        rendered,
        vec![
            "[INFO] Skipped '<w:foo> containing \"lost\"' at word/document.xml line 1 column 1\n",
            "[INFO] Skipped '<w:baz> containing \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa...\"' at word/document.xml line 1 column 1\n",
        ]
    );
}

#[test]
fn unclosed_comment_start_reports_sorted_warnings() {
    let doc = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![
            Inline::span(
                Attr::new(
                    "",
                    vec!["comment-start".into()],
                    vec![("id".into(), "2".into())],
                ),
                vec![Inline::Str("c2".into())],
            ),
            Inline::span(
                Attr::new(
                    "",
                    vec!["comment-start".into()],
                    vec![("id".into(), "1".into())],
                ),
                vec![Inline::Str("c1".into())],
            ),
        ])],
    };
    let mut context = Context::pure();
    let _ = crate::writer("docx")
        .expect("docx writer")
        .write(&doc, &weavon_core::WriterOptions::default(), &mut context)
        .expect("write docx");
    let warnings: Vec<String> = context
        .log()
        .iter()
        .map(|msg| msg.render().into_string())
        .collect();
    assert_eq!(
        warnings,
        vec![
            "[WARNING] comment-start with id '1' has no corresponding comment-end.\n",
            "[WARNING] comment-start with id '2' has no corresponding comment-end.\n",
        ]
    );
}

fn read_math(body: &str) -> Vec<String> {
    read(body, &Parts::default())
        .into_iter()
        .filter_map(|block| match block {
            Block::Para(inlines) => inlines.into_iter().find_map(|inline| match inline {
                Inline::Math(_, tex) => Some(tex.into_string()),
                _ => None,
            }),
            _ => None,
        })
        .collect()
}

#[test]
fn omml_equations_preserve_roman_plain_runs_and_decimal_bases() {
    let body = concat!(
        r#"<w:p><m:oMath><m:r><m:t>m</m:t></m:r><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>=1</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>rad</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMathPara><m:oMath>"#,
        r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin&#x2061;</m:t></m:r><m:r><m:t>θ</m:t></m:r>"#,
        r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>=</m:t></m:r>"#,
        r#"<m:f><m:num><m:d><m:e><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>550×</m:t></m:r>"#,
        r#"<m:sSup><m:e><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>10</m:t></m:r></m:e>"#,
        r#"<m:sup><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>-6</m:t></m:r></m:sup></m:sSup>"#,
        r#"<m:r><m:rPr><m:nor/></m:rPr><m:t xml:space="preserve"> </m:t></m:r>"#,
        r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>mm</m:t></m:r></m:e></m:d></m:num>"#,
        r#"<m:den><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>2.5</m:t></m:r>"#,
        r#"<m:r><m:rPr><m:nor/></m:rPr><m:t xml:space="preserve"> </m:t></m:r>"#,
        r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>mm</m:t></m:r></m:den></m:f>"#,
        r#"</m:oMath></m:oMathPara></w:p>"#,
        r#"<w:p><m:oMathPara><m:oMath>"#,
        r#"<m:f><m:num><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>1</m:t></m:r></m:num>"#,
        r#"<m:den><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin&#x2061;</m:t></m:r>"#,
        r#"<m:sSup><m:e><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>45.0</m:t></m:r></m:e>"#,
        r#"<m:sup><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>∘</m:t></m:r></m:sup></m:sSup></m:den></m:f>"#,
        r#"</m:oMath></m:oMathPara></w:p>"#,
    );
    assert_eq!(
        read_math(body),
        vec![
            "m = 1",
            "\\mathrm{rad}",
            "\\mathrm{sin}\\theta = \\frac{\\left( 550 \\times 10^{- 6}\\text{ }\\mathrm{m}\\mathrm{m} \\right)}{2.5\\text{ }\\mathrm{mm}}",
            "\\frac{1}{\\mathrm{sin}45.0^{\\circ}}",
        ]
    );
}

#[test]
fn omml_equations_match_pandoc_315_structures_and_styles() {
    let body = concat!(
        r#"<w:p><m:oMath><m:sPre><m:sub><m:r><m:t>1</m:t></m:r></m:sub><m:sup><m:r><m:t>2</m:t></m:r></m:sup><m:e><m:r><m:t>X</m:t></m:r></m:e></m:sPre></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:d><m:dPr><m:begChr m:val="{"/><m:endChr m:val=""/></m:dPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:d><m:dPr><m:begChr m:val=""/><m:endChr m:val=""/></m:dPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:d><m:dPr><m:begChr m:val="/"/><m:endChr m:val="\"/></m:dPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:d></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:d><m:dPr><m:sepChr m:val=""/></m:dPr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:e><m:r><m:t>a</m:t></m:r></m:e></m:d></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:nary><m:naryPr><m:chr m:val="∮"/><m:subHide m:val="1"/><m:supHide m:val="1"/></m:naryPr><m:sub/><m:sup/><m:e><m:r><m:t>F</m:t></m:r></m:e></m:nary></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:nary><m:e><m:r><m:t>x</m:t></m:r></m:e></m:nary></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:rad><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:groupChr><m:e><m:r><m:t>a+b</m:t></m:r></m:e></m:groupChr></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:groupChr><m:groupChrPr><m:pos m:val="top"/></m:groupChrPr><m:e><m:r><m:t>a+b</m:t></m:r></m:e></m:groupChr></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:rPr><m:sty m:val="i"/><m:scr m:val="script"/></m:rPr><m:t>x</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:rPr><m:sty m:val="b"/><m:scr m:val="double-struck"/></m:rPr><m:t>x</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:rPr><m:nor/></m:rPr><m:t>~x</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:rPr><m:nor/></m:rPr><m:t>a&#x2009;b</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:rPr><m:nor/></m:rPr><m:t>a&#x2007;b</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:r><m:rPr><m:nor/></m:rPr><m:t>a&#x202F;b</m:t></m:r></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:sSup><m:e><m:r><m:t>&#x2061;</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath></w:p>"#,
        r#"<w:p><m:oMath><m:eqArr><m:e><m:r><m:t>a</m:t></m:r><m:r><m:rPr><m:sty m:val="b"/></m:rPr><m:t>&amp;</m:t></m:r><m:r><m:t>b</m:t></m:r></m:e></m:eqArr></m:oMath></w:p>"#,
    );
    assert_eq!(
        read_math(body),
        vec![
            "{}_{1}^{2}X",
            "\\left\\{ x \\right.",
            "x",
            "\\left/ x \\right\\backslash",
            "(xa)",
            "\\oint F",
            "\\int x",
            "\\sqrt{x}",
            "\\underbrace{a + b}",
            "\\overbrace{a + b}",
            "\\mathcal{x}",
            "\\mathbb{x}",
            "\\text{\\textasciitilde{}x}",
            "\\text{a\\,b}",
            "\\text{a\\enspace{}b}",
            "\\text{a\\,b}",
            "{}^{2}",
            "\\begin{aligned}\na & b\n\\end{aligned}",
        ]
    );
}
