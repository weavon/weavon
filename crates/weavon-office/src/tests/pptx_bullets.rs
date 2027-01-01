use super::*;

const NUMBER: &str = r#"<a:lvl1pPr><a:buAutoNum type="arabicPeriod"/></a:lvl1pPr>"#;
const BULLET: &str = r#"<a:lvl1pPr><a:buChar char="x"/></a:lvl1pPr>"#;

fn shape(place: &str, style: &str, paragraphs: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:nvPr>{place}</p:nvPr></p:nvSpPr><p:txBody><a:lstStyle>{style}</a:lstStyle>{paragraphs}</p:txBody></p:sp>"
    )
}

fn deck(slide: &str, layout: &str, body_style: &str) -> Vec<u8> {
    let names = format!(r#"xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}""#);
    let relation = |kind: &str, target: &str| {
        format!(
            r#"<Relationships xmlns="{RELS}"><Relationship Id="r1" Type="{R}/{kind}" Target="{target}"/></Relationships>"#
        )
    };
    zipped(&[
        (
            "ppt/presentation.xml",
            &format!(
                r#"<p:presentation {names}><p:sldIdLst><p:sldId r:id="r1"/></p:sldIdLst></p:presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            &relation("slide", "slides/slide1.xml"),
        ),
        (
            "ppt/slides/slide1.xml",
            &say!(
                "<p:sld {}><p:cSld><p:spTree>{}</p:spTree></p:cSld></p:sld>",
                names,
                slide
            ),
        ),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            &relation("slideLayout", "../slideLayouts/slideLayout1.xml"),
        ),
        (
            "ppt/slideLayouts/slideLayout1.xml",
            &say!(
                "<p:sldLayout {}><p:cSld><p:spTree>{}</p:spTree></p:cSld></p:sldLayout>",
                names,
                layout
            ),
        ),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            &relation("slideMaster", "../slideMasters/slideMaster1.xml"),
        ),
        (
            "ppt/slideMasters/slideMaster1.xml",
            &say!(
                "<p:sldMaster {}><p:txStyles><p:bodyStyle>{}</p:bodyStyle></p:txStyles></p:sldMaster>",
                names,
                body_style
            ),
        ),
    ])
}

fn line(properties: &str, text: &str) -> String {
    format!("<a:p>{properties}<a:r><a:t>{text}</a:t></a:r></a:p>")
}

fn compat_blocks(bytes: &[u8]) -> Vec<Block> {
    read("pptx", bytes, &mut Context::pure()).unwrap().blocks[1..].to_vec()
}

#[test]
fn compat_mode_inherits_a_bullet_from_the_nearest_style() {
    let numbered = |text| {
        Block::ordered_list(
            weavon_ast::ListAttributes {
                start: 1,
                style: weavon_ast::ListNumberStyle::Decimal,
                delim: weavon_ast::ListNumberDelim::Period,
            },
            vec![plain_item(text)],
        )
    };
    let body = r#"<p:ph idx="1"/>"#;
    let none = "<a:lvl1pPr><a:buNone/></a:lvl1pPr>";
    let cases = [
        (
            body,
            "",
            "",
            BULLET,
            Block::BulletList(vec![plain_item("a")]),
        ),
        (body, "", NUMBER, BULLET, numbered("a")),
        (body, none, NUMBER, BULLET, para("a")),
        (body, "", "", "", para("a")),
        ("", "", NUMBER, BULLET, para("a")),
        ("", NUMBER, "", "", numbered("a")),
        (r#"<p:ph type="ftr"/>"#, "", "", BULLET, para("a")),
    ];
    for (place, own, layout, master, expected) in cases {
        let slide = shape(place, own, &line("", "a"));
        let bytes = deck(&slide, &shape(body, layout, ""), master);
        assert_eq!(compat_blocks(&bytes), [expected], "{place} {own} {layout}");
    }
}

#[test]
fn compat_mode_puts_a_deeper_plain_paragraph_in_the_open_item() {
    let bullet = r#"<a:pPr><a:buChar char="x"/></a:pPr>"#;
    let deeper = r#"<a:pPr lvl="1"/>"#;
    let text = line(bullet, "a") + &line(deeper, "b") + &line(bullet, "c") + &line("", "d");
    let mut item = plain_item("a");
    item.push(para("b"));
    assert_eq!(
        compat_blocks(&deck(&shape("", "", &text), "", "")),
        [Block::BulletList(vec![item, plain_item("c")]), para("d")]
    );
}
