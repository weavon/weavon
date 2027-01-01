use std::collections::BTreeMap;

use weavon_archive::xml::{XmlElement, XmlLimits, XmlNode, XmlOptions, parse};

use super::{Work, attr_values, build_md_docx, read_md, read_part, replace_doc_xml, replace_parts};

fn projected_comments(
    doc_xml: &str,
    cmt_xml: &str,
    accept: bool,
) -> (String, Vec<(usize, usize, String, String)>) {
    let doc =
        parse(doc_xml, &XmlLimits::default(), XmlOptions::default()).expect("parse document.xml");
    let cmt =
        parse(cmt_xml, &XmlLimits::default(), XmlOptions::default()).expect("parse comments.xml");

    let mut defs: BTreeMap<String, String> = BTreeMap::new();
    for el in cmt.root.elements() {
        if el.name.local.as_str() == "comment"
            && let Some(id) = el.attr_local("id")
        {
            let mut body = String::new();
            collect_visible_text(el, accept, &mut body);
            defs.insert(id.to_owned(), body);
        }
    }

    let mut text = String::new();
    let mut starts: BTreeMap<String, usize> = BTreeMap::new();
    let mut ends: BTreeMap<String, usize> = BTreeMap::new();
    let mut refs: Vec<String> = Vec::new();
    walk_projected(
        &doc.root,
        accept,
        &mut text,
        &mut starts,
        &mut ends,
        &mut refs,
    );

    let mut start_ids: Vec<String> = starts.keys().cloned().collect();
    let mut end_ids: Vec<String> = ends.keys().cloned().collect();
    start_ids.sort();
    end_ids.sort();
    refs.sort();
    assert_eq!(
        start_ids, end_ids,
        "projected start ids {start_ids:?} != end ids {end_ids:?} (accept={accept})\n{doc_xml}"
    );
    assert_eq!(
        start_ids, refs,
        "projected start ids {start_ids:?} != ref ids {refs:?} (accept={accept})\n{doc_xml}"
    );

    let mut spans = Vec::new();
    for id in &start_ids {
        let s = starts[id];
        let e = ends[id];
        assert!(s <= e, "comment {id} ends before it starts: {s}..{e}");
        assert!(
            defs.contains_key(id),
            "comment {id} missing from comments.xml: {cmt_xml}"
        );
        let body = defs[id].clone();
        spans.push((s, e, text[s..e].to_owned(), body));
    }
    spans.sort();
    (text, spans)
}

fn collect_visible_text(el: &XmlElement, accept: bool, out: &mut String) {
    let skip = if accept { "del" } else { "ins" };
    if el.name.local.as_str() == skip {
        return;
    }
    if matches!(el.name.local.as_str(), "t" | "delText") {
        for child in &el.children {
            if let XmlNode::Text(s) = child {
                out.push_str(s);
            }
        }
        return;
    }
    for child in el.elements() {
        collect_visible_text(child, accept, out);
    }
}

fn walk_projected(
    el: &XmlElement,
    accept: bool,
    text: &mut String,
    starts: &mut BTreeMap<String, usize>,
    ends: &mut BTreeMap<String, usize>,
    refs: &mut Vec<String>,
) {
    let skip = if accept { "del" } else { "ins" };
    let loc = el.name.local.as_str();
    if loc == skip {
        return;
    }
    match loc {
        "t" | "delText" => {
            for child in &el.children {
                if let XmlNode::Text(s) = child {
                    text.push_str(s);
                }
            }
            return;
        }
        "drawing" => {
            text.push('◆');
            return;
        }
        "commentRangeStart" => {
            if let Some(id) = el.attr_local("id") {
                assert!(
                    starts.insert(id.to_owned(), text.len()).is_none(),
                    "duplicate commentRangeStart id={id} (accept={accept})"
                );
            }
            return;
        }
        "commentRangeEnd" => {
            if let Some(id) = el.attr_local("id") {
                assert!(
                    starts.contains_key(id),
                    "commentRangeEnd before start id={id} (accept={accept})"
                );
                assert!(
                    ends.insert(id.to_owned(), text.len()).is_none(),
                    "duplicate commentRangeEnd id={id} (accept={accept})"
                );
            }
            return;
        }
        "commentReference" => {
            if let Some(id) = el.attr_local("id") {
                refs.push(id.to_owned());
            }
            return;
        }
        _ => {}
    }
    for child in el.elements() {
        walk_projected(child, accept, text, starts, ends, refs);
    }
}

