use super::*;

const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";

fn smartart_pptx(title: Option<&str>, items: &[&str]) -> Vec<u8> {
    let text = |text: &str| {
        format!(r#"<dgm:t><a:bodyPr /><a:p><a:r><a:t>{text}</a:t></a:r></a:p></dgm:t>"#)
    };
    let mut points = format!(
        r#"<dgm:pt modelId="0" type="doc" /><dgm:pt modelId="1">{}</dgm:pt>"#,
        title.map(text).unwrap_or_default()
    );
    let mut edges = String::from(r#"<dgm:cxn modelId="e1" srcId="0" destId="1" />"#);
    for (index, item) in items.iter().enumerate() {
        let id = index + 2;
        write!(points, r#"<dgm:pt modelId="{id}">{}</dgm:pt>"#, text(item)).unwrap();
        write!(
            edges,
            r#"<dgm:cxn modelId="e{id}" srcId="1" destId="{id}" />"#
        )
        .unwrap();
    }
    zipped(&[
        (
            "ppt/presentation.xml",
            &format!(
                r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId r:id="slide" /></p:sldIdLst></p:presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            &format!(
                r#"<Relationships xmlns="{RELS}"><Relationship Id="slide" Type="{R}/slide" Target="slides/slide1.xml" /></Relationships>"#
            ),
        ),
        (
            "ppt/slides/slide1.xml",
            &format!(
                r#"<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"><p:cSld><p:spTree><p:graphicFrame><a:graphic><a:graphicData><dgm:relIds xmlns:dgm="{DGM}" r:dm="data" r:lo="layout" /></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>"#
            ),
        ),
        (
            "ppt/slides/_rels/slide1.xml.rels",
            &format!(
                r#"<Relationships xmlns="{RELS}"><Relationship Id="data" Type="{R}/diagramData" Target="../diagrams/data1.xml" /><Relationship Id="layout" Type="{R}/diagramLayout" Target="../diagrams/layout1.xml" /></Relationships>"#
            ),
        ),
        (
            "ppt/diagrams/data1.xml",
            &format!(
                r#"<dgm:dataModel xmlns:dgm="{DGM}" xmlns:a="{A}"><dgm:ptLst>{points}</dgm:ptLst><dgm:cxnLst>{edges}</dgm:cxnLst></dgm:dataModel>"#
            ),
        ),
        (
            "ppt/diagrams/layout1.xml",
            &format!(
                r#"<dgm:layoutDef xmlns:dgm="{DGM}" uniqueId="urn:microsoft.com/office/officeart/2005/8/layout/vList2" />"#
            ),
        ),
    ])
}

fn smartart(blocks: Vec<Block>) -> Vec<Block> {
    vec![
        compat_untitled_slide_heading(),
        Block::div(
            Attr::new(
                "",
                vec!["smartart".into(), "vList2".into()],
                vec![("layout".into(), "vList2".into())],
            ),
            blocks,
        ),
    ]
}

#[test]
fn smartart_text_splits_into_words_at_ascii_white_space() {
    let bytes = smartart_pptx(
        Some(" Big  title "),
        &["and yet\tagain", "a\u{a0}b", "   ", "one"],
    );
    let doc = read("pptx", &bytes, &mut Context::pure()).unwrap();
    assert_eq!(
        doc.blocks,
        smartart(vec![
            Block::Para(vec![Inline::Strong(words("Big title"))]),
            Block::BulletList(vec![
                plain_item("and yet again"),
                plain_item("a\u{a0}b"),
                plain_item("one"),
            ]),
        ])
    );
}

#[test]
fn smartart_group_without_title_words_is_dropped() {
    for title in [None, Some("  ")] {
        let doc = read("pptx", &smartart_pptx(title, &["x"]), &mut Context::pure()).unwrap();
        assert_eq!(doc.blocks, smartart(Vec::new()), "title {title:?}");
    }
}
