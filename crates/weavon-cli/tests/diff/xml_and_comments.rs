use super::{Work, attr_values, build_md_docx, read_part, replace_doc_xml, replace_parts};

#[test]
fn docx_diff_normalizes_xml_line_endings_and_attribute_references() {
    let work = Work::new("xml-eol-and-attr-refs");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let make_field = |instr: &str, raw_data: &str| {
        let field = format!(
            r#"<w:fldSimple w:instr="{instr}"><w:fldData>{raw_data}</w:fldData><w:r><w:t>1</w:t></w:r></w:fldSimple>"#
        );
        replace_doc_xml(&literal, |xml| {
            let start = xml.find("<w:r>").expect("run start");
            let end = xml[start..].find("</w:r>").expect("run end") + start + "</w:r>".len();
            format!("{}{field}{}", &xml[..start], &xml[end..])
        })
    };

    for (label, old_data, new_data, expect_change) in [
        ("raw-cr", "X\rY", "X&#13;Y", true),
        ("same-cr", "<![CDATA[X\rY]]>", "X&#13;Y", true),
        ("raw-crlf", "X\r\nY", "X&#10;Y", false),
        ("crlf", "<![CDATA[A\r\nB]]>", "A&#10;B", false),
    ] {
        let a = format!("{label}-a.docx");
        let b = format!("{label}-b.docx");
        let out = format!("{label}-out.docx");
        work.write(&a, &make_field("SEQ Figure", old_data));
        work.write(&b, &make_field("SEQ Figure", new_data));
        let (code, _, stderr) = work.run(&["diff", &a, &b, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let doc_xml = String::from_utf8(read_part(&work.read(&out), "word/document.xml")).unwrap();
        if expect_change {
            assert!(
                !doc_xml.contains("<w:fldSimple"),
                "{label}: differing parsed line ending must expand fldSimple: {doc_xml}"
            );
            assert!(
                doc_xml.contains("<w:del ") && doc_xml.contains("<w:ins "),
                "{label}: expected tracked del and ins revisions: {doc_xml}"
            );
            assert!(
                doc_xml.contains(&format!("<w:fldData>{old_data}</w:fldData>")),
                "{label}: deleted field data must preserve source XML: {doc_xml}"
            );
            assert!(
                doc_xml.contains(&format!("<w:fldData>{new_data}</w:fldData>")),
                "{label}: inserted field data must preserve source XML: {doc_xml}"
            );
        } else {
            assert!(
                doc_xml.contains("<w:fldSimple"),
                "{label}: equivalent XML line endings must keep fldSimple unchanged: {doc_xml}"
            );
            assert!(
                !doc_xml.contains("<w:del ") && !doc_xml.contains("<w:ins "),
                "{label}: equivalent XML line endings must emit zero revisions: {doc_xml}"
            );
        }
    }

    for (label, old_instr, new_instr) in [
        ("instr-attr", "SEQ Figure", "SEQ&#32;Figure"),
        (
            "instr-quote",
            "SEQ &quot;Figure&quot;",
            "SEQ &#34;Figure&#34;",
        ),
        (
            "instr-apos",
            "SEQ &apos;Figure&apos;",
            "SEQ &#39;Figure&#39;",
        ),
    ] {
        let a = format!("{label}-a.docx");
        let b = format!("{label}-b.docx");
        let out = format!("{label}-out.docx");
        let a_bytes = make_field(old_instr, "YQ==");
        work.write(&a, &a_bytes);
        work.write(&b, &make_field(new_instr, "YQ=="));
        let (code, _, stderr) = work.run(&["diff", &a, &b, "-t", "docx", "-o", &out]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let out_bytes = work.read(&out);
        assert_eq!(
            read_part(&out_bytes, "word/document.xml"),
            read_part(&a_bytes, "word/document.xml"),
            "{label}: equivalent attribute references in w:instr must keep document unchanged"
        );
    }

    let md =
        "1. One\n2. Two\n3. Three\n\nSee note.[^1]\n\n[^1]: Items\n\n    1. Red\n    2. Blue\n";
    build_md_docx(&work, md, "num-attr-base.docx");
    let num_base = work.read("num-attr-base.docx");
    let ft_1001 = String::from_utf8(read_part(&num_base, "word/footnotes.xml"))
        .unwrap()
        .replace(r#"w:val="1002""#, r#"w:val="1001""#);
    let num_a = replace_parts(&num_base, &[("word/footnotes.xml", ft_1001.as_bytes())]);
    let num_xml = String::from_utf8(read_part(&num_a, "word/numbering.xml")).unwrap();
    let (before, after) = num_xml
        .split_once(r#"w:abstractNumId="99411""#)
        .expect("abstractNumId 99411");
    let updated_num = format!(
        r#"{before}w:abstractNumId="99411"{}"#,
        after.replacen(
            r#"<w:lvlText w:val="%1.""#,
            r#"<w:lvlText w:val="&#37;1.""#,
            1
        )
    );
    assert_ne!(updated_num, num_xml, "num-attr fixture replacement");
    work.write("num-attr-a.docx", &num_a);
    work.write(
        "num-attr-b.docx",
        &replace_parts(&num_a, &[("word/numbering.xml", updated_num.as_bytes())]),
    );
    let (code, _, stderr) = work.run(&[
        "diff",
        "num-attr-a.docx",
        "num-attr-b.docx",
        "-t",
        "docx",
        "-o",
        "num-attr-out.docx",
    ]);
    assert_eq!(code, 0, "num-attr: {stderr}");
    let out_bytes = work.read("num-attr-out.docx");
    assert_eq!(
        read_part(&out_bytes, "word/document.xml"),
        read_part(&num_a, "word/document.xml"),
        "num-attr: equivalent attribute reference in numbering must not rewrite body lists"
    );
    assert_eq!(
        read_part(&out_bytes, "word/footnotes.xml"),
        read_part(&num_a, "word/footnotes.xml"),
        "num-attr: equivalent attribute reference in numbering must not rewrite footnote lists"
    );
    assert_eq!(
        read_part(&out_bytes, "word/numbering.xml"),
        read_part(&num_a, "word/numbering.xml"),
        "num-attr: equivalent attribute reference in numbering must not rewrite numbering.xml"
    );
}

#[test]
fn docx_diff_isolates_unchanged_comment_anchors_when_sibling_comment_moves() {
    let work = Work::new("comment-sibling-move");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");
    let base_doc = String::from_utf8(read_part(&literal, "word/document.xml")).unwrap();
    let base_comments = String::from_utf8(read_part(&literal, "word/comments.xml")).unwrap();
    let comments_open = base_comments
        .split(" />")
        .next()
        .expect("empty comments root");

    let make_doc = |comment5_raw: &str, move_comment8_to_charlie: bool, trailing_nl: bool| {
        let alpha = concat!(
            r#"<w:commentRangeStart w:id="5"/><w:r><w:t>Alpha</w:t></w:r>"#,
            r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r>"#,
        );
        let rest = if move_comment8_to_charlie {
            concat!(
                r#"<w:r><w:t>Bravo</w:t></w:r>"#,
                r#"<w:commentRangeStart w:id="8"/><w:r><w:t>Charlie</w:t></w:r>"#,
                r#"<w:commentRangeEnd w:id="8"/><w:r><w:commentReference w:id="8"/></w:r>"#,
            )
        } else {
            concat!(
                r#"<w:commentRangeStart w:id="8"/><w:r><w:t>Bravo</w:t></w:r>"#,
                r#"<w:commentRangeEnd w:id="8"/><w:r><w:commentReference w:id="8"/></w:r>"#,
                r#"<w:r><w:t>Charlie</w:t></w:r>"#,
            )
        };
        let start = base_doc.find("<w:r>").expect("run start");
        let end = base_doc[start..].find("</w:r>").expect("run end") + start + "</w:r>".len();
        let mut doc_xml = format!("{}{alpha}{rest}{}", &base_doc[..start], &base_doc[end..]);
        if trailing_nl {
            doc_xml.push('\n');
        }
        let cmt_xml = format!(
            concat!(
                r#"{open}>"#,
                r#"<w:comment w:id="5" w:author="Test"><w:p><w:r><w:t>{c5}</w:t></w:r></w:p></w:comment>"#,
                r#"<w:comment w:id="8" w:author="Test"><w:p><w:r><w:t>steady</w:t></w:r></w:p></w:comment>"#,
                r#"</w:comments>"#,
            ),
            open = comments_open,
            c5 = comment5_raw,
        );
        replace_parts(
            &literal,
            &[
                ("word/document.xml", doc_xml.as_bytes()),
                ("word/comments.xml", cmt_xml.as_bytes()),
            ],
        )
    };

    let a_bytes = make_doc("<![CDATA[red]]>", false, false);
    work.write("move-a.docx", &a_bytes);

    for (label, c5_new, expect_c5_edit) in [
        ("combo-together-move", "<![CDATA[blue]]>", true),
        ("combo-move-only", "<![CDATA[red]]>", false),
    ] {
        for (variant, trailing_nl) in [("bare", false), ("space", true)] {
            let b_name = format!("{label}-{variant}-b.docx");
            let out_name = format!("{label}-{variant}-out.docx");
            work.write(&b_name, &make_doc(c5_new, true, trailing_nl));

            let (code, _, stderr) = work.run(&[
                "diff",
                "move-a.docx",
                &b_name,
                "--date",
                "2026-12-31T00:00:00Z",
                "-t",
                "docx",
                "-o",
                &out_name,
            ]);
            assert_eq!(code, 0, "{label} {variant}: {stderr}");

            let out_bytes = work.read(&out_name);
            let out_doc = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
            let out_cmt = String::from_utf8(read_part(&out_bytes, "word/comments.xml")).unwrap();

            let alpha_anchor = concat!(
                r#"<w:commentRangeStart w:id="5"/><w:r><w:t>Alpha</w:t></w:r>"#,
                r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r>"#,
            );
            let alpha_pos = out_doc
                .find(alpha_anchor)
                .unwrap_or_else(|| panic!("{label} {variant}: Alpha anchor missing: {out_doc}"));
            let del_pos = out_doc
                .find("<w:del ")
                .unwrap_or_else(|| panic!("{label} {variant}: expected deletion: {out_doc}"));
            let ins_pos = out_doc
                .find("<w:ins ")
                .unwrap_or_else(|| panic!("{label} {variant}: expected insertion: {out_doc}"));
            assert!(
                alpha_pos + alpha_anchor.len() <= del_pos
                    && alpha_pos + alpha_anchor.len() <= ins_pos,
                "{label} {variant}: unchanged Alpha anchor must stay outside del/ins: {out_doc}"
            );
            assert_eq!(
                out_doc.matches("Alpha").count(),
                1,
                "{label} {variant}: Alpha must not be duplicated inside del/ins: {out_doc}"
            );
            assert_eq!(
                attr_values(&out_doc, "w:commentReference", "w:id"),
                vec!["5", "8", "10"],
                "{label} {variant}: expected comment refs 5, 8, and 10 only: {out_doc}"
            );
            assert_eq!(
                attr_values(&out_cmt, "w:comment", "w:id"),
                vec!["5", "8", "10"],
                "{label} {variant}: comments.xml must contain exactly comments 5, 8, 10: {out_cmt}"
            );
            if expect_c5_edit {
                assert!(
                    out_cmt.contains("<w:del ") && out_cmt.contains("<w:ins "),
                    "{label} {variant}: comment 5 edit must be tracked in comments.xml: {out_cmt}"
                );
            } else {
                assert!(
                    !out_cmt.contains("<w:del ") && !out_cmt.contains("<w:ins "),
                    "{label} {variant}: unchanged comment 5 must have no revisions: {out_cmt}"
                );
            }

            let (ac, acc_out, _) =
                work.run(&[&out_name, "--track-changes=accept", "-t", "markdown"]);
            let (bc, b_md, _) = work.run(&[&b_name, "--track-changes=accept", "-t", "markdown"]);
            assert_eq!((ac, bc), (0, 0));
            assert_eq!(acc_out, b_md, "{label} {variant}: accept view mismatch");

            let (rc, rej_out, _) =
                work.run(&[&out_name, "--track-changes=reject", "-t", "markdown"]);
            let (oc, a_md, _) =
                work.run(&["move-a.docx", "--track-changes=reject", "-t", "markdown"]);
            assert_eq!((rc, oc), (0, 0));
            assert_eq!(rej_out, a_md, "{label} {variant}: reject view mismatch");

            let (lc, all_out, _) = work.run(&[&out_name, "--track-changes=all", "-t", "markdown"]);
            assert_eq!(lc, 0);
            assert_eq!(
                all_out.matches("Alpha").count(),
                1,
                "{label} {variant}: --track-changes=all must show Alpha once with one comment: {all_out}"
            );
        }

        assert_eq!(
            read_part(
                &work.read(&format!("{label}-bare-out.docx")),
                "word/document.xml"
            ),
            read_part(
                &work.read(&format!("{label}-space-out.docx")),
                "word/document.xml"
            ),
            "{label}: trailing newline on document.xml must not change document diff output"
        );
        assert_eq!(
            read_part(
                &work.read(&format!("{label}-bare-out.docx")),
                "word/comments.xml"
            ),
            read_part(
                &work.read(&format!("{label}-space-out.docx")),
                "word/comments.xml"
            ),
            "{label}: trailing newline on document.xml must not change comments diff output"
        );
    }
}
