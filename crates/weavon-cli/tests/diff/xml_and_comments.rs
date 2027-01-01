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
            let ref_ids = attr_values(&out_doc, "w:commentReference", "w:id");
            let def_ids = attr_values(&out_cmt, "w:comment", "w:id");
            assert_eq!(
                ref_ids.len(),
                3,
                "{label} {variant}: expected 3 comment refs (5, 8, and one fresh id): {out_doc}"
            );
            assert_eq!(
                &ref_ids[..2],
                &["5", "8"],
                "{label} {variant}: expected comment refs 5 and 8 first: {out_doc}"
            );
            assert_ne!(
                ref_ids[2], "5",
                "{label} {variant}: fresh id must not duplicate 5: {out_doc}"
            );
            assert_ne!(
                ref_ids[2], "8",
                "{label} {variant}: fresh id must not duplicate 8: {out_doc}"
            );
            assert_eq!(
                def_ids, ref_ids,
                "{label} {variant}: comments.xml ids must match commentReference ids: {out_cmt}"
            );
            for tag in ["w:commentRangeStart", "w:commentRangeEnd"] {
                let mut tag_ids = attr_values(&out_doc, tag, "w:id");
                let mut expected_ids = def_ids.clone();
                tag_ids.sort();
                expected_ids.sort();
                assert_eq!(
                    tag_ids, expected_ids,
                    "{label} {variant}: {tag} ids must match comments.xml: {out_doc}"
                );
            }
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