fn make_comment_fixture(
    literal: &[u8],
    base_doc: &str,
    comments_open: &str,
    base_rels: &str,
    body_inner: &str,
    comment_defs: &[(u32, &str)],
) -> Vec<u8> {
    let p_start = base_doc.find("</w:pPr>").expect("pPr end") + "</w:pPr>".len();
    let p_end = base_doc[p_start..].find("</w:p>").expect("p end") + p_start;
    let doc_xml = format!("{}{body_inner}{}", &base_doc[..p_start], &base_doc[p_end..]);
    let mut cmt_xml = format!("{comments_open}>");
    for (id, body) in comment_defs {
        cmt_xml.push_str(&format!(
            r#"<w:comment w:id="{id}" w:author="T"><w:p><w:r><w:t xml:space="preserve">{body}</w:t></w:r></w:p></w:comment>"#
        ));
    }
    cmt_xml.push_str("</w:comments>");
    let rels_xml = if body_inner.contains("rId88") {
        base_rels.replace(
            "</Relationships>",
            r#"<Relationship Id="rId88" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#,
        )
    } else {
        base_rels.to_owned()
    };
    replace_parts(
        literal,
        &[
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/comments.xml", cmt_xml.as_bytes()),
            ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
        ],
    )
}

#[test]
fn docx_diff_balances_cross_paragraph_comment_range_moves() {
    let work = Work::new("cross-para-comments");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");
    let base_doc = String::from_utf8(read_part(&literal, "word/document.xml")).unwrap();
    let base_cmt = String::from_utf8(read_part(&literal, "word/comments.xml")).unwrap();
    let base_rels = String::from_utf8(read_part(&literal, "word/_rels/document.xml.rels")).unwrap();
    let cmt_open = base_cmt.split(" />").next().expect("comments open");

    let run = |t: &str| format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let s5 = r#"<w:commentRangeStart w:id="5"/>"#;
    let e5 = r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r>"#;
    let (a, b, c, d) = (run("Alpha"), run("Bravo"), run("Charlie"), run("Delta"));
    let sep = "</w:p><w:p>";

    let cases = [
        (
            "cross-start",
            format!("{a}{s5}{b}{sep}{c}{e5}{d}"),
            format!("{s5}{a}{b}{sep}{c}{e5}{d}"),
            "blue",
        ),
        (
            "no-edit-cross",
            format!("{a}{s5}{b}{sep}{c}{e5}{d}"),
            format!("{s5}{a}{b}{sep}{c}{e5}{d}"),
            "red",
        ),
        (
            "cross-end",
            format!("{a}{s5}{b}{sep}{c}{e5}{d}"),
            format!("{a}{s5}{b}{sep}{c}{d}{e5}"),
            "blue",
        ),
        (
            "cross-both",
            format!("{a}{s5}{b}{sep}{c}{e5}{d}"),
            format!("{s5}{a}{b}{sep}{c}{d}{e5}"),
            "blue",
        ),
        (
            "whole-other-p",
            format!("{s5}{a}{e5}{b}{sep}{c}{d}"),
            format!("{a}{b}{sep}{s5}{c}{e5}{d}"),
            "blue",
        ),
    ];

    for (label, old_body, new_body, new_c5) in cases {
        let a_file = format!("{label}-a.docx");
        let b_file = format!("{label}-b.docx");
        let o_file = format!("{label}-out.docx");
        let a_bytes = make_comment_fixture(
            &literal,
            &base_doc,
            cmt_open,
            &base_rels,
            &old_body,
            &[(5, "red")],
        );
        let b_bytes = make_comment_fixture(
            &literal,
            &base_doc,
            cmt_open,
            &base_rels,
            &new_body,
            &[(5, new_c5)],
        );
        work.write(&a_file, &a_bytes);
        work.write(&b_file, &b_bytes);

        let (code, _, stderr) = work.run(&[
            "diff",
            &a_file,
            &b_file,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_file,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let out_bytes = work.read(&o_file);
        let out_doc = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
        let out_cmt = String::from_utf8(read_part(&out_bytes, "word/comments.xml")).unwrap();
        let a_doc = String::from_utf8(read_part(&a_bytes, "word/document.xml")).unwrap();
        let a_cmt = String::from_utf8(read_part(&a_bytes, "word/comments.xml")).unwrap();
        let b_doc = String::from_utf8(read_part(&b_bytes, "word/document.xml")).unwrap();
        let b_cmt = String::from_utf8(read_part(&b_bytes, "word/comments.xml")).unwrap();

        let mut def_ids = attr_values(&out_cmt, "w:comment", "w:id");
        def_ids.sort();
        assert_eq!(
            def_ids.len(),
            2,
            "{label}: expected exactly 2 comment definitions (5 and one fresh id): {out_cmt}"
        );
        for tag in [
            "w:commentRangeStart",
            "w:commentRangeEnd",
            "w:commentReference",
        ] {
            let mut ids = attr_values(&out_doc, tag, "w:id");
            ids.sort();
            assert_eq!(ids, def_ids, "{label}: {tag} mismatch: {out_doc}");
        }

        assert_eq!(
            projected_comments(&out_doc, &out_cmt, false),
            projected_comments(&a_doc, &a_cmt, false),
            "{label}: reject projection mismatch"
        );
        assert_eq!(
            projected_comments(&out_doc, &out_cmt, true),
            projected_comments(&b_doc, &b_cmt, true),
            "{label}: accept projection mismatch"
        );
    }

    let s9 = r#"<w:commentRangeStart w:id="9"/>"#;
    let e9 = r#"<w:commentRangeEnd w:id="9"/><w:r><w:commentReference w:id="9"/></w:r>"#;
    let a_bytes = make_comment_fixture(
        &literal,
        &base_doc,
        cmt_open,
        &base_rels,
        &format!("{a}{s5}{b}{sep}{s9}{c}{e9}{e5}{d}"),
        &[(5, "red"), (9, "keep")],
    );
    let b_bytes = make_comment_fixture(
        &literal,
        &base_doc,
        cmt_open,
        &base_rels,
        &format!("{s5}{a}{b}{sep}{s9}{c}{e9}{e5}{d}"),
        &[(5, "blue"), (9, "keep")],
    );
    work.write("cross-with-fixed-sibling-a.docx", &a_bytes);
    work.write("cross-with-fixed-sibling-b.docx", &b_bytes);
    let (code, _, stderr) = work.run(&[
        "diff",
        "cross-with-fixed-sibling-a.docx",
        "cross-with-fixed-sibling-b.docx",
        "--date",
        "2026-12-31T00:00:00Z",
        "-t",
        "docx",
        "-o",
        "cross-with-fixed-sibling-out.docx",
    ]);
    assert_eq!(code, 0, "cross-with-fixed-sibling: {stderr}");
    let out_bytes = work.read("cross-with-fixed-sibling-out.docx");
    let out_doc = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
    let out_cmt = String::from_utf8(read_part(&out_bytes, "word/comments.xml")).unwrap();
    let mut def_ids = attr_values(&out_cmt, "w:comment", "w:id");
    def_ids.sort();
    assert_eq!(
        def_ids.len(),
        3,
        "sibling comment 9 must stay single: {out_cmt}"
    );
    assert!(!out_doc.contains("<w:delText"), "{out_doc}");
    assert_eq!(
        projected_comments(&out_doc, &out_cmt, false),
        projected_comments(
            &String::from_utf8(read_part(&a_bytes, "word/document.xml")).unwrap(),
            &String::from_utf8(read_part(&a_bytes, "word/comments.xml")).unwrap(),
            false
        ),
    );
    assert_eq!(
        projected_comments(&out_doc, &out_cmt, true),
        projected_comments(
            &String::from_utf8(read_part(&b_bytes, "word/document.xml")).unwrap(),
            &String::from_utf8(read_part(&b_bytes, "word/comments.xml")).unwrap(),
            true
        ),
    );
}

#[test]
fn docx_diff_preserves_unchanged_comments_across_run_splits_and_containers() {
    let work = Work::new("comment-runs-and-containers");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");
    let base_doc = String::from_utf8(read_part(&literal, "word/document.xml")).unwrap();
    let base_cmt = String::from_utf8(read_part(&literal, "word/comments.xml")).unwrap();
    let base_rels = String::from_utf8(read_part(&literal, "word/_rels/document.xml.rels")).unwrap();
    let cmt_open = base_cmt.split(" />").next().expect("comments open");

    let run = |t: &str| format!(r#"<w:r><w:t xml:space="preserve">{t}</w:t></w:r>"#);
    let s5 = r#"<w:commentRangeStart w:id="5"/>"#;
    let e5 = r#"<w:commentRangeEnd w:id="5"/><w:r><w:commentReference w:id="5"/></w:r>"#;
    let s8 = r#"<w:commentRangeStart w:id="8"/>"#;
    let e8 = r#"<w:commentRangeEnd w:id="8"/><w:r><w:commentReference w:id="8"/></w:r>"#;
    let (a, b, c, d, f) = (
        run("Alpha"),
        run("Bravo"),
        run("Charlie"),
        run("Delta"),
        run("Echo"),
    );
    let link = |inner: String| format!(r#"<w:hyperlink r:id="rId88">{inner}</w:hyperlink>"#);
    let fld = |inner: String| format!(r#"<w:fldSimple w:instr="SEQ Figure">{inner}</w:fldSimple>"#);

    let cases = [
        (
            "merge-runs",
            format!("{s5}{a}{s8}{b}{e8}{c}{d}{e5}"),
            format!("{s5}{}{s8}{c}{e8}{d}{e5}", run("AlphaBravo")),
            "blue",
        ),
        (
            "split-runs",
            format!("{s5}{}{s8}{c}{e8}{d}{e5}", run("AlphaBravo")),
            format!("{s5}{a}{s8}{b}{e8}{c}{d}{e5}"),
            "blue",
        ),
        (
            "repartition",
            format!("{s5}{}{s8}{c}{e8}{d}{e5}", run("AlphaBravo")),
            format!(
                "{s5}{}{}{s8}{b}{e8}{}{e5}",
                run("Al"),
                run("pha"),
                run("CharlieDelta")
            ),
            "blue",
        ),
        (
            "no-edit-merge",
            format!("{s5}{a}{s8}{b}{e8}{c}{d}{e5}"),
            format!("{s5}{}{s8}{c}{e8}{d}{e5}", run("AlphaBravo")),
            "red",
        ),
        (
            "one-run-split",
            format!("{s5}{a}{s8}{b}{e8}{c}{d}{e5}"),
            format!("{s5}{a}{b}{s8}{c}{e8}{}{}{e5}", run("De"), run("lta")),
            "red",
        ),
        (
            "link-inside",
            format!("{s5}{}{d}{e5}", link(format!("{a}{s8}{b}{e8}{c}"))),
            format!("{s5}{}{d}{e5}", link(format!("{a}{b}{s8}{c}{e8}"))),
            "blue",
        ),
        (
            "link-partial",
            format!("{s5}{a}{}{d}{e8}{f}{e5}", link(format!("{s8}{b}{c}"))),
            format!("{s5}{a}{}{d}{e8}{f}{e5}", link(format!("{b}{s8}{c}"))),
            "blue",
        ),
        (
            "link-inner-fixed",
            format!("{a}{s8}{}{d}{e8}", link(format!("{s5}{b}{e5}{c}"))),
            format!("{a}{}{s8}{d}{e8}", link(format!("{s5}{b}{e5}{c}"))),
            "blue",
        ),
        (
            "link-inside-fixed",
            format!("{}{d}", link(format!("{s5}{a}{s8}{b}{e8}{c}{e5}"))),
            format!("{}{d}", link(format!("{s5}{a}{b}{s8}{c}{e8}{e5}"))),
            "blue",
        ),
        (
            "field-inside",
            format!("{s5}{}{d}{e5}", fld(format!("{a}{s8}{b}{e8}{c}"))),
            format!("{s5}{}{d}{e5}", fld(format!("{a}{b}{s8}{c}{e8}"))),
            "blue",
        ),
        (
            "field-partial",
            format!("{s5}{a}{}{d}{e8}{f}{e5}", fld(format!("{s8}{b}{c}"))),
            format!("{s5}{a}{}{d}{e8}{f}{e5}", fld(format!("{b}{s8}{c}"))),
            "blue",
        ),
        (
            "field-inner-fixed",
            format!("{a}{s8}{}{d}{e8}", fld(format!("{s5}{b}{e5}{c}"))),
            format!("{a}{}{s8}{d}{e8}", fld(format!("{s5}{b}{e5}{c}"))),
            "blue",
        ),
        (
            "field-inside-fixed",
            format!("{}{d}", fld(format!("{s5}{a}{s8}{b}{e8}{c}{e5}"))),
            format!("{}{d}", fld(format!("{s5}{a}{b}{s8}{c}{e8}{e5}"))),
            "blue",
        ),
    ];

    for (label, old_body, new_body, new_c5) in cases {
        let a_file = format!("{label}-a.docx");
        let b_file = format!("{label}-b.docx");
        let o_file = format!("{label}-out.docx");
        let a_bytes = make_comment_fixture(
            &literal,
            &base_doc,
            cmt_open,
            &base_rels,
            &old_body,
            &[(5, "red"), (8, "steady")],
        );
        let b_bytes = make_comment_fixture(
            &literal,
            &base_doc,
            cmt_open,
            &base_rels,
            &new_body,
            &[(5, new_c5), (8, "steady")],
        );
        work.write(&a_file, &a_bytes);
        work.write(&b_file, &b_bytes);

        let (code, _, stderr) = work.run(&[
            "diff",
            &a_file,
            &b_file,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_file,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");

        let out_bytes = work.read(&o_file);
        let out_doc = String::from_utf8(read_part(&out_bytes, "word/document.xml")).unwrap();
        let out_cmt = String::from_utf8(read_part(&out_bytes, "word/comments.xml")).unwrap();
        let a_doc = String::from_utf8(read_part(&a_bytes, "word/document.xml")).unwrap();
        let a_cmt = String::from_utf8(read_part(&a_bytes, "word/comments.xml")).unwrap();
        let b_doc = String::from_utf8(read_part(&b_bytes, "word/document.xml")).unwrap();
        let b_cmt = String::from_utf8(read_part(&b_bytes, "word/comments.xml")).unwrap();

        let mut def_ids = attr_values(&out_cmt, "w:comment", "w:id");
        def_ids.sort();
        assert_eq!(
            def_ids.len(),
            3,
            "{label}: unchanged comment 5 must not be duplicated: {out_cmt}"
        );
        assert!(
            !out_doc.contains("<w:delText"),
            "{label}: unchanged text must not be deleted/reinserted: {out_doc}"
        );
        assert_eq!(
            projected_comments(&out_doc, &out_cmt, false),
            projected_comments(&a_doc, &a_cmt, false),
            "{label}: reject projection mismatch"
        );
        assert_eq!(
            projected_comments(&out_doc, &out_cmt, true),
            projected_comments(&b_doc, &b_cmt, true),
            "{label}: accept projection mismatch"
        );
    }
}

#[test]
fn docx_diff_separates_literal_whitespace_from_word_breaks_and_tabs() {
    let work = Work::new("ws-vs-break-tab");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let wrap_para = |inner: &str| {
        replace_doc_xml(&literal, |xml| {
            let p_start = xml.find("</w:pPr>").expect("pPr end") + "</w:pPr>".len();
            let p_end = xml[p_start..].find("</w:p>").expect("p end") + p_start;
            format!("{}{inner}{}", &xml[..p_start], &xml[p_end..])
        })
    };

    for (tag, raw_ws) in [
        ("br", "<![CDATA[\r\n]]>"),
        ("cr", "<![CDATA[\r\n]]>"),
        ("tab", "<![CDATA[\t]]>"),
    ] {
        for (spelling, elt) in [
            ("self", format!("<w:{tag}/>")),
            ("explicit", format!("<w:{tag}></w:{tag}>")),
        ] {
            let lit_para = format!(r#"<w:r><w:t xml:space="preserve">X{raw_ws}Y</w:t></w:r>"#);
            let elt_para = format!("<w:r><w:t>X</w:t>{elt}<w:t>Y</w:t></w:r>");
            for (dir, old_p, new_p) in [
                ("raw", &lit_para, &elt_para),
                ("reverse", &elt_para, &lit_para),
            ] {
                let label = format!("{tag}-{dir}-{spelling}");
                let a_file = format!("{label}-a.docx");
                let b_file = format!("{label}-b.docx");
                let o_file = format!("{label}-out.docx");
                let a_bytes = wrap_para(old_p);
                let b_bytes = wrap_para(new_p);
                work.write(&a_file, &a_bytes);
                work.write(&b_file, &b_bytes);

                let (code, _, stderr) = work.run(&[
                    "diff",
                    &a_file,
                    &b_file,
                    "--date",
                    "2026-12-31T00:00:00Z",
                    "-t",
                    "docx",
                    "-o",
                    &o_file,
                ]);
                assert_eq!(code, 0, "{label}: {stderr}");

                let out_doc_bytes = read_part(&work.read(&o_file), "word/document.xml");
                assert_ne!(
                    out_doc_bytes,
                    read_part(&a_bytes, "word/document.xml"),
                    "{label}: literal whitespace vs w:{tag} must emit a tracked diff"
                );
                let out_doc = String::from_utf8(out_doc_bytes).unwrap();
                assert!(
                    out_doc.contains("<w:del ") && out_doc.contains("<w:ins "),
                    "{label}: expected tracked del and ins: {out_doc}"
                );
                assert_eq!(
                    read_md(&work, &o_file, "accept"),
                    read_md(&work, &b_file, "accept"),
                    "{label}: accept view mismatch"
                );
                assert_eq!(
                    read_md(&work, &o_file, "reject"),
                    read_md(&work, &a_file, "reject"),
                    "{label}: reject view mismatch"
                );
            }
        }
    }

    for (tag, raw_ws) in [
        ("br", "<![CDATA[\r\n]]>"),
        ("cr", "<![CDATA[\r\n]]>"),
        ("tab", "&#9;"),
    ] {
        let label = format!("swap-{tag}");
        let old_p = format!(
            "<w:r><w:t>First</w:t><w:{tag}/><w:t>Middle</w:t><w:t>{raw_ws}</w:t><w:t>Last</w:t></w:r>"
        );
        let new_p = format!(
            "<w:r><w:t>First</w:t><w:t>{raw_ws}</w:t><w:t>Middle</w:t><w:{tag}/><w:t>Last</w:t></w:r>"
        );
        let a_file = format!("{label}-a.docx");
        let b_file = format!("{label}-b.docx");
        let o_file = format!("{label}-out.docx");
        let a_bytes = wrap_para(&old_p);
        let b_bytes = wrap_para(&new_p);
        work.write(&a_file, &a_bytes);
        work.write(&b_file, &b_bytes);

        let (code, _, stderr) = work.run(&[
            "diff",
            &a_file,
            &b_file,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_file,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");
        assert_ne!(
            read_part(&work.read(&o_file), "word/document.xml"),
            read_part(&a_bytes, "word/document.xml"),
            "{label}: swapping w:{tag} and literal whitespace must emit tracked diff"
        );
        assert_eq!(
            read_md(&work, &o_file, "accept"),
            read_md(&work, &b_file, "accept"),
            "{label}: accept view mismatch"
        );
        assert_eq!(
            read_md(&work, &o_file, "reject"),
            read_md(&work, &a_file, "reject"),
            "{label}: reject view mismatch"
        );
    }

    let swap_edit_a = wrap_para(
        "<w:r><w:t>First</w:t><w:br/><w:t>Middle</w:t><w:t><![CDATA[\r\n]]></w:t><w:t>Old</w:t></w:r>",
    );
    let swap_edit_b = wrap_para(
        "<w:r><w:t>First</w:t><w:t><![CDATA[\r\n]]></w:t><w:t>Middle</w:t><w:br/><w:t>New</w:t></w:r>",
    );
    work.write("swap-br-edit-a.docx", &swap_edit_a);
    work.write("swap-br-edit-b.docx", &swap_edit_b);
    let (code, _, stderr) = work.run(&[
        "diff",
        "swap-br-edit-a.docx",
        "swap-br-edit-b.docx",
        "--date",
        "2026-12-31T00:00:00Z",
        "-t",
        "docx",
        "-o",
        "swap-br-edit-out.docx",
    ]);
    assert_eq!(code, 0, "swap-br-edit: {stderr}");
    assert_eq!(
        read_md(&work, "swap-br-edit-out.docx", "accept"),
        read_md(&work, "swap-br-edit-b.docx", "accept"),
        "swap-br-edit: accept view mismatch"
    );
    assert_eq!(
        read_md(&work, "swap-br-edit-out.docx", "reject"),
        read_md(&work, "swap-br-edit-a.docx", "reject"),
        "swap-br-edit: reject view mismatch"
    );

    let complex_prefix = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText>SEQ A</w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t xml:space="preserve">1</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    );
    let revision_prefix = r#"<w:ins w:id="30" w:author="Prior"><w:r><w:t xml:space="preserve">old</w:t></w:r></w:ins>"#;

    for (mode, prefix) in [("complex", complex_prefix), ("revision", revision_prefix)] {
        for (ws_name, ws_raw) in [
            ("lf", "&#10;"),
            ("cdata", "<![CDATA[\r\n]]>"),
            ("tab", "&#9;"),
        ] {
            let label = format!("{mode}-{ws_name}");
            let a_file = format!("{label}-a.docx");
            let b_file = format!("{label}-b.docx");
            let o_file = format!("{label}-out.docx");
            let a_bytes = wrap_para(&format!(
                r#"{prefix}<w:r><w:t xml:space="preserve">before old end</w:t></w:r>"#
            ));
            let b_bytes = wrap_para(&format!(
                r#"{prefix}<w:r><w:t xml:space="preserve">before new{ws_raw}word end</w:t></w:r>"#
            ));
            work.write(&a_file, &a_bytes);
            work.write(&b_file, &b_bytes);

            let (code, _, stderr) = work.run(&[
                "diff",
                &a_file,
                &b_file,
                "--date",
                "2026-12-31T00:00:00Z",
                "-t",
                "docx",
                "-o",
                &o_file,
            ]);
            assert_eq!(code, 0, "{label}: {stderr}");

            let out_doc =
                String::from_utf8(read_part(&work.read(&o_file), "word/document.xml")).unwrap();
            assert!(
                !out_doc.contains("<w:br") && !out_doc.contains("<w:tab"),
                "{label}: literal whitespace beside {mode} must stay in w:t, not w:br/w:tab: {out_doc}"
            );
            assert_eq!(
                read_md(&work, &o_file, "accept"),
                read_md(&work, &b_file, "accept"),
                "{label}: accept view mismatch"
            );
            assert_eq!(
                read_md(&work, &o_file, "reject"),
                read_md(&work, &a_file, "reject"),
                "{label}: reject view mismatch"
            );
        }
    }

    let complex_br_a = wrap_para(&format!(
        r#"{complex_prefix}<w:r><w:t xml:space="preserve">before old end</w:t></w:r>"#
    ));
    let complex_br_b = wrap_para(&format!(
        r#"{complex_prefix}<w:r><w:t xml:space="preserve">before new</w:t><w:br/><w:t xml:space="preserve">word end</w:t></w:r>"#
    ));
    work.write("complex-real-br-a.docx", &complex_br_a);
    work.write("complex-real-br-b.docx", &complex_br_b);
    let (code, _, stderr) = work.run(&[
        "diff",
        "complex-real-br-a.docx",
        "complex-real-br-b.docx",
        "--date",
        "2026-12-31T00:00:00Z",
        "-t",
        "docx",
        "-o",
        "complex-real-br-out.docx",
    ]);
    assert_eq!(code, 0, "complex-real-br: {stderr}");
    let complex_br_doc = String::from_utf8(read_part(
        &work.read("complex-real-br-out.docx"),
        "word/document.xml",
    ))
    .unwrap();
    assert!(
        complex_br_doc.contains("<w:br/>"),
        "real w:br beside complex field must stay w:br: {complex_br_doc}"
    );
    assert_eq!(
        read_md(&work, "complex-real-br-out.docx", "accept"),
        read_md(&work, "complex-real-br-b.docx", "accept"),
    );
    assert_eq!(
        read_md(&work, "complex-real-br-out.docx", "reject"),
        read_md(&work, "complex-real-br-a.docx", "reject"),
    );
}

#[test]
fn docx_diff_accepts_explicit_open_close_run_leaf_elements() {
    let work = Work::new("explicit-run-leaves");
    build_md_docx(&work, "1\n", "literal.docx");
    let literal = work.read("literal.docx");

    let wrap_para = |inner: &str| {
        replace_doc_xml(&literal, |xml| {
            let p_start = xml.find("</w:pPr>").expect("pPr end") + "</w:pPr>".len();
            let p_end = xml[p_start..].find("</w:p>").expect("p end") + p_start;
            format!("{}{inner}{}", &xml[..p_start], &xml[p_end..])
        })
    };

    for tag in ["br", "cr", "tab"] {
        let explicit = format!("<w:{tag}></w:{tag}>");
        let short = format!("<w:{tag}/>");
        for (ctrl_name, tail) in [
            ("lf", "&#10;"),
            ("tab", "&#9;"),
            ("cdata", "<![CDATA[\r\n]]>"),
            ("cr", "&#13;"),
        ] {
            let label = format!("tail-{tag}-{ctrl_name}-explicit");
            let a_file = format!("{label}-a.docx");
            let b_file = format!("{label}-b.docx");
            let o_file = format!("{label}-out.docx");
            let a_bytes = wrap_para(&format!(
                "<w:r><w:t>First</w:t>{explicit}<w:t>A{tail}old end</w:t></w:r>"
            ));
            let b_bytes = wrap_para(&format!(
                "<w:r><w:t>First</w:t>{explicit}<w:t>A{tail}new end</w:t></w:r>"
            ));
            work.write(&a_file, &a_bytes);
            work.write(&b_file, &b_bytes);

            let (code, _, stderr) = work.run(&[
                "diff",
                &a_file,
                &b_file,
                "--date",
                "2026-12-31T00:00:00Z",
                "-t",
                "docx",
                "-o",
                &o_file,
            ]);
            assert_eq!(code, 0, "{label}: {stderr}");
            assert_eq!(
                read_md(&work, &o_file, "accept"),
                read_md(&work, &b_file, "accept"),
                "{label}: accept view mismatch"
            );
            assert_eq!(
                read_md(&work, &o_file, "reject"),
                read_md(&work, &a_file, "reject"),
                "{label}: reject view mismatch"
            );
        }

        for (dir, old_elt, new_elt) in [
            ("old-expanded", &explicit, &short),
            ("new-expanded", &short, &explicit),
        ] {
            let label = format!("{tag}-{dir}");
            let a_file = format!("{label}-a.docx");
            let b_file = format!("{label}-b.docx");
            let o_file = format!("{label}-out.docx");
            let a_bytes = wrap_para(&format!(
                "<w:r><w:t>First</w:t>{old_elt}<w:t>After old &#13;Z</w:t></w:r>"
            ));
            let b_bytes = wrap_para(&format!(
                "<w:r><w:t>First</w:t>{new_elt}<w:t>After new &#13;Z</w:t></w:r>"
            ));
            work.write(&a_file, &a_bytes);
            work.write(&b_file, &b_bytes);

            let (code, _, stderr) = work.run(&[
                "diff",
                &a_file,
                &b_file,
                "--date",
                "2026-12-31T00:00:00Z",
                "-t",
                "docx",
                "-o",
                &o_file,
            ]);
            assert_eq!(code, 0, "{label}: {stderr}");
            assert_eq!(
                read_md(&work, &o_file, "accept"),
                read_md(&work, &b_file, "accept"),
                "{label}: accept view mismatch"
            );
            assert_eq!(
                read_md(&work, &o_file, "reject"),
                read_md(&work, &a_file, "reject"),
                "{label}: reject view mismatch"
            );
        }
    }
}

#[test]
fn docx_diff_rejects_malformed_numbering_xml_in_both_directions() {
    let work = Work::new("malformed-numbering");
    let md = "1. One\n2. Two\n3. Three\n";
    build_md_docx(&work, md, "valid.docx");
    let valid_bytes = work.read("valid.docx");
    let valid_num = String::from_utf8(read_part(&valid_bytes, "word/numbering.xml")).unwrap();
    let bad_num = valid_num.replacen(
        r#"<w:startOverride w:val="1" />"#,
        r#"<w:startOverride w:val="1"></w:start>"#,
        1,
    );
    assert_ne!(bad_num, valid_num, "startOverride replacement failed");
    let bad_bytes = replace_parts(&valid_bytes, &[("word/numbering.xml", bad_num.as_bytes())]);
    work.write("bad.docx", &bad_bytes);

    for (label, old_f, new_f) in [
        ("bad-num-forward", "valid.docx", "bad.docx"),
        ("bad-num-reverse", "bad.docx", "valid.docx"),
    ] {
        let out_f = format!("{label}-out.docx");
        let (code, _, stderr) = work.run(&[
            "diff",
            old_f,
            new_f,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &out_f,
        ]);
        assert_eq!(code, 4, "{label}: expected exit 4, got {code} ({stderr})");
        assert!(
            !work.exists(&out_f),
            "{label}: malformed numbering must not write an output file"
        );
    }

    for (label, mid) in [
        ("valid-num-close", ""),
        ("valid-num-cd", "<![CDATA[]]>"),
        ("valid-num-comment", "<!-- c -->"),
        ("valid-num-pi", "<?pi x?>"),
    ] {
        let equiv_num = valid_num.replacen(
            r#"<w:startOverride w:val="1" />"#,
            &format!(r#"<w:startOverride w:val="1">{mid}</w:startOverride>"#),
            1,
        );
        assert_ne!(equiv_num, valid_num, "{label}: fixture replacement failed");
        let b_file = format!("{label}-b.docx");
        let o_file = format!("{label}-out.docx");
        work.write(
            &b_file,
            &replace_parts(
                &valid_bytes,
                &[("word/numbering.xml", equiv_num.as_bytes())],
            ),
        );
        let (code, _, stderr) = work.run(&[
            "diff",
            "valid.docx",
            &b_file,
            "--date",
            "2026-12-31T00:00:00Z",
            "-t",
            "docx",
            "-o",
            &o_file,
        ]);
        assert_eq!(code, 0, "{label}: {stderr}");
        assert_eq!(
            read_part(&work.read(&o_file), "word/numbering.xml"),
            read_part(&valid_bytes, "word/numbering.xml"),
            "{label}: equivalent numbering XML must keep old numbering unchanged"
        );
    }
}
