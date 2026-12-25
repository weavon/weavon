use super::*;

fn slide_xml(body: Vec<Block>) -> String {
    let doc = Pandoc {
        blocks: std::iter::once(header(1, "Title")).chain(body).collect(),
        ..Pandoc::default()
    };
    let deck = write(&doc, &WriterOptions::default(), &mut native()).unwrap();
    pptx_xml(&pptx_parts(&deck), "ppt/slides/slide1.xml").to_owned()
}

#[test]
fn text_of_one_style_is_one_run_and_keeps_only_valid_characters() {
    let xml = slide_xml(vec![Block::Para(vec![
        Inline::Str("1 < 2".into()),
        Inline::Space,
        Inline::Str("\u{fb01}\u{ffff}\u{e000}\u{1}\tend".into()),
        Inline::Strong(vec![Inline::Str("".into())]),
        Inline::Strong(vec![
            Inline::Str("\"R&D\"".into()),
            Inline::Str("'s".into()),
        ]),
        Inline::LineBreak,
        Inline::Str("\u{fffe}".into()),
    ])]);
    let texts: Vec<&str> = xml
        .split("<a:t>")
        .skip(1)
        .filter_map(|rest| rest.split("</a:t>").next())
        .collect();
    assert_eq!(
        texts,
        [
            "Title",
            "1 &lt; 2 \u{fb01}\u{e000}\tend",
            "&quot;R&amp;D&quot;&#39;s",
            "",
        ]
    );
}

#[test]
fn only_the_shape_with_math_asks_for_a_program_with_math() {
    let math = Inline::Math(weavon_ast::MathType::InlineMath, "x".into());
    let xml = slide_xml(vec![para("<a14:m>"), Block::Para(vec![math])]);
    let (before, choice) = xml.split_once("<mc:AlternateContent>").unwrap();
    assert!(before.contains("Title") && before.ends_with("</p:sp>"));
    assert!(choice.starts_with(r#"<mc:Choice Requires="a14"><p:sp>"#));
    assert!(choice.contains("&lt;a14:m&gt;") && choice.contains("<a14:m><m:oMath "));
    assert!(choice.contains("</p:sp></mc:Choice></mc:AlternateContent></p:spTree>"));
    assert!(!slide_xml(vec![para("<a14:m>")]).contains("AlternateContent"));
}