#[test]
fn docx_diff_tracks_nested_and_overlapping_comment_moves_without_duplicating_unchanged_comments() {
    let work = Work::new("comment-nested-overlap");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");
    let base_doc = String::from_utf8(read_part(&literal, "word/document.xml")).unwrap();
    let base_comments = String::from_utf8(read_part(&literal, "word/comments.xml")).unwrap();
    let base_rels = String::from_utf8(read_part(&literal, "word/_rels/document.xml.rels")).unwrap();
    let comments_open = base_comments
        .split(" />")
        .next()
        .expect("empty comments root");

    let run = |t: &str| format!("<w:r><w:t>{t}</w:t></w:r>");
    let start = |id: &str| format!(r#"<w:commentRangeStart w:id="{id}"/>"#);
    let end = |id: &str| {
        format!(r#"<w:commentRangeEnd w:id="{id}"/><w:r><w:commentReference w:id="{id}"/></w:r>"#)
    };
    let (a, b, c, d) = (run("Alpha"), run("Bravo"), run("Charlie"), run("Delta"));
    let (s5, e5, s8, e8) = (start("5"), end("5"), start("8"), end("8"));
    let link = format!(r#"<w:hyperlink r:id="rId88">{}</w:hyperlink>"#, run("Link"));
    let fld = r#"<w:fldSimple w:instr="SEQ Figure"><w:fldData>YQ==</w:fldData><w:r><w:t>1</w:t></w:r></w:fldSimple>"#;

    let make_doc = |inner: &str, c5_raw: &str| {
        let r_start = base_doc.find("<w:r>").expect("run start");
        let r_end = base_doc[r_start..].find("</w:r>").expect("run end") + r_start + "</w:r>".len();
        let doc_xml = format!("{}{inner}{}", &base_doc[..r_start], &base_doc[r_end..]);
        let cmt_xml = format!(
            concat!(
                r#"{open}>"#,
                r#"<w:comment w:id="5" w:author="Test"><w:p><w:r><w:t>{c5}</w:t></w:r></w:p></w:comment>"#,
                r#"<w:comment w:id="8" w:author="Test"><w:p><w:r><w:t>steady</w:t></w:r></w:p></w:comment>"#,
                r#"</w:comments>"#,
            ),
            open = comments_open,
            c5 = c5_raw,
        );
        let rels_xml = if inner.contains("rId88") {
            base_rels.replace(
                "</Relationships>",
                r#"<Relationship Id="rId88" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#,
            )
        } else {
            base_rels.clone()
        };
        replace_parts(
            &literal,
            &[
                ("word/document.xml", doc_xml.as_bytes()),
                ("word/comments.xml", cmt_xml.as_bytes()),
                ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
            ],
        )
    };

    let cases = [
        (
            "nested",
            format!("{s5}{a}{s8}{b}{e8}{c}{d}{e5}"),
            format!("{s5}{a}{b}{s8}{c}{e8}{d}{e5}"),
            true,
        ),
        (
            "noeditnested",
            format!("{s5}{a}{s8}{b}{e8}{c}{d}{e5}"),
            format!("{s5}{a}{b}{s8}{c}{e8}{d}{e5}"),
            false,
        ),
        (
            "overlap",
            format!("{s5}{a}{s8}{b}{e5}{c}{e8}{d}"),
            format!("{s5}{a}{s8}{b}{e5}{c}{d}{e8}"),
            true,
        ),
        (
            "outermoves",
            format!("{s8}{a}{s5}{b}{e5}{c}{e8}{d}"),
            format!("{a}{s8}{s5}{b}{e5}{c}{d}{e8}"),
            true,
        ),
        (
            "nested-link",
            format!("{s5}{a}{s8}{b}{e8}{link}{c}{d}{e5}"),
            format!("{s5}{a}{b}{link}{s8}{c}{e8}{d}{e5}"),
            true,
        ),
        (
            "nested-field",
            format!("{s5}{a}{s8}{b}{e8}{fld}{c}{d}{e5}"),
            format!("{s5}{a}{b}{fld}{s8}{c}{e8}{d}{e5}"),
            true,
        ),
    ];

    for (label, old_inner, new_inner, edit_c5) in cases {
        let a_name = format!("{label}-a.docx");
        let b_name = format!("{label}-b.docx");
        let o_name = format!("{label}-out.docx");
        work.write(&a_name, &make_doc(&old_inner, "<![CDATA[red]]>"));
        work.write(
            &b_name,
            &make_doc(
                &new_inner,
                if edit_c5 {
                    "<![CDATA[blue]]>"
                } else {
                    "<![CDATA[red]]>"
                },
            ),
        );
        let (code, _, stderr) = work.run(&[
            "diff",
            &a_name,
            &b_name,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_name,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let out_bytes = work.read(&o_name);
        let out_doc = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
        let out_cmt = String::from_utf8(read_part(&out_bytes, "word/comments.xml")).unwrap();

        assert!(
            out_doc.contains("<w:del ") && out_doc.contains("<w:ins "),
            "{label}: inner/overlapping comment move must emit tracked del and ins: {out_doc}"
        );

        let mut def_ids = attr_values(&out_cmt, "w:comment", "w:id");
        def_ids.sort();
        assert_eq!(
            def_ids.len(),
            3,
            "{label}: comment 5 must not be duplicated in comments.xml: {out_cmt}"
        );
        assert!(
            def_ids.iter().any(|id| id == "5") && def_ids.iter().any(|id| id == "8"),
            "{label}: comments 5 and 8 must remain defined: {out_cmt}"
        );
        let fresh_count = def_ids
            .iter()
            .filter(|id| id.as_str() != "5" && id.as_str() != "8")
            .count();
        assert_eq!(
            fresh_count, 1,
            "{label}: expected exactly one fresh remapped comment id: {out_cmt}"
        );
        for tag in [
            "w:commentRangeStart",
            "w:commentRangeEnd",
            "w:commentReference",
        ] {
            let mut ids = attr_values(&out_doc, tag, "w:id");
            ids.sort();
            assert_eq!(ids, def_ids, "{label}: {tag} ids mismatch: {out_doc}");
        }

        let mut depth_rev = 0usize;
        for chunk in out_doc.split('<').skip(1) {
            if chunk.starts_with("w:del ") || chunk.starts_with("w:ins ") {
                depth_rev += 1;
            } else if chunk.starts_with("/w:del>") || chunk.starts_with("/w:ins>") {
                depth_rev = depth_rev.saturating_sub(1);
            } else if depth_rev > 0
                && (chunk.starts_with("w:commentRangeStart ")
                    || chunk.starts_with("w:commentRangeEnd ")
                    || chunk.starts_with("w:commentReference "))
            {
                assert!(
                    !chunk.contains(r#"w:id="5""#),
                    "{label}: unchanged comment 5 marker must stay outside del/ins: {out_doc}"
                );
            }
        }

        if edit_c5 {
            assert!(
                out_cmt.contains("<w:del ") && out_cmt.contains("<w:ins "),
                "{label}: comment 5 text edit must stay tracked: {out_cmt}"
            );
        } else {
            assert!(
                !out_cmt.contains("<w:del ") && !out_cmt.contains("<w:ins "),
                "{label}: unedited comment 5 must have no revisions: {out_cmt}"
            );
        }

        let (ac, acc_md, _) = work.run(&[&o_name, "--track-changes=accept", "-t", "markdown"]);
        let (bc, b_md, _) = work.run(&[&b_name, "--track-changes=accept", "-t", "markdown"]);
        assert_eq!((ac, bc), (0, 0), "{label}: accept reader");
        assert_eq!(acc_md, b_md, "{label}: accept view mismatch");

        let (rc, rej_md, _) = work.run(&[&o_name, "--track-changes=reject", "-t", "markdown"]);
        let (oc, a_md, _) = work.run(&[&a_name, "--track-changes=reject", "-t", "markdown"]);
        assert_eq!((rc, oc), (0, 0), "{label}: reject reader");
        assert_eq!(rej_md, a_md, "{label}: reject view mismatch");
    }
}

#[test]
fn docx_diff_handles_paragraph_cdata_and_cr_equivalence() {
    let work = Work::new("para-cdata-cr");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let make_para = |raw_t: &str| {
        replace_doc_xml(&literal, |xml| {
            xml.replacen(">1</w:t>", &format!(">{raw_t}</w:t>"), 1)
        })
    };

    for (label, old_t, new_t, expect_change) in [
        ("p-crlf", "<![CDATA[X\r\nY]]>", "X&#10;Y", false),
        ("p-real", "<![CDATA[X\r]]>&#10;Y", "X&#xD;&#10;Y", true),
        ("p-cr", "X\rY", "X&#13;Y", true),
    ] {
        let a_name = format!("{label}-a.docx");
        let b_name = format!("{label}-b.docx");
        let o_name = format!("{label}-out.docx");
        let a_bytes = make_para(old_t);
        work.write(&a_name, &a_bytes);
        work.write(&b_name, &make_para(new_t));

        let (code, _, stderr) = work.run(&[
            "diff",
            &a_name,
            &b_name,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_name,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let out_doc =
            String::from_utf8(read_part(&work.read(&o_name), "word/document.xml")).unwrap();
        assert!(
            !out_doc.contains("<w:br"),
            "{label}: paragraph text line endings must not emit w:br: {out_doc}"
        );
        if expect_change {
            assert!(
                out_doc.contains("<w:del ") && out_doc.contains("<w:ins "),
                "{label}: distinct parsed line endings must emit tracked del and ins: {out_doc}"
            );
            assert!(
                out_doc.contains("&#13;"),
                "{label}: inserted carriage return must be escaped as &#13;: {out_doc}"
            );
        } else {
            assert_eq!(
                read_part(&work.read(&o_name), "word/document.xml"),
                read_part(&a_bytes, "word/document.xml"),
                "{label}: canonical-equal CDATA must produce zero revisions"
            );
        }

        let (ac, acc_md, _) = work.run(&[&o_name, "--track-changes=accept", "-t", "markdown"]);
        let (bc, b_md, _) = work.run(&[&b_name, "--track-changes=accept", "-t", "markdown"]);
        assert_eq!((ac, bc), (0, 0));
        assert_eq!(acc_md, b_md, "{label}: accept view mismatch");

        let (rc, rej_md, _) = work.run(&[&o_name, "--track-changes=reject", "-t", "markdown"]);
        let (oc, a_md, _) = work.run(&[&a_name, "--track-changes=reject", "-t", "markdown"]);
        assert_eq!((rc, oc), (0, 0));
        assert_eq!(rej_md, a_md, "{label}: reject view mismatch");
    }
}

#[test]
fn docx_diff_decodes_tracked_simple_field_instruction_attributes() {
    let work = Work::new("field-instr-attr");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let make_field = |instr: &str| {
        let field = format!(
            r#"<w:fldSimple w:instr="{instr}"><w:fldData>YQ==</w:fldData><w:r><w:t>1</w:t></w:r></w:fldSimple>"#
        );
        replace_doc_xml(&literal, |xml| {
            let start = xml.find("<w:r>").expect("run start");
            let end = xml[start..].find("</w:r>").expect("run end") + start + "</w:r>".len();
            format!("{}{field}{}", &xml[..start], &xml[end..])
        })
    };

    for (label, old_sep, new_sep, expect_old, expect_new) in [
        (
            "attr-ref-tab",
            "\t",
            "&#9;",
            Some("SEQ Figure"),
            Some("SEQ\tFigure"),
        ),
        (
            "attr-ref-lf",
            "\r\n",
            "&#10;",
            Some("SEQ Figure"),
            Some("SEQ\nFigure"),
        ),
        (
            "attr-ref-d",
            "\r",
            "&#xD;",
            Some("SEQ Figure"),
            Some("SEQ\rFigure"),
        ),
        (
            "attr-ref10",
            "&#xD;",
            "&#10;",
            Some("SEQ\rFigure"),
            Some("SEQ\nFigure"),
        ),
        (
            "attr-literal",
            "&amp;#13;",
            "&#13;",
            Some("SEQ&#13;Figure"),
            Some("SEQ\rFigure"),
        ),
        ("attr-tab", "\t", " ", None, None),
        ("attr-lf", "\n", " ", None, None),
        ("attr-cr", "\r", " ", None, None),
        ("attr-crlf", "\r\n", " ", None, None),
        ("attr-ref-cr", "&#xD;", "&#13;", None, None),
        ("attr-amp", "&amp;", "&#38;", None, None),
        ("attr-unicode", "é", "&#xe9;", None, None),
    ] {
        let a_name = format!("{label}-a.docx");
        let b_name = format!("{label}-b.docx");
        let o_name = format!("{label}-out.docx");
        let a_bytes = make_field(&format!("SEQ{old_sep}Figure"));
        work.write(&a_name, &a_bytes);
        work.write(&b_name, &make_field(&format!("SEQ{new_sep}Figure")));

        let (code, _, stderr) = work.run(&[
            "diff",
            &a_name,
            &b_name,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_name,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let out_bytes = work.read(&o_name);
        let out_doc_bytes = read_part(&out_bytes, "word/document.xml");
        let out_doc = String::from_utf8(out_doc_bytes.clone()).unwrap();
        match (expect_old, expect_new) {
            (Some(exp_del), Some(exp_ins)) => {
                let parsed = weavon_archive::xml::parse(
                    &out_doc,
                    &weavon_archive::xml::XmlLimits::default(),
                    weavon_archive::xml::XmlOptions::default(),
                )
                .unwrap();
                let mut found = Vec::new();
                let mut stack = vec![&parsed.root];
                while let Some(el) = stack.pop() {
                    if matches!(el.name.local.as_str(), "delInstrText" | "instrText") {
                        found.push((el.name.local.as_str().to_owned(), el.text().to_string()));
                    }
                    for child in el.elements().collect::<Vec<_>>().into_iter().rev() {
                        stack.push(child);
                    }
                }
                assert_eq!(
                    found,
                    vec![
                        ("delInstrText".to_owned(), exp_del.to_owned()),
                        ("instrText".to_owned(), exp_ins.to_owned()),
                    ],
                    "{label}: tracked field instruction values mismatch: {out_doc}"
                );
            }
            _ => {
                assert_eq!(
                    out_doc_bytes,
                    read_part(&a_bytes, "word/document.xml"),
                    "{label}: canonical-equal w:instr must keep document unchanged"
                );
            }
        }
    }
}

#[test]
fn docx_diff_treats_equivalent_empty_field_data_as_unchanged() {
    let work = Work::new("empty-fld-data");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let make_field = |fld_data: &str| {
        let field = format!(
            r#"<w:fldSimple w:instr="SEQ Figure">{fld_data}<w:r><w:t>1</w:t></w:r></w:fldSimple>"#
        );
        replace_doc_xml(&literal, |xml| {
            let start = xml.find("<w:r>").expect("run start");
            let end = xml[start..].find("</w:r>").expect("run end") + start + "</w:r>".len();
            format!("{}{field}{}", &xml[..start], &xml[end..])
        })
    };

    for (label, old_data, new_data, expect_change) in [
        (
            "empty-tag",
            "<w:fldData/>",
            "<w:fldData></w:fldData>",
            false,
        ),
        (
            "empty-cd",
            "<w:fldData/>",
            "<w:fldData><![CDATA[]]></w:fldData>",
            false,
        ),
        (
            "empty-value",
            "<w:fldData/>",
            "<w:fldData>A</w:fldData>",
            true,
        ),
    ] {
        let a_name = format!("{label}-a.docx");
        let b_name = format!("{label}-b.docx");
        let o_name = format!("{label}-out.docx");
        let a_bytes = make_field(old_data);
        work.write(&a_name, &a_bytes);
        work.write(&b_name, &make_field(new_data));

        let (code, _, stderr) = work.run(&[
            "diff",
            &a_name,
            &b_name,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_name,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let out_doc_bytes = read_part(&work.read(&o_name), "word/document.xml");
        let out_doc = String::from_utf8(out_doc_bytes.clone()).unwrap();
        if expect_change {
            assert!(
                out_doc.contains("<w:del ") && out_doc.contains("<w:ins "),
                "{label}: non-empty field data change must emit revisions: {out_doc}"
            );
            assert!(
                out_doc.contains("<w:fldData/>") && out_doc.contains("<w:fldData>A</w:fldData>"),
                "{label}: expected old empty and new value fldData: {out_doc}"
            );
        } else {
            assert_eq!(
                out_doc_bytes,
                read_part(&a_bytes, "word/document.xml"),
                "{label}: equivalent empty fldData must keep document unchanged: {out_doc}"
            );
        }
    }
}
