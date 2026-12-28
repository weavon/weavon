use std::collections::BTreeMap;

use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};
use weavon_ast::{Attr, Block, Inline, Pandoc, Target};
use weavon_core::{
    BinaryWriter, CompatMode, Context, OfficeFamily, ReaderOptions, TrackChanges, WriterOptions,
};

use crate::reader_tests::{Parts, docx};
use crate::writer::DocxWriter;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn entries(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    zip.entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .into_iter()
        .map(|path| {
            let bytes = zip.read(&path).unwrap().unwrap();
            (path, bytes)
        })
        .collect()
}

fn source() -> Vec<u8> {
    let first = r#"<w:p w16se:example="format"><w:bookmarkStart w:id="90" w:name="section"/><w:r><w:rPr><w:b w:val="true"/></w:rPr><w:t>Keep</w:t></w:r><w:bookmarkEnd w:id="90"/></w:p>"#;
    let edited = r#"<w:p><w:pPr><w:pStyle w:val="CustomPara"/></w:pPr><w:commentRangeStart w:id="82"/><w:r><w:rPr><w:rStyle w:val="CustomChar"/></w:rPr><w:t>Change</w:t></w:r><w:ins w:id="81" w:author="Ada"><w:r><w:t>added</w:t></w:r></w:ins><w:del w:id="80" w:author="Ada"><w:r><w:delText>removed</w:delText></w:r></w:del><w:commentRangeEnd w:id="82"/><w:r><w:commentReference w:id="82"/></w:r><w:fldSimple w:instr="REF section \h"><w:r><w:t>Ref</w:t></w:r></w:fldSimple><w:fldSimple w:instr="PAGEREF section"><w:r><w:t>3</w:t></w:r></w:fldSimple><w:fldSimple w:instr="SEQ Sample"><w:r><w:t>2</w:t></w:r></w:fldSimple><w:fldSimple w:instr="ADDIN ZOTERO_ITEM CSL_CITATION {&quot;citationItems&quot;:[{&quot;id&quot;:&quot;sample&quot;}] }"><w:r><w:t>(Sample)</w:t></w:r></w:fldSimple></w:p>"#;
    let table = r#"<w:tbl><w:tblPr><w:tblStyle w:val="CustomGrid"/></w:tblPr><w:tblGrid><w:gridCol w:w="2500"/><w:gridCol w:w="3500"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Merged</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#;
    let section = r#"<w:sectPr xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" w:rsidR="00000007"><w:headerReference w:type="default" r:id="rHeader"/><w:footerReference w:type="default" r:id="rFooter"/></w:sectPr>"#;
    let parts = Parts {
        styles: r#"<w:style w:type="paragraph" w:styleId="CustomPara"><w:name w:val="Custom Paragraph"/></w:style><w:style w:type="character" w:styleId="CustomChar"><w:name w:val="Custom Character"/></w:style><w:style w:type="table" w:styleId="CustomGrid"><w:name w:val="Custom Grid"/></w:style>"#,
        numbering: r#"<w:abstractNum w:abstractNumId="1200"/><w:num w:numId="1201"><w:abstractNumId w:val="1200"/></w:num>"#,
        comments: r#"<w:comment w:id="82" w:author="Ada"><w:p><w:r><w:t>Original comment</w:t></w:r></w:p></w:comment>"#,
        ..Parts::default()
    };
    let mut files = entries(&docx(&format!("{first}{edited}{table}{section}"), &parts));
    let mut rels =
        String::from_utf8(files.remove("word/_rels/document.xml.rels").unwrap()).unwrap();
    let extra = [
        (
            "Header",
            "header",
            "header1.xml",
            format!(r#"<w:hdr xmlns:w="{W}"><w:p/></w:hdr>"#),
        ),
        (
            "Footer",
            "footer",
            "footer1.xml",
            format!(r#"<w:ftr xmlns:w="{W}"><w:p/></w:ftr>"#),
        ),
        (
            "Settings",
            "settings",
            "settings.xml",
            format!(r#"<w:settings xmlns:w="{W}"/>"#),
        ),
        (
            "Fonts",
            "fontTable",
            "fontTable.xml",
            format!(r#"<w:fonts xmlns:w="{W}"/>"#),
        ),
        (
            "Theme",
            "theme",
            "theme/theme1.xml",
            "<theme>Ink</theme>".to_owned(),
        ),
        (
            "Custom",
            "customXml",
            "../customXml/item1.xml",
            "<prefs>Zotero</prefs>".to_owned(),
        ),
    ];
    let mut types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#.to_owned();
    for (id, kind, target, xml) in extra {
        let path = weavon_archive::opc::resolve_target("word/document.xml", target).unwrap();
        let relation = format!(r#"<Relationship Id="r{id}" Type="{R}/{kind}" Target="{target}"/>"#);
        rels.insert_str(rels.find("</Relationships>").unwrap(), &relation);
        types.push_str(&format!(
            r#"<Override PartName="/{path}" ContentType="application/xml"/>"#
        ));
        files.insert(path, xml.into_bytes());
    }
    for path in [
        "word/people.xml",
        "word/commentsExtended.xml",
        "word/commentsIds.xml",
        "word/commentsExtensible.xml",
        "docProps/custom.xml",
        "customXml/itemProps1.xml",
        "word/media/shared.png",
        "word/_rels/header1.xml.rels",
    ] {
        files.insert(path.into(), format!("<part>{path}</part>").into_bytes());
    }
    files.insert("word/_rels/document.xml.rels".into(), rels.into_bytes());
    types.push_str("</Types>");
    files.insert("[Content_Types].xml".into(), types.into_bytes());
    let mut zip = ArchiveWriter::new();
    for (path, bytes) in files {
        zip.write_deflated(&path, &bytes).unwrap();
    }
    zip.finish().unwrap()
}

fn read(bytes: &[u8], ctx: &mut Context) -> Pandoc {
    ctx.set_preserve_office_shadow(true);
    let mut options = ReaderOptions::default();
    options.track_changes = TrackChanges::AllChanges;
    crate::convert::read_docx(bytes, &options, ctx).unwrap()
}

#[test]
fn native_round_trip_preserves_every_source_part() {
    let input = source();
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let ast = read(&input, &mut ctx);
    let shadow = ctx.office_shadow().unwrap();
    assert_eq!(shadow.family(), OfficeFamily::Docx);
    assert_eq!(shadow.live_field_count(), 3);
    assert_eq!(shadow.citation_count(), 1);
    let json = weavon_ast::json::to_json(&ast);
    for feature in [
        "Custom Paragraph",
        "Custom Character",
        "CustomGrid",
        "insertion",
        "deletion",
        "comment-start",
        "\"Cite\"",
    ] {
        assert!(json.contains(feature), "{feature}: {json}");
    }
    let Block::Table(table) = &ast.blocks[2] else {
        panic!("Expected a table")
    };
    assert_eq!(table.bodies[0].body[0].cells[0].col_span, 2);
    assert_eq!(table.bodies[0].body[0].cells[0].row_span, 2);
    assert_eq!(shadow.package().entries, entries(&input));
    let output = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    assert_eq!(input, output);
}

#[test]
fn native_partial_edit_replays_unchanged_xml_and_regenerates_fields_and_styles() {
    let input = source();
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut ast = read(&input, &mut ctx);
    let shadow = ctx.office_shadow().unwrap();
    let preserved: Vec<_> = [0, 2]
        .map(|i| {
            shadow
                .block_occurrences(&weavon_core::hash_block(&ast.blocks[i]))
                .unwrap()[0]
                .clone()
        })
        .to_vec();
    let Block::Div(div) = &mut ast.blocks[1] else {
        panic!("Expected a styled paragraph")
    };
    let Block::Para(content) = &mut div.1[0] else {
        panic!("Expected a paragraph")
    };
    content.push(Inline::span(
        Attr::new("new-bookmark", vec!["comment".into()], vec![]),
        vec![Inline::Str("New comment".into())],
    ));
    content.push(Inline::span(
        Attr::new("new-mark", vec!["insertion".into()], vec![]),
        vec![Inline::Str("Edited".into())],
    ));
    let mut options = WriterOptions::default();
    options
        .extensions
        .enable(weavon_core::Extension::XCriticmarkup);
    let output = DocxWriter.write(&ast, &options, &mut ctx).unwrap();
    let original = entries(&input);
    let edited = entries(&output);
    let xml = std::str::from_utf8(&edited["word/document.xml"]).unwrap();
    for raw in &preserved {
        assert!(xml.contains(raw.as_ref()));
    }
    for needle in [
        "CustomPara",
        "CustomChar",
        "REF section",
        "PAGEREF section",
        "SEQ Sample",
        "ADDIN ZOTERO_ITEM CSL_CITATION",
        "Edited",
    ] {
        assert!(xml.contains(needle), "{needle}: {xml}");
    }
    for (name, bytes) in &original {
        if !matches!(name.as_str(), "word/document.xml" | "word/comments.xml") {
            assert_eq!(&edited[name], bytes, "{name}");
        }
    }
    let comments = std::str::from_utf8(&edited["word/comments.xml"]).unwrap();
    assert!(comments.contains("Original comment"));
    assert!(comments.contains("New comment"));
    let parsed = parse(xml, &XmlLimits::default(), XmlOptions::default()).unwrap();
    let mut seen = std::collections::HashSet::new();
    let mut nodes = vec![&parsed.root];
    while let Some(node) = nodes.pop() {
        if matches!(
            node.name.local.as_str(),
            "bookmarkStart" | "commentRangeStart" | "ins" | "del"
        ) {
            let id = node.attr(W, "id").unwrap();
            assert!(seen.insert(id), "Duplicate w:id {id}");
        }
        nodes.extend(node.elements());
    }
    let _ = read(
        &output,
        &mut Context::pure().with_compat(CompatMode::Native),
    );
}

#[test]
fn compat_read_and_write_do_not_use_the_shadow() {
    let source = source();
    let mut native = Context::pure().with_compat(CompatMode::Native);
    let mut compat = Context::pure();
    let ast = read(&source, &mut compat);
    assert!(compat.office_shadow().is_none());
    let _ = read(&source, &mut native);
    let expected = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut compat)
        .unwrap();
    compat.set_office_shadow(native.take_office_shadow());
    let actual = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut compat)
        .unwrap();
    assert_eq!(entries(&expected), entries(&actual));
}

#[test]
fn partial_replay_remaps_existing_bookmark_and_comment_id_collisions() {
    let mut files = entries(&source());
    let xml = std::str::from_utf8(&files["word/document.xml"]).unwrap();
    files.insert(
        "word/document.xml".into(),
        xml.replace(r#"w:id="90""#, r#"w:id="82""#).into_bytes(),
    );
    let mut zip = ArchiveWriter::new();
    for (path, bytes) in files {
        zip.write_deflated(&path, &bytes).unwrap();
    }
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut doc = read(&zip.finish().unwrap(), &mut ctx);
    doc.blocks
        .push(Block::Para(vec![Inline::Str("Added".into())]));
    let output = DocxWriter
        .write(&doc, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let files = entries(&output);
    let xml = std::str::from_utf8(&files["word/document.xml"]).unwrap();
    assert!(xml.contains(r#"<w:commentRangeStart w:id="82"/>"#));
    assert!(
        xml.contains(r#"<w:bookmarkStart w:id="83" w:name="section"/>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<w:bookmarkEnd w:id="83"/>"#));
}

#[test]
fn fresh_native_docx_generates_fields_without_a_source_package() {
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let field = |command, target| {
        Inline::span(
            Attr::new(
                "",
                vec!["word-field".into()],
                vec![("field".into(), command), ("target".into(), target)],
            ),
            vec![Inline::Str("1".into())],
        )
    };
    let mut doc = Pandoc {
        blocks: vec![
            Block::header(
                1,
                Attr::new("scope", vec![], vec![]),
                vec![Inline::Str("Scope".into())],
            ),
            Block::Para(vec![
                field("REF".into(), "scope".into()),
                field("PAGEREF".into(), "scope".into()),
                field("SEQ".into(), "Sample".into()),
                Inline::cite(
                    vec![weavon_ast::Citation {
                        id: "sample".into(),
                        prefix: Vec::new(),
                        suffix: Vec::new(),
                        mode: weavon_ast::CitationMode::NormalCitation,
                        note_num: 0,
                        hash: 0,
                    }],
                    vec![Inline::Str("(Sample)".into())],
                ),
            ]),
        ],
        ..Pandoc::default()
    };
    doc.meta
        .insert("docx-live-fields", weavon_ast::MetaValue::MetaBool(true));
    let output = DocxWriter
        .write(&doc, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let files = entries(&output);
    let xml = std::str::from_utf8(&files["word/document.xml"]).unwrap();
    for needle in [
        r#"w:name="_scope""#,
        "REF _scope",
        "PAGEREF _scope",
        "SEQ Sample",
        "ADDIN ZOTERO_ITEM CSL_CITATION",
    ] {
        assert!(xml.contains(needle), "{needle}");
    }
    let _ = read(&output, &mut ctx);
    let shadow = ctx.office_shadow().unwrap();
    assert_eq!(shadow.live_field_count(), 3);
    assert_eq!(shadow.citation_count(), 1);
}

fn xml_part(files: &BTreeMap<String, Vec<u8>>, path: &str) -> weavon_archive::xml::XmlDoc {
    parse(
        std::str::from_utf8(&files[path]).unwrap(),
        &XmlLimits::default(),
        XmlOptions::default(),
    )
    .unwrap()
}

fn zip_parts(mut files: BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    files
        .entry("[Content_Types].xml".into())
        .or_insert_with(|| {
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#
                .to_vec()
        });
    let mut zip = ArchiveWriter::new();
    for (path, bytes) in files {
        zip.write_deflated(&path, &bytes).unwrap();
    }
    zip.finish().unwrap()
}

#[test]
fn revision_mode_controls_docx_replay() {
    let input = source();
    for (track_changes, kept, removed) in [
        (TrackChanges::AcceptChanges, "added", "removed"),
        (TrackChanges::RejectChanges, "removed", "added"),
    ] {
        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        ctx.set_preserve_office_shadow(true);
        let mut options = ReaderOptions::default();
        options.track_changes = track_changes;
        let ast = crate::convert::read_docx(&input, &options, &mut ctx).unwrap();
        let output = DocxWriter
            .write(&ast, &WriterOptions::default(), &mut ctx)
            .unwrap();
        let files = entries(&output);
        let xml = std::str::from_utf8(&files["word/document.xml"]).unwrap();
        assert!(xml.contains(kept), "{xml}");
        for marker in [removed, "<w:ins ", "<w:del "] {
            assert!(!xml.contains(marker), "{xml}");
        }
    }

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let ast = read(&input, &mut ctx);
    let output = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    assert_eq!(output, input);
}

#[test]
fn formatting_revisions_also_disable_verbatim_replay() {
    let input = docx(
        concat!(
            r#"<w:p><w:pPr><w:pPrChange w:id="1" w:author="Ada"><w:pPr/></w:pPrChange></w:pPr>"#,
            r#"<w:r><w:rPr><w:rPrChange w:id="2" w:author="Ada"><w:rPr/></w:rPrChange></w:rPr>"#,
            "<w:t>Text</w:t></w:r></w:p>",
        ),
        &Parts::default(),
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let _ = read(&input, &mut ctx);
    assert!(ctx.office_shadow().is_some());
    let ast = crate::convert::read_docx(&input, &ReaderOptions::default(), &mut ctx).unwrap();
    assert!(ctx.office_shadow().is_none());
    let output = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let files = entries(&output);
    let xml = std::str::from_utf8(&files["word/document.xml"]).unwrap();
    assert!(xml.contains("Text"), "{xml}");
    assert!(!xml.contains("PrChange"), "{xml}");
}

#[test]
fn native_reader_omits_shadow_scaffolding_by_default() {
    let input = docx(
        r#"<w:p/><w:p><w:pPr><w:pStyle w:val="CustomPara"/></w:pPr><w:r><w:t>Styled</w:t></w:r></w:p>"#,
        &Parts {
            styles: r#"<w:style w:type="paragraph" w:styleId="CustomPara"><w:name w:val="Custom Paragraph"/></w:style>"#,
            ..Parts::default()
        },
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let ast = crate::convert::read_docx(&input, &ReaderOptions::default(), &mut ctx).unwrap();
    assert!(ctx.office_shadow().is_none());
    assert_eq!(
        ast.blocks,
        [Block::Para(vec![Inline::Str("Styled".into())])]
    );

    let ast = read(&input, &mut ctx);
    assert!(ctx.office_shadow().is_some());
    assert_eq!(ast.blocks[0], Block::Para(Vec::new()));
    assert!(
        matches!(&ast.blocks[1], Block::Div(div) if div.0.get("custom-style") == Some("Custom Paragraph"))
    );
}

#[test]
fn new_footnote_links_use_the_footnote_relationship_ids() {
    const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    let mut files = entries(&docx(
        r#"<w:p><w:r><w:t>Anchor</w:t><w:footnoteReference w:id="1"/></w:r></w:p>"#,
        &Parts {
            footnotes: r#"<w:footnote w:id="1"><w:p><w:hyperlink xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="rId9"><w:r><w:t>Old link</w:t></w:r></w:hyperlink></w:p></w:footnote>"#,
            ..Parts::default()
        },
    ));
    let main_rels = files.get_mut("word/_rels/document.xml.rels").unwrap();
    *main_rels = std::str::from_utf8(main_rels)
        .unwrap()
        .replace("rfootnotes", "rId8")
        .into_bytes();
    let path = "word/_rels/footnotes.xml.rels";
    files.insert(path.into(), format!(
        r#"<Relationships xmlns="{RELS}"><Relationship Id="rId9" Type="{R}/hyperlink" Target="https://example.org/old" TargetMode="External"/></Relationships>"#
    ).into_bytes());

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut ast = read(&zip_parts(files), &mut ctx);
    ast.blocks
        .push(Block::Para(vec![Inline::Note(vec![Block::Para(vec![
            Inline::link(
                Attr::default(),
                vec![Inline::Str("New link".into())],
                Target::new("https://example.org/new", ""),
            ),
        ])])]));
    let output = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let files = entries(&output);
    let relationships = xml_part(&files, path);
    let ids: Vec<_> = relationships
        .root
        .children_ns(RELS, "Relationship")
        .map(|relation| relation.attr_unqualified("Id").unwrap())
        .collect();
    assert_eq!(ids, ["rId9", "rId10"]);
    let notes = xml_part(&files, "word/footnotes.xml");
    let new_note = notes.root.children_ns(W, "footnote").last().unwrap();
    let link = new_note
        .child(W, "p")
        .unwrap()
        .child(W, "hyperlink")
        .unwrap();
    assert_eq!(link.attr(R, "id"), Some("rId10"));
}

#[test]
fn partial_comment_edits_keep_range_and_reference_ids() {
    let input = docx(
        concat!(
            r#"<w:p><w:commentRangeStart w:id="42"/><w:r><w:t>First</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>Second</w:t></w:r><w:commentRangeEnd w:id="42"/><w:r><w:commentReference w:id="42"/></w:r></w:p>"#,
        ),
        &Parts {
            comments: r#"<w:comment w:id="42"><w:p><w:r><w:t>Old comment</w:t></w:r></w:p></w:comment>"#,
            ..Parts::default()
        },
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut ast = read(&zip_parts(entries(&input)), &mut ctx);
    let Block::Para(first) = &mut ast.blocks[0] else {
        panic!("Expected the first paragraph");
    };
    let comment_start = first
        .iter_mut()
        .find_map(|inline| match inline {
            Inline::Span(span) if span.0.has_class("comment-start") => Some(span),
            _ => None,
        })
        .unwrap();
    comment_start.1 = vec![Inline::Str("New comment".into())];
    first.push(Inline::Str("Edit".into()));
    let output = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let files = entries(&output);
    let document = xml_part(&files, "word/document.xml");
    let body = document.root.child(W, "body").unwrap();
    let paragraphs: Vec<_> = body.children_ns(W, "p").collect();
    let start = paragraphs[0].child(W, "commentRangeStart").unwrap();
    let end = paragraphs[1].child(W, "commentRangeEnd").unwrap();
    let reference = paragraphs[1]
        .children_ns(W, "r")
        .find_map(|run| run.child(W, "commentReference"))
        .unwrap();
    for marker in [start, end, reference] {
        assert_eq!(marker.attr(W, "id"), Some("42"));
    }
    let xml = std::str::from_utf8(&files["word/document.xml"]).unwrap();
    assert!(xml.contains(r#"<w:commentRangeEnd w:id="42"/>"#), "{xml}");
    let comments = xml_part(&files, "word/comments.xml");
    let comments: Vec<_> = comments.root.children_ns(W, "comment").collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].attr(W, "id"), Some("42"));
    assert_eq!(comments[0].all_text().as_str(), "New comment");
}

#[test]
fn numbering_rewrite_keeps_picture_bullets_before_abstract_numbers() {
    let input = docx(
        "<w:p><w:r><w:t>Source</w:t></w:r></w:p>",
        &Parts {
            numbering: concat!(
                r#"<w:numPicBullet w:numPicBulletId="3"><w:pict><v:shape id="bullet"/></w:pict></w:numPicBullet>"#,
                r#"<w:abstractNum w:abstractNumId="12"><w:lvl w:ilvl="0"><w:lvlPicBulletId w:val="3"/></w:lvl></w:abstractNum>"#,
            ),
            ..Parts::default()
        },
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut ast = read(&zip_parts(entries(&input)), &mut ctx);
    ast.blocks
        .push(Block::BulletList(vec![vec![Block::Plain(vec![
            Inline::Str("New item".into()),
        ])]]));
    let output = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let numbering = xml_part(&entries(&output), "word/numbering.xml");
    let mut children = numbering.root.elements();
    let picture = children.next().unwrap();
    assert_eq!(picture.name.local.as_str(), "numPicBullet");
    assert_eq!(picture.attr(W, "numPicBulletId"), Some("3"));
    let shape = picture
        .child(W, "pict")
        .unwrap()
        .child("urn:schemas-microsoft-com:vml", "shape")
        .unwrap();
    assert_eq!(shape.attr_unqualified("id"), Some("bullet"));
    assert_eq!(children.next().unwrap().name.local.as_str(), "abstractNum");
}

#[test]
fn native_docx_metadata_override_updates_core_xml_and_preserves_other_properties() {
    let mut initial = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("Body".into())])],
        ..Pandoc::default()
    };
    initial.meta.insert(
        "title",
        weavon_ast::MetaValue::MetaString("Original".into()),
    );
    initial
        .meta
        .insert("author", weavon_ast::MetaValue::MetaString("Ada".into()));
    initial.meta.insert(
        "subject",
        weavon_ast::MetaValue::MetaString("KeepSubject".into()),
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let generated = DocxWriter
        .write(&initial, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let mut files = entries(&generated);
    let core_xml = std::str::from_utf8(&files["docProps/core.xml"]).unwrap();
    let with_extra = core_xml.replace(
        "</cp:coreProperties>",
        "<cp:lastModifiedBy>KeepAuthor</cp:lastModifiedBy></cp:coreProperties>",
    );
    files.insert("docProps/core.xml".into(), with_extra.into_bytes());
    let original_docx = zip_parts(files);

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut ast = read(&original_docx, &mut ctx);
    ast.meta
        .insert("title", weavon_ast::MetaValue::MetaString("Updated".into()));
    let updated_docx = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let updated_files = entries(&updated_docx);
    let doc_xml = std::str::from_utf8(&updated_files["word/document.xml"]).unwrap();
    let core_xml = std::str::from_utf8(&updated_files["docProps/core.xml"]).unwrap();
    assert!(doc_xml.contains(">Updated</w:t>"), "{doc_xml}");
    assert!(
        core_xml.contains("<dc:title>Updated</dc:title>"),
        "{core_xml}"
    );
    assert!(
        !core_xml.contains("<dc:title>Original</dc:title>"),
        "{core_xml}"
    );
    assert!(
        core_xml.contains("<dc:creator>Ada</dc:creator>"),
        "{core_xml}"
    );
    assert!(
        core_xml.contains("<dc:subject>KeepSubject</dc:subject>"),
        "{core_xml}"
    );
    assert!(
        core_xml.contains("<cp:lastModifiedBy>KeepAuthor</cp:lastModifiedBy>"),
        "{core_xml}"
    );

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut body_only = read(&original_docx, &mut ctx);
    body_only
        .blocks
        .push(Block::Para(vec![Inline::Str("More".into())]));
    let body_only_docx = DocxWriter
        .write(&body_only, &WriterOptions::default(), &mut ctx)
        .unwrap();
    assert_eq!(
        entries(&body_only_docx)["docProps/core.xml"],
        entries(&original_docx)["docProps/core.xml"]
    );
}

#[test]
fn shadow_body_edit_keeps_stored_core_title_and_avoids_duplicate_xmlns_dc() {
    let mut initial = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("Body".into())])],
        ..Pandoc::default()
    };
    initial.meta.insert(
        "title",
        weavon_ast::MetaValue::MetaString("Body Title".into()),
    );
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let generated = DocxWriter
        .write(&initial, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let mut files = entries(&generated);
    let core_xml = std::str::from_utf8(&files["docProps/core.xml"]).unwrap();
    let divergent_core = core_xml
        .replace(
            "<dc:title>Body Title</dc:title>",
            "<dc:title>Stored Title</dc:title>",
        )
        .replace(
            "<dcterms:modified xsi:type=\"dcterms:W3CDTF\">",
            "<dcterms:modified xsi:type=\"dcterms:W3CDTF\">2020-01-01T00:00:00Z<!--",
        )
        .replace("</dcterms:modified>", "--></dcterms:modified>");
    files.insert("docProps/core.xml".into(), divergent_core.into_bytes());
    let original_docx = zip_parts(files.clone());

    // Body-only edit must NOT overwrite stored core.xml title or touch dcterms:modified.
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut ast = read(&original_docx, &mut ctx);
    ast.blocks
        .push(Block::Para(vec![Inline::Str("Edited body".into())]));
    let body_only = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    assert_eq!(
        entries(&body_only)["docProps/core.xml"],
        entries(&original_docx)["docProps/core.xml"]
    );

    // When core.xml binds `xmlns:dc` to another URI and lacks `<dc:title>`, updating title
    // must not emit a duplicate `xmlns:dc` attribute on the root element.
    let custom_dc_core = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" "#,
        r#"xmlns:dc="http://example.com/custom-dc" "#,
        r#"xmlns:dcterms="http://purl.org/dc/terms/" "#,
        r#"xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">"#,
        r#"<dcterms:modified xsi:type="dcterms:W3CDTF">2020-01-01T00:00:00Z</dcterms:modified>"#,
        r#"</cp:coreProperties>"#,
    );
    files.insert(
        "docProps/core.xml".into(),
        custom_dc_core.as_bytes().to_vec(),
    );
    let custom_dc_docx = zip_parts(files);
    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let mut ast = read(&custom_dc_docx, &mut ctx);
    ast.meta.insert(
        "title",
        weavon_ast::MetaValue::MetaString("Fresh Title".into()),
    );
    let updated = DocxWriter
        .write(&ast, &WriterOptions::default(), &mut ctx)
        .unwrap();
    let updated_files = entries(&updated);
    let updated_core = std::str::from_utf8(&updated_files["docProps/core.xml"]).unwrap();
    let parsed = weavon_archive::xml::parse(
        updated_core,
        &weavon_archive::xml::XmlLimits::default(),
        weavon_archive::xml::XmlOptions::default(),
    )
    .expect("updated core.xml must be well-formed XML without duplicate xmlns:dc");
    assert_eq!(
        parsed
            .root
            .child("http://purl.org/dc/elements/1.1/", "title")
            .map(|el| el.all_text()),
        Some("Fresh Title".into())
    );
}
