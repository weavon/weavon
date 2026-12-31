use super::*;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn kinds(part: &str) -> Vec<(NodeKind, &str, Option<usize>)> {
    let tree = scan_part(part.as_bytes()).unwrap();
    tree.nodes
        .iter()
        .map(|node| (node.kind, &part[node.range.clone()], node.enclosing_node))
        .collect()
}

#[test]
fn nodes_come_in_start_tag_order_with_their_nearest_parent() {
    let part = format!(
        r#"<w:document xmlns:w="{W}"><w:body><w:p/><w:tbl><w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#
    );
    assert_eq!(
        kinds(&part),
        vec![
            (NodeKind::Paragraph, "<w:p/>", None),
            (
                NodeKind::Table,
                "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
                None
            ),
            (
                NodeKind::Row,
                "<w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr>",
                Some(1)
            ),
            (
                NodeKind::Cell,
                "<w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc>",
                Some(2)
            ),
            (
                NodeKind::Paragraph,
                "<w:p><w:r><w:t>x</w:t></w:r></w:p>",
                Some(3)
            ),
        ]
    );
}

#[test]
fn content_and_name_ranges_bound_the_element() {
    let part = format!(r#"<w:body xmlns:w="{W}"><w:tc a="1">in</w:tc><w:tc/></w:body>"#);
    let tree = scan_part(part.as_bytes()).unwrap();
    let full = &tree.nodes[0];
    assert_eq!(&part[full.content.clone()], "in");
    assert_eq!(&part[full.name.clone()], "w:tc");
    let empty = &tree.nodes[1];
    assert_eq!(empty.content, empty.range.end..empty.range.end);
    assert_eq!(full.parent_element_start, empty.parent_element_start);
}

#[test]
fn fallback_deleted_and_moved_content_has_no_nodes() {
    let part = format!(
        concat!(
            r#"<w:body xmlns:w="{}" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">"#,
            "<mc:AlternateContent><mc:Choice><w:p/></mc:Choice><mc:Fallback><w:p/></mc:Fallback></mc:AlternateContent>",
            "<w:del><w:p/></w:del><w:moveFrom><w:p/></w:moveFrom><w:p/></w:body>"
        ),
        W
    );
    let tree = scan_part(part.as_bytes()).unwrap();
    assert_eq!(tree.paragraphs().count(), 2);
}

#[test]
fn elements_of_another_namespace_are_not_nodes() {
    let part = r#"<root xmlns:w="urn:other"><w:p/><x:p xmlns:x="http://purl.oclc.org/ooxml/wordprocessingml/main"/><p/></root>"#;
    let tree = scan_part(part.as_bytes()).unwrap();
    assert_eq!(tree.paragraphs().count(), 1);
    assert_eq!(
        &part[tree.nodes[0].range.clone()],
        r#"<x:p xmlns:x="http://purl.oclc.org/ooxml/wordprocessingml/main"/>"#
    );
}

#[test]
fn para_id_reads_eight_hex_digits_of_the_word_2010_namespace() {
    let part = concat!(
        r#"<w:body xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
        r#"xmlns:x="http://schemas.microsoft.com/office/word/2010/wordml">"#,
        r#"<w:p w14:paraId="000000A1"/><w:p x:paraId="7fffFFFF"/><w:p w14:paraId="A1"/>"#,
        r#"<w:p w14:paraId="0000000G"/><w:p paraId="000000A1"/><w:p/></w:body>"#
    );
    let tree = scan_part(part.as_bytes()).unwrap();
    let ids: Vec<_> = tree.paragraphs().map(|node| node.para_id).collect();
    assert_eq!(
        ids,
        vec![Some(0xA1), Some(0x7FFF_FFFF), None, None, None, None]
    );
}

#[test]
fn malformed_parts_are_errors_with_an_offset() {
    let mismatched = scan_part(b"<w:p><w:r></w:p>").unwrap_err();
    assert_eq!(mismatched.offset, 10);
    let unclosed = scan_part(b"<w:p><w:r/>").unwrap_err();
    assert_eq!(unclosed.offset, 0);
    let not_utf8 = scan_part(b"<w:p>\xff</w:p>").unwrap_err();
    assert_eq!(not_utf8.offset, 5);
    assert!(scan_part(b"<w:p a=1/>").is_err());
}

#[test]
fn ancestor_finds_the_nearest_node_of_a_kind() {
    let part = format!(
        r#"<w:tbl xmlns:w="{W}"><w:tr><w:tc><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl></w:tc></w:tr></w:tbl>"#
    );
    let tree = scan_part(part.as_bytes()).unwrap();
    let paragraph = tree.nodes.len() - 1;
    assert_eq!(tree.ancestor(paragraph, NodeKind::Row), Some(4));
    assert_eq!(tree.ancestor(4, NodeKind::Table), Some(3));
    assert_eq!(tree.ancestor(0, NodeKind::Row), None);
}

#[test]
fn markup_that_xml_forbids_is_an_error_at_its_offset() {
    let cases: [(&str, usize); 11] = [
        ("<w:p>\u{1}</w:p>", 5),
        ("<w:p>a & b</w:p>", 7),
        ("<w:p>a ]]> b</w:p>", 7),
        ("<w:p>&bogus;</w:p>", 5),
        ("<w:p>&#0;</w:p>", 5),
        (r#"<w:p a="<"/>"#, 8),
        (r#"<w:p a="&bogus;"/>"#, 8),
        ("<w:p/><w:p/>", 6),
        ("x<w:p/>", 0),
        ("<w:p/>&amp;", 6),
        ("", 0),
    ];
    for (part, offset) in cases {
        let error = scan_part(part.as_bytes()).unwrap_err();
        assert_eq!(error.offset, offset, "{part:?} {error:?}");
    }
    let spaced = "<?xml version=\"1.0\"?>\r\n<w:p/>\n<!-- end -->\n";
    assert!(scan_part(spaced.as_bytes()).is_ok());
}

#[test]
fn a_para_id_value_has_its_byte_range() {
    let part = concat!(
        r#"<w:p xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" "#,
        r#"w14:paraId='0000000A'/>"#
    );
    let tree = scan_part(part.as_bytes()).unwrap();
    let value = tree.nodes[0].para_id_value.clone().unwrap();
    assert_eq!(&part[value], "0000000A");
    assert_eq!(tree.nodes[0].para_id, Some(0xA));
}

#[test]
fn comment_range_matches_by_id_across_deleted_start_and_interleaved_comments() {
    let part = format!(
        concat!(
            r#"<w:body xmlns:w="{}"><w:p>"#,
            r#"<w:commentRangeStart w:id="1"/><w:r><w:t xml:space="preserve">alpha </w:t></w:r>"#,
            r#"<w:del w:id="9" w:author="QA" w:date="2026-01-01T00:00:00Z">"#,
            r#"<w:commentRangeStart w:id="2"/><w:r><w:delText>old </w:delText></w:r>"#,
            r#"</w:del>"#,
            r#"<w:commentRangeEnd w:id="2"/><w:r><w:commentReference w:id="2"/></w:r>"#,
            r#"<w:r><w:t xml:space="preserve">beta </w:t></w:r>"#,
            r#"<w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>"#,
            r#"<w:r><w:t>tail</w:t></w:r>"#,
            r#"</w:p></w:body>"#
        ),
        W
    );
    let tree = scan_part(part.as_bytes()).unwrap();
    let beta = part.find("beta ").unwrap();
    assert!(
        tree.check_review(beta..beta + 4, "word/document.xml")
            .is_err(),
        "beta is still inside enclosing comment 1"
    );
    let tail = part.find("tail").unwrap();
    assert!(
        tree.check_review(tail..tail + 4, "word/document.xml")
            .is_ok(),
        "tail is outside comment 1"
    );

    let interleaved = format!(
        concat!(
            r#"<w:body xmlns:w="{}"><w:p>"#,
            r#"<w:commentRangeStart w:id="1"/><w:r><w:t>a</w:t></w:r>"#,
            r#"<w:commentRangeStart w:id="2"/><w:r><w:t>b</w:t></w:r>"#,
            r#"<w:commentRangeEnd w:id="1"/><w:r><w:t>c</w:t></w:r>"#,
            r#"<w:commentRangeEnd w:id="2"/><w:r><w:t>d</w:t></w:r>"#,
            r#"</w:p></w:body>"#
        ),
        W
    );
    let tree = scan_part(interleaved.as_bytes()).unwrap();
    for needle in [">a<", ">b<", ">c<"] {
        let at = interleaved.find(needle).unwrap() + 1;
        assert!(
            tree.check_review(at..at + 1, "word/document.xml").is_err(),
            "{needle} must be protected"
        );
    }
    let d = interleaved.find(">d<").unwrap() + 1;
    assert!(tree.check_review(d..d + 1, "word/document.xml").is_ok());
}
