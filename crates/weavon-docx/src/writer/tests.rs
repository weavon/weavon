#![allow(clippy::unwrap_used)]

use weavon_ast::Pandoc;
use weavon_core::{BinaryWriter, Context, WriterOptions};

#[test]
fn writer_limits_work_on_a_two_mib_stack() {
    use weavon_ast::{Alignment, Block, Cell, ColSpec, ColWidth, Inline, Row, Table};
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut context = Context::pure();
            let options = WriterOptions::default();
            let writer = super::DocxWriter;
            let mut inline = Inline::Str("text".into());
            for _ in 0..110 {
                inline = Inline::Emph(vec![inline]);
            }
            let mut doc = Pandoc {
                blocks: vec![Block::Para(vec![inline])],
                ..Pandoc::default()
            };
            assert!(writer.write(&doc, &options, &mut context).is_ok());
            let mut block = doc.blocks.pop().unwrap();
            for _ in 0..50 {
                block = Block::BlockQuote(vec![block]);
            }
            doc.blocks.push(block);
            assert!(writer.write(&doc, &options, &mut context).is_err());
            let mut blocks = vec![Block::Para(vec![Inline::Str("Nested note".into())])];
            for _ in 0..50 {
                blocks = vec![Block::Para(vec![Inline::Note(blocks)])];
            }
            doc.blocks = blocks;
            assert!(writer.write(&doc, &options, &mut context).is_ok());

            let mut meta = weavon_ast::MetaValue::MetaBool(false);
            for _ in 0..400 {
                meta = weavon_ast::MetaValue::MetaList(vec![meta]);
            }
            doc.meta.0.insert("nested".into(), meta);
            assert!(writer.write(&doc, &options, &mut context).is_err());
            doc.meta.0.clear();

            let mut table = Table {
                col_specs: vec![
                    ColSpec {
                        align: Alignment::AlignDefault,
                        width: ColWidth::ColWidthDefault
                    };
                    500
                ],
                head: weavon_ast::TableHead {
                    rows: vec![Row::default(); 100],
                    ..Default::default()
                },
                ..Default::default()
            };
            doc.blocks = vec![Block::Table(Box::new(table.clone()))];
            context.limits.max_table_cells = 20_000;
            assert!(writer.write(&doc, &options, &mut context).is_err());
            table.col_specs.truncate(1);
            table.head.rows.truncate(1);
            table.head.rows[0].cells.push(Cell {
                col_span: i64::MAX,
                ..Cell::default()
            });
            doc.blocks = vec![Block::Table(Box::new(table))];
            assert!(writer.write(&doc, &options, &mut context).is_ok());
            context.limits.max_archive_size = 100;
            assert!(
                writer
                    .write(&Pandoc::default(), &options, &mut context)
                    .is_err()
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn writes_sixteen_default_members_in_order() {
    use weavon_archive::xml::{XmlLimits, XmlOptions, parse};
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let output = super::DocxWriter
        .write(
            &Pandoc::default(),
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let mut archive = Archive::open(&output, ArchiveLimits::default()).unwrap();
    let expected = [
        "[Content_Types].xml",
        "_rels/.rels",
        "word/document.xml",
        "word/_rels/document.xml.rels",
        "word/_rels/footnotes.xml.rels",
        "word/numbering.xml",
        "word/styles.xml",
        "word/footnotes.xml",
        "word/comments.xml",
        "docProps/core.xml",
        "docProps/custom.xml",
        "word/settings.xml",
        "docProps/app.xml",
        "word/theme/theme1.xml",
        "word/fontTable.xml",
        "word/webSettings.xml",
    ];
    assert_eq!(archive.entry_names(), expected);
    for name in expected {
        let bytes = archive.read(name).unwrap().unwrap();
        let xml = std::str::from_utf8(&bytes).unwrap();
        if name == "word/settings.xml" {
            assert!(!xml.contains("updateFields"));
        }
        assert!(
            parse(xml, &XmlLimits::default(), XmlOptions::default()).is_ok(),
            "{name}"
        );
    }
}

#[test]
fn uses_custom_template_and_context_terms() {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_ast::{Block, Inline, MetaValue};
    use weavon_templates::Template;

    let mut doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("Body & text".into())])],
        ..Pandoc::default()
    };
    doc.meta
        .0
        .insert("title".into(), MetaValue::MetaString("My title".into()));
    doc.meta.0.insert(
        "abstract".into(),
        MetaValue::MetaString("Summary text".into()),
    );
    let mut ctx = Context::pure();
    ctx.state.translations = Some(
        [
            ("Abstract".into(), "Summary & scope".into()),
            ("Contents".into(), "Index".into()),
            ("ListOfFigures".into(), "Figure index".into()),
            ("ListOfTables".into(), "Table index".into()),
        ]
        .into_iter()
        .collect(),
    );
    let mut options = WriterOptions::default();
    options.table_of_contents = true;
    options.list_of_figures = true;
    options.list_of_tables = true;
    options.template = Some(Template::compile(
        "test",
        concat!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
            r#"<w:p>$title$<w:r><w:t>$abstract-title$</w:t></w:r></w:p>"#,
            "$toc$$lof$$lot$$abstract$$body$$sectpr$</w:body></w:document>"
        ),
        8,
        &mut |_| Err::<String, &str>("Unexpected partial"),
    ).unwrap());
    let output = super::DocxWriter.write(&doc, &options, &mut ctx).unwrap();
    let mut archive = Archive::open(&output, ArchiveLimits::default()).unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    for value in [
        "My title",
        "Summary &amp; scope",
        r#"<w:docPartGallery w:val="Table of Contents" />"#,
        ">Table of Contents</w:t>",
        r#"<w:docPartGallery w:val="List of Figures" />"#,
        ">Figure index</w:t>",
        r#"<w:docPartGallery w:val="List of Tables" />"#,
        ">Table index</w:t>",
        "Summary text",
        "Body &amp; text",
    ] {
        assert!(xml.contains(value), "{value}");
    }
    doc.meta.0.insert(
        "toc-title".into(),
        MetaValue::MetaString("Outline & index".into()),
    );
    let output = super::DocxWriter.write(&doc, &options, &mut ctx).unwrap();
    let xml = document_xml(&output, "word/document.xml");
    assert!(xml.contains(r#"<w:docPartGallery w:val="Table of Contents" />"#));
    assert!(xml.contains(">Outline &amp; index</w:t>"));
}

#[test]
fn list_titles_use_lazy_translations() {
    use weavon_ast::MetaValue;

    let mut doc = Pandoc::default();
    // Keep the translation loader pending until the writer renders the list titles.
    doc.meta.0.insert(
        "abstract-title".into(),
        MetaValue::MetaString("Summary".into()),
    );
    let mut context = Context::pure();
    context.set_lazy_translations(Box::new(|context| {
        context.set_translations(Some(
            [
                ("ListOfFigures".into(), "Figure index".into()),
                ("ListOfTables".into(), "Table index".into()),
            ]
            .into(),
        ));
    }));
    let mut options = WriterOptions::default();
    options.list_of_figures = true;
    options.list_of_tables = true;

    let output = super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap();
    let xml = document_xml(&output, "word/document.xml");
    assert!(xml.contains(">Figure index</w:t>"));
    assert!(xml.contains(">Table index</w:t>"));
}

fn document_xml(bytes: &[u8], part: &str) -> String {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
    String::from_utf8(archive.read(part).unwrap().unwrap()).unwrap()
}

fn on_two_mib_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(test)
        .unwrap()
        .join()
        .unwrap();
}

fn write_blocks(blocks: Vec<weavon_ast::Block>) -> String {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .unwrap();
    document_xml(&bytes, "word/document.xml")
}

#[test]
fn bibliography_paragraphs_have_spacing_and_hanging_indent() {
    use weavon_ast::{Attr, Block, Inline};

    let bibliography = Attr::new(
        "refs",
        vec!["hanging-indent".into()],
        vec![
            ("entry-spacing".into(), "1".into()),
            ("line-spacing".into(), "2".into()),
        ],
    );
    let entry = Attr::new("entry", vec!["csl-entry".into()], Vec::new());
    let xml = write_blocks(vec![Block::div(
        bibliography,
        vec![Block::div(
            entry,
            vec![Block::Para(vec![Inline::Str("Entry".into())])],
        )],
    )]);
    assert!(xml.contains(concat!(
        r#"<w:pStyle w:val="Bibliography" />"#,
        r#"<w:spacing w:line="480" w:lineRule="auto" w:after="240" />"#,
        r#"<w:ind w:left="720" w:hanging="720" />"#,
    )));
    let outer = xml.find(r#"<w:bookmarkStart w:id="10" w:name="_refs" />"#);
    let inner = xml.find(r#"<w:bookmarkStart w:id="9" w:name="_entry" />"#);
    assert!(matches!((outer, inner), (Some(outer), Some(inner)) if outer < inner));
}

#[test]
fn nested_tables_fit_on_a_two_mib_stack() {
    use weavon_ast::{Alignment, Block, Cell, ColSpec, ColWidth, Inline, Row, Table, TableBody};

    on_two_mib_stack(|| {
        let levels = Context::pure().limits.max_nesting_depth - 2;
        let mut block = Block::Plain(vec![Inline::Str("Innermost cell".into())]);
        for _ in 0..levels {
            block = Block::Table(Box::new(Table {
                col_specs: vec![ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                }],
                bodies: vec![TableBody {
                    body: vec![Row {
                        cells: vec![Cell {
                            content: vec![block],
                            ..Cell::default()
                        }],
                        ..Row::default()
                    }],
                    ..TableBody::default()
                }],
                ..Table::default()
            }));
        }
        let xml = write_blocks(vec![block]);
        assert_eq!(xml.matches("<w:tbl>").count(), levels);
        assert!(xml.contains("Innermost cell"));
    });
}

#[test]
fn figures_in_lists_and_divs_fit_on_a_two_mib_stack() {
    use weavon_ast::{Attr, Block, Caption, Inline};

    on_two_mib_stack(|| {
        let levels = (Context::pure().limits.max_nesting_depth - 2) / 3;
        let mut block = Block::Plain(vec![Inline::Str("Innermost figure".into())]);
        for _ in 0..levels {
            block = Block::div(
                Attr::default(),
                vec![Block::BulletList(vec![vec![Block::figure(
                    Attr::default(),
                    Caption::default(),
                    vec![block],
                )]])],
            );
        }
        let xml = write_blocks(vec![block]);
        assert_eq!(xml.matches("<w:tbl>").count(), levels);
        assert!(xml.contains("Innermost figure"));
    });
}

#[test]
fn deep_display_math_fits_on_a_two_mib_stack() {
    use weavon_ast::{Block, Inline, MathType};

    on_two_mib_stack(|| {
        let groups = (Context::pure().limits.max_nesting_depth - 4) / 2;
        let formula = format!("{}x{}", "x^{".repeat(groups), "}".repeat(groups));
        let xml = write_blocks(vec![Block::Para(vec![Inline::Math(
            MathType::DisplayMath,
            formula.into(),
        )])]);
        assert!(xml.contains("<m:oMathPara>"));
        assert_eq!(xml.matches("<m:sSup>").count(), groups);
    });
}

#[test]
fn uses_the_configured_nesting_limit() {
    use weavon_ast::{Block, Inline, MetaValue};

    let mut context = Context::pure();
    context.limits.max_nesting_depth = 512;
    let mut quote = Block::Para(vec![Inline::Str("Deep quote".into())]);
    for _ in 0..200 {
        quote = Block::BlockQuote(vec![quote]);
    }
    let mut list = Block::Plain(vec![Inline::Str("Deep list".into())]);
    for _ in 0..150 {
        list = Block::BulletList(vec![vec![list]]);
    }
    let mut nested = MetaValue::MetaBool(false);
    for _ in 0..400 {
        nested = MetaValue::MetaList(vec![nested]);
    }
    let mut doc = Pandoc {
        blocks: vec![quote, list],
        ..Pandoc::default()
    };
    doc.meta.0.insert("nested".into(), nested);
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let xml = document_xml(&bytes, "word/document.xml");
    assert!(xml.contains("Deep quote"));
    assert!(xml.contains("Deep list"));
}

#[test]
fn allocates_unique_comment_ids_for_explicit_and_generated_ids() {
    use weavon_ast::{Attr, Block, Inline};

    let mut spans = Vec::new();
    for key in ["", "9", "11", "", "9"] {
        for class in ["comment-start", "comment-end"] {
            spans.push(Inline::span(
                Attr {
                    id: key.into(),
                    classes: vec![class.into()],
                    ..Attr::default()
                },
                vec![],
            ));
        }
    }
    let doc = Pandoc {
        blocks: vec![Block::Para(spans)],
        ..Pandoc::default()
    };
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut Context::pure())
        .unwrap();
    let comments = document_xml(&bytes, "word/comments.xml");
    let document = document_xml(&bytes, "word/document.xml");
    for id in 9..14 {
        assert_eq!(
            comments
                .matches(&format!("<w:comment w:id=\"{id}\""))
                .count(),
            1
        );
        for tag in ["commentRangeStart", "commentRangeEnd", "commentReference"] {
            assert_eq!(
                document.matches(&format!("<w:{tag} w:id=\"{id}\"")).count(),
                1
            );
        }
    }
}

#[test]
fn writes_custom_style_ids_and_code_background() {
    use weavon_ast::{Attr, Block, Inline};

    let doc = Pandoc {
        blocks: vec![Block::div(
            Attr {
                attributes: vec![("custom-style".into(), "My Style!".into())],
                ..Attr::default()
            },
            vec![Block::Para(vec![Inline::Str("Example".into())])],
        )],
        ..Pandoc::default()
    };
    let mut options = WriterOptions::default();
    options.highlight_style = Some("zenburn".into());
    let bytes = super::DocxWriter
        .write(&doc, &options, &mut Context::pure())
        .unwrap();
    let xml = document_xml(&bytes, "word/styles.xml");
    assert!(xml.contains(r#"<w:wordWrap w:val="off" /><w:shd w:val="clear" w:fill="303030" />"#));
    assert!(xml.contains(r#"w:customStyle="1" w:styleId="MyStyle!"><w:name w:val="My Style!" /><w:basedOn w:val="BodyText" /><w:qFormat />"#));
}

#[test]
fn template_rendering_uses_the_remaining_byte_budget() {
    use weavon_ast::{Block, Inline};
    use weavon_templates::Template;

    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::Str("x".repeat(40_000).into())])],
        ..Pandoc::default()
    };
    let mut context = Context::pure();
    context.limits.max_archive_size = 120_000;
    let mut options = WriterOptions::default();
    let template = |source| {
        Template::compile("test", source, 8, &mut |_| {
            Err::<String, &str>("Unexpected partial")
        })
        .unwrap()
    };
    options.template = Some(template("<doc>$body$</doc>"));
    super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap();
    options.template = Some(template("<doc>$body$$body$</doc>"));
    let error = super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap_err();
    assert_eq!(error.to_string(), "DOCX output exceeds the byte limit.");
}

/// Returns the paragraphs that are open at byte `at` of `xml`.
fn open_paragraphs(xml: &str, at: usize) -> usize {
    let before = &xml[..at];
    before.matches("<w:p>").count() - before.matches("</w:p>").count()
}

#[test]
fn code_block_bookmark_surrounds_the_paragraph_at_body_level() {
    use weavon_ast::{Attr, Block, Inline};

    let code = |id: &str| Block::code_block(Attr::new(id, vec![], vec![]), "x = 1".into());
    let xml = write_blocks(vec![
        code("top"),
        Block::BulletList(vec![vec![
            Block::Plain(vec![Inline::Str("item".into())]),
            code("in-list"),
        ]]),
        Block::BlockQuote(vec![code("quoted")]),
    ]);
    let mut starts = 0;
    for (at, _) in xml.match_indices("<w:bookmarkStart ") {
        assert_eq!(open_paragraphs(&xml, at), 0, "{xml}");
        let paragraph = xml[at..].find("<w:p>").unwrap();
        let code = xml[at..].find("SourceCode").unwrap();
        assert!(paragraph < code, "{xml}");
        starts += 1;
    }
    let mut ends = 0;
    for (at, _) in xml.match_indices("<w:bookmarkEnd ") {
        assert_eq!(open_paragraphs(&xml, at), 0, "{xml}");
        let previous = xml[..at].rfind("</w:p>").unwrap();
        assert!(
            xml[previous..at]
                .trim_start_matches("</w:p>")
                .trim()
                .is_empty()
        );
        ends += 1;
    }
    assert_eq!(starts, 3, "{xml}");
    assert_eq!(ends, 3, "{xml}");
}

/// Writes an empty document with `reference` as the reference document and
/// returns its settings part.
fn settings_with_reference(reference: Vec<u8>) -> String {
    let host = weavon_core::PureHost {
        files: std::collections::BTreeMap::from([("ref.docx".into(), reference)]),
        ..weavon_core::PureHost::default()
    };
    let mut options = WriterOptions::default();
    options.reference_doc = Some("ref.docx".into());
    let bytes = super::DocxWriter
        .write(
            &Pandoc::default(),
            &options,
            &mut Context::new(Box::new(host)),
        )
        .unwrap();
    document_xml(&bytes, "word/settings.xml")
}

/// Returns `archive` with the entry `name` replaced by `xml`.
fn replace_entry(archive: &[u8], name: &str, xml: &str) -> Vec<u8> {
    use weavon_archive::zip::{Archive, ArchiveLimits, ArchiveWriter};

    let mut source = Archive::open(archive, ArchiveLimits::default()).unwrap();
    let mut output = ArchiveWriter::new();
    let names: Vec<String> = source
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    for entry in names {
        let bytes = if entry == name {
            xml.as_bytes().to_vec()
        } else {
            source.read(&entry).unwrap().unwrap()
        };
        output.write_deflated(&entry, &bytes).unwrap();
    }
    output.finish().unwrap()
}

#[test]
fn settings_have_an_empty_rsids_element_when_the_reference_has_none() {
    let base = super::DocxWriter
        .write(
            &Pandoc::default(),
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let without = replace_entry(
        &base,
        "word/settings.xml",
        &format!(
            r#"<w:settings xmlns:w="{w}"><w:listSeparator w:val=";"/><w:zoom w:percent="90"/></w:settings>"#
        ),
    );
    let settings = settings_with_reference(without);
    assert!(
        settings.ends_with(
            "<w:zoom w:percent=\"90\" /><w:rsids>\n  </w:rsids><w:listSeparator w:val=\";\" /></w:settings>"
        ),
        "{settings}"
    );

    let with = replace_entry(
        &base,
        "word/settings.xml",
        &format!(
            r#"<w:settings xmlns:w="{w}"><w:rsids><w:rsidRoot w:val="00A1"/></w:rsids><w:zoom w:percent="90"/></w:settings>"#
        ),
    );
    let settings = settings_with_reference(with);
    assert!(
        settings.ends_with(
            "<w:zoom w:percent=\"90\" /><w:rsids><w:rsidRoot w:val=\"00A1\" /></w:rsids></w:settings>"
        ),
        "{settings}"
    );
}

#[test]
fn reports_each_local_image_once_as_a_loaded_resource() {
    use weavon_ast::{Attr, Block, Inline, Target};
    use weavon_core::LogMessage;

    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xf9\x04\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x01\x44\x00\x3b";
    let image = |url: &str| {
        Inline::image(
            Attr::default(),
            vec![Inline::Str("alt".into())],
            Target {
                url: url.into(),
                title: weavon_ast::Text::default(),
            },
        )
    };
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![
            image("chap1/spider.gif"),
            image("chap1/spider.gif"),
            image("moon.gif"),
            image("data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7"),
        ])],
        ..Pandoc::default()
    };
    let host = weavon_core::PureHost {
        files: std::collections::BTreeMap::from([
            ("chap1/spider.gif".into(), GIF.to_vec()),
            ("images/moon.gif".into(), GIF.to_vec()),
        ]),
        ..weavon_core::PureHost::default()
    };
    let mut context = Context::new(Box::new(host));
    context.state.resource_path = vec![".".into(), "images".into()];
    super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut context)
        .unwrap();
    let loaded: Vec<_> = context
        .log()
        .iter()
        .filter(|message| matches!(message, LogMessage::LoadedResource(..)))
        .cloned()
        .collect();
    assert_eq!(
        loaded,
        [
            LogMessage::LoadedResource("chap1/spider.gif".into(), "chap1/spider.gif".into()),
            LogMessage::LoadedResource("moon.gif".into(), "images/moon.gif".into()),
        ]
    );
}

/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> adds the `SourceCode` paragraph style that a reference lacks
/// when highlighting is on, based on `Normal` and linked to the verbatim
/// character style.
#[test]
fn highlighting_adds_a_linked_source_code_style() {
    let base = super::DocxWriter
        .write(
            &Pandoc::default(),
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let reference = replace_entry(
        &base,
        "word/styles.xml",
        &format!(
            r#"<w:styles xmlns:w="{w}"><w:style w:type="character" w:styleId="Code"><w:name w:val="Verbatim Char"/></w:style></w:styles>"#
        ),
    );
    let style = |link: &str, shading: &str| {
        format!(
            r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="SourceCode"><w:name w:val="Source Code" /><w:basedOn w:val="Normal" /><w:link w:val="{link}" /><w:pPr><w:wordWrap w:val="off" />{shading}</w:pPr></w:style>"#
        )
    };
    let zenburn = r#"<w:shd w:val="clear" w:fill="303030" />"#;
    for (theme, reference, expected) in [
        ("pygments", Some(&reference), style("Code", "")),
        ("zenburn", Some(&reference), style("Code", zenburn)),
        ("zenburn", None, style("VerbatimChar", zenburn)),
    ] {
        let mut files = std::collections::BTreeMap::new();
        let mut options = WriterOptions::default();
        options.highlight_style = Some(theme.into());
        if let Some(reference) = reference {
            files.insert("ref.docx".into(), reference.clone());
            options.reference_doc = Some("ref.docx".into());
        }
        let host = weavon_core::PureHost {
            files,
            ..weavon_core::PureHost::default()
        };
        let bytes = super::DocxWriter
            .write(
                &Pandoc::default(),
                &options,
                &mut Context::new(Box::new(host)),
            )
            .unwrap();
        let xml = document_xml(&bytes, "word/styles.xml");
        assert!(xml.contains(&expected), "{theme}: {xml}");
    }
}

/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> writes the section of its default reference document with
/// the indentation of the text nodes inside the footnote properties.
#[test]
fn the_default_section_keeps_the_reference_indentation() {
    let bytes = super::DocxWriter
        .write(
            &Pandoc::default(),
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let xml = document_xml(&bytes, "word/document.xml");
    let expected = "<w:footnotePr>\n        \n                \n        <w:numRestart w:val=\"eachSect\" />\n        \n              \n      </w:footnotePr>";
    assert!(xml.contains(expected), "{xml}");
}

#[test]
fn native_mode_rasterizes_svg_to_2x_png_and_compat_mode_keeps_svg() {
    use weavon_archive::media::image_size_and_mime;
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_ast::{Attr, Block, Inline, Target};
    use weavon_core::{CompatMode, MediaItem};

    let svg =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60" viewBox="0 0 120 60">
<defs><filter id="blur"/></defs>
<rect x="4" y="4" width="112" height="52" rx="6" fill="#2563eb" filter="url(#blur)"/>
</svg>"##;

    let doc = Pandoc {
        blocks: vec![Block::Para(vec![Inline::image(
            Attr::default(),
            vec![Inline::Str("diagram".into())],
            Target::new("media/diagram-1.svg", ""),
        )])],
        ..Pandoc::default()
    };

    // Native mode rasterizes SVG to 2x PNG (240x120) and warns on unsupported <filter>.
    let mut native_ctx = Context::pure();
    native_ctx.set_compat_mode(CompatMode::Native);
    native_ctx.media.insert(
        "media/diagram-1.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.to_vec(),
        },
    );
    let native_docx = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut native_ctx)
        .unwrap();
    let mut archive = Archive::open(&native_docx, ArchiveLimits::default()).unwrap();
    let png_name = archive
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("word/media/") && name.ends_with(".png"))
        .map(str::to_owned)
        .unwrap();
    assert!(
        !archive
            .entry_names()
            .iter()
            .any(|name| name.ends_with(".svg")),
        "native DOCX should embed PNG instead of raw SVG"
    );
    let png_bytes = archive.read(&png_name).unwrap().unwrap();
    let (dims, mime) = image_size_and_mime(&png_bytes, None);
    assert_eq!(mime, Some("image/png"));
    assert_eq!(dims, Some((240, 120)));
    let types = String::from_utf8(archive.read("[Content_Types].xml").unwrap().unwrap()).unwrap();
    assert!(
        types.contains(&format!(
            "PartName=\"/{png_name}\" ContentType=\"image/png\""
        )),
        "{types}"
    );
    assert!(
        native_ctx
            .diagnostics()
            .iter()
            .any(|d| d.code == "W_SVG_FEATURE_UNSUPPORTED"),
        "expected W_SVG_FEATURE_UNSUPPORTED diagnostic, got {:?}",
        native_ctx.diagnostics()
    );

    // Compat mode keeps the original SVG untouched without rasterizing.
    let mut compat_ctx = Context::pure();
    compat_ctx.set_compat_mode(CompatMode::Pandoc3_14);
    compat_ctx.media.insert(
        "media/diagram-1.svg",
        MediaItem {
            mime_type: "image/svg+xml".into(),
            contents: svg.to_vec(),
        },
    );
    let compat_docx = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut compat_ctx)
        .unwrap();
    let mut compat_archive = Archive::open(&compat_docx, ArchiveLimits::default()).unwrap();
    let svg_name = compat_archive
        .entry_names()
        .into_iter()
        .find(|name| name.starts_with("word/media/") && name.ends_with(".svg"))
        .map(str::to_owned)
        .unwrap();
    assert_eq!(compat_archive.read(&svg_name).unwrap().unwrap(), svg);
    assert!(compat_ctx.diagnostics().is_empty());
}

/// The largest extent that ECMA-376 permits (`ST_PositiveCoordinate`).
const MAX_EMU: i64 = 27_273_042_316_900;

/// The `cx` and `cy` values of an image.
type Extent = (i64, i64);

/// An image, its attributes and its extent.
type SizeCase<'a> = (&'a str, &'a [(&'a str, &'a str)], Extent);

/// Returns the header of a PNG file: `IHDR`, an optional `pHYs` chunk in
/// dots per meter, `IDAT` and `IEND`. The writer reads only the header.
fn png(width: u32, height: u32, density: Option<(u32, u32)>) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, name: &[u8], data: &[u8]) {
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    if let Some((x, y)) = density {
        let mut data = Vec::new();
        data.extend_from_slice(&x.to_be_bytes());
        data.extend_from_slice(&y.to_be_bytes());
        data.push(1);
        chunk(&mut out, b"pHYs", &data);
    }
    chunk(&mut out, b"IDAT", &[]);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Returns the header of a JPEG file with a JFIF segment (`unit` 1 is dots
/// per inch, 2 is dots per centimeter) and a frame header.
fn jpeg(width: u16, height: u16, unit: u8, density: u16) -> Vec<u8> {
    let mut out = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01".to_vec();
    out.push(unit);
    out.extend_from_slice(&density.to_be_bytes());
    out.extend_from_slice(&density.to_be_bytes());
    out.extend_from_slice(b"\x00\x00\xff\xc0\x00\x11\x08");
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(b"\x03\x01\x11\x00\x02\x11\x01\x03\x11\x01\xff\xd9");
    out
}

/// The images of the size tests. The pixel sizes and resolutions are those
/// of the files that gave the <!-- facts:history-start -->Pandoc 3.13<!-- facts:history-end --> measurements.
fn size_test_images() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        // 3779 dots per meter: Pandoc reads 95 dpi.
        ("odd.png", png(333, 77, Some((3779, 3779)))),
        // 2834 dots per meter: Pandoc reads 71 dpi.
        ("big.png", png(4000, 3000, Some((2834, 2834)))),
        ("aniso.png", png(300, 200, Some((2834, 5669)))),
        ("plain.png", png(300, 200, None)),
        // 119 dots per meter: Pandoc reads 3 dpi.
        ("small.png", png(11, 13, Some((119, 119)))),
        // 59 dots per centimeter: Pandoc reads 149 dpi.
        ("cm.jpg", jpeg(300, 200, 2, 59)),
    ]
}

fn sized_image(url: &str, attributes: &[(&str, &str)]) -> weavon_ast::Inline {
    use weavon_ast::{Attr, Inline, Target};

    let attributes = attributes
        .iter()
        .map(|(key, value)| ((*key).into(), (*value).into()))
        .collect();
    Inline::image(
        Attr::new("", vec![], attributes),
        vec![],
        Target::new(url, ""),
    )
}

/// Writes `blocks` with the size test images in the given mode and returns
/// `word/document.xml`.
fn sized_document(
    blocks: Vec<weavon_ast::Block>,
    options: &WriterOptions,
    mode: weavon_core::CompatMode,
    reference: Option<Vec<u8>>,
) -> String {
    let mut files: std::collections::BTreeMap<_, _> = size_test_images()
        .into_iter()
        .map(|(name, bytes)| (name.into(), bytes))
        .collect();
    let mut options = options.clone();
    if let Some(reference) = reference {
        files.insert("ref.docx".into(), reference);
        options.reference_doc = Some("ref.docx".into());
    }
    let host = weavon_core::PureHost {
        files,
        ..weavon_core::PureHost::default()
    };
    let mut context = Context::new(Box::new(host));
    context.set_compat_mode(mode);
    context.state.resource_path = vec![".".into()];
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let bytes = super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap();
    document_xml(&bytes, "word/document.xml")
}

/// Returns the values of the attribute `name` of each element `tag`.
fn attribute_values(xml: &str, tag: &str, name: &str) -> Vec<String> {
    let open = format!("<{tag} ");
    let key = format!(" {name}=\"");
    xml.match_indices(&open)
        .map(|(start, _)| {
            let element = &xml[start..start + xml[start..].find('>').unwrap()];
            let value = &element[element.find(&key).unwrap() + key.len()..];
            value[..value.find('"').unwrap()].to_owned()
        })
        .collect()
}

fn extents(xml: &str) -> Vec<(i64, i64)> {
    let cx = attribute_values(xml, "wp:extent", "cx");
    let cy = attribute_values(xml, "wp:extent", "cy");
    cx.iter()
        .zip(&cy)
        .map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()))
        .collect()
}

fn grid(xml: &str) -> Vec<i64> {
    attribute_values(xml, "w:gridCol", "w:w")
        .iter()
        .map(|value| value.parse().unwrap())
        .collect()
}

/// Each case gives an image, its attributes and the `cx` and `cy` values of
/// `pandoc -t docx` 3.13 with the default reference document (a text width
/// of 420 points). Pandoc truncates; a percentage has priority over an
/// absolute size; one em is 11/64 inch; a number must have digits on both
/// sides of a point.
#[test]
fn compat_image_extents_match_pandoc() {
    use weavon_ast::Block;
    use weavon_core::CompatMode;

    const NATURAL: (i64, i64) = (3_205_212, 741_145);
    let huge = format!("1{}in", "0".repeat(400));
    let cases: &[SizeCase] = &[
        ("odd.png", &[], NATURAL),
        ("odd.png", &[("width", "2in")], (1_828_800, 422_875)),
        ("odd.png", &[("width", "5cm")], (1_799_999, 416_216)),
        ("odd.png", &[("width", "13.37mm")], (481_319, 111_296)),
        ("odd.png", &[("width", "7.3pt")], (92_710, 21_437)),
        ("odd.png", &[("width", "1.1pc")], (167_640, 38_763)),
        ("odd.png", &[("width", "1em")], (157_162, 36_340)),
        ("odd.png", &[("height", "1em")], (679_676, 157_162)),
        ("odd.png", &[("width", "1.5em")], (235_743, 54_511)),
        ("odd.png", &[("height", "120px")], (4_943_103, 1_143_000)),
        ("odd.png", &[("width", "120.5px")], (1_143_000, 264_297)),
        ("odd.png", &[("width", "50%")], (2_667_000, 616_693)),
        ("odd.png", &[("width", "33.3%")], (1_776_221, 410_717)),
        ("odd.png", &[("height", "50%")], (5_334_000, 1_233_387)),
        (
            "odd.png",
            &[("width", "1in"), ("height", "50%")],
            (5_334_000, 1_233_387),
        ),
        (
            "odd.png",
            &[("width", "4in"), ("height", "20em")],
            (3_657_600, 3_143_250),
        ),
        ("odd.png", &[("width", "0in")], (0, 0)),
        ("odd.png", &[("width", "200%")], (5_334_000, 1_233_387)),
        ("odd.png", &[("width", ".5in")], NATURAL),
        ("odd.png", &[("width", "2.in")], NATURAL),
        ("odd.png", &[("width", "1e3px")], NATURAL),
        ("odd.png", &[("width", "-2in")], NATURAL),
        ("odd.png", &[("width", "2 in")], NATURAL),
        ("odd.png", &[("width", "3foo")], NATURAL),
        ("big.png", &[], (5_334_000, 4_000_499)),
        ("big.png", &[("height", "50%")], (3_556_000, 2_667_000)),
        ("aniso.png", &[], (3_863_661, 1_278_881)),
        ("aniso.png", &[("height", "1in")], (1_371_600, 914_400)),
        ("aniso.png", &[("height", "10%")], (1_611_469, 533_400)),
        ("plain.png", &[], (3_810_000, 2_540_000)),
        ("small.png", &[], (3_352_800, 3_962_400)),
        ("small.png", &[("width", "1in")], (914_400, 1_080_654)),
        ("cm.jpg", &[], (1_841_073, 1_227_382)),
        // Pandoc writes 91439999999085600, which Word cannot read.
        (
            "odd.png",
            &[("width", "1in"), ("height", "99999999999in")],
            (914_400, MAX_EMU),
        ),
        ("odd.png", &[("width", huge.as_str())], (5_334_000, 0)),
    ];
    let images = cases
        .iter()
        .map(|(url, attributes, _)| sized_image(url, attributes))
        .collect();
    let xml = sized_document(
        vec![Block::Para(images)],
        &WriterOptions::default(),
        CompatMode::Pandoc3_14,
        None,
    );
    let expected: Vec<_> = cases.iter().map(|(_, _, extent)| *extent).collect();
    assert_eq!(extents(&xml), expected);
    let a_ext = attribute_values(&xml, "a:ext", "cx");
    assert_eq!(a_ext, attribute_values(&xml, "wp:extent", "cx"));
}

/// `--dpi` changes only pixel sizes, not the resolution of an image file.
#[test]
fn compat_image_pixels_follow_the_dpi_option() {
    use weavon_ast::Block;
    use weavon_core::CompatMode;

    for (dpi, width, plain) in [
        (72, "100px", (1_270_000, 846_666)),
        (150, "100px", (609_600, 406_400)),
        (7, "10px", (1_306_285, 870_857)),
        (7, "100px", (5_334_000, 3_556_000)),
    ] {
        let mut options = WriterOptions::default();
        options.dpi = dpi;
        let xml = sized_document(
            vec![Block::Para(vec![
                sized_image("plain.png", &[("width", width)]),
                sized_image("odd.png", &[]),
            ])],
            &options,
            CompatMode::Pandoc3_14,
            None,
        );
        assert_eq!(extents(&xml), [plain, (3_205_212, 741_145)], "dpi {dpi}");
    }
}

/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> takes the text width for images from the first `w:sectPr` of
/// the reference document, in document order: the page width less the left
/// and right margins, divided by 20 and rounded down. Without all three
/// integers, the width is 420 points. Table grids do not change.
#[test]
fn compat_image_text_width_follows_the_first_section_of_the_reference() {
    use weavon_ast::{Block, Inline};
    use weavon_core::CompatMode;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let base = super::DocxWriter
        .write(
            &Pandoc::default(),
            &WriterOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let section = |page: &str, left: &str, right: &str| {
        format!(
            r#"<w:sectPr><w:pgSz w:w="{page}" w:h="15840"/><w:pgMar w:left="{left}" w:right="{right}"/></w:sectPr>"#
        )
    };
    let paragraph = format!(
        "<w:p><w:pPr>{}</w:pPr></w:p>",
        section("15840", "720", "720")
    );
    let cases = [
        (section("12240", "1440", "1440"), (5_943_600, 4_457_699)),
        (section("12250", "1450", "1450"), (5_930_900, 4_448_174)),
        (section(" 12240 ", "1440", "-1440"), (7_772_400, 5_829_299)),
        (section("12240", "1440", "+1440"), (5_334_000, 4_000_499)),
        (
            r#"<w:sectPr><w:pgSz w:w="11906"/></w:sectPr>"#.to_owned(),
            (5_334_000, 4_000_499),
        ),
        (
            format!("{paragraph}{}", section("12240", "1440", "1440")),
            (9_144_000, 6_857_999),
        ),
        (section("3000", "1440", "1440"), (76_200, 57_149)),
        // Pandoc writes a negative extent, which Word cannot read.
        (section("2000", "1440", "1440"), (0, 0)),
    ];
    for (body, expected) in cases {
        let document =
            format!(r#"<w:document xmlns:w="{W}"><w:body><w:p/>{body}</w:body></w:document>"#);
        let reference = replace_entry(&base, "word/document.xml", &document);
        let table = weavon_ast::Table {
            col_specs: vec![weavon_ast::ColSpec::default(); 2],
            ..weavon_ast::Table::default()
        };
        let xml = sized_document(
            vec![
                Block::Para(vec![sized_image("big.png", &[]), Inline::Space]),
                Block::Table(Box::new(table)),
            ],
            &WriterOptions::default(),
            CompatMode::Pandoc3_14,
            Some(reference),
        );
        assert_eq!(extents(&xml), [expected], "{body}");
        assert_eq!(grid(&xml), [3960, 3960], "{body}");
    }
}

/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> sizes table columns for a text width of 7920 twips and
/// truncates. When one width is 0 or missing, all columns get the same
/// width, and the table width is `auto`.
#[test]
fn compat_table_grid_matches_pandoc() {
    use weavon_ast::{Block, ColSpec, ColWidth, Table};
    use weavon_core::CompatMode;

    let table = |widths: Vec<ColWidth>| {
        Block::Table(Box::new(Table {
            col_specs: widths
                .into_iter()
                .map(|width| ColSpec {
                    width,
                    ..ColSpec::default()
                })
                .collect(),
            ..Table::default()
        }))
    };
    let width = ColWidth::ColWidth;
    let default = ColWidth::ColWidthDefault;
    let fixed = r#"<w:tblLayout w:type="fixed" />"#;
    let auto = r#"<w:tblW w:type="auto" w:w="0" />"#;
    let cases: Vec<(Vec<ColWidth>, String, Vec<i64>)> = vec![
        (
            vec![width(0.3), width(0.7)],
            format!(r#"<w:tblW w:type="pct" w:w="5000" />{fixed}"#),
            vec![2376, 5544],
        ),
        (
            vec![width(0.111_111_111_111_111_08); 9],
            format!(r#"<w:tblW w:type="pct" w:w="5000" />{fixed}"#),
            vec![879; 9],
        ),
        (
            vec![width(0.333_333); 3],
            format!(r#"<w:tblW w:type="pct" w:w="5000" />{fixed}"#),
            vec![2639; 3],
        ),
        (vec![default; 17], auto.to_owned(), vec![465; 17]),
        (
            vec![width(0.123_45), default],
            format!("{auto}{fixed}"),
            vec![3960, 3960],
        ),
        (
            vec![width(0.5), width(0.0)],
            format!("{auto}{fixed}"),
            vec![3960, 3960],
        ),
        (
            vec![width(1.5)],
            format!(r#"<w:tblW w:type="pct" w:w="7500" />{fixed}"#),
            vec![11880],
        ),
        (
            vec![width(0.0001), width(0.000_09)],
            format!(r#"<w:tblW w:type="pct" w:w="1" />{fixed}"#),
            vec![0, 0],
        ),
        // Pandoc writes negative widths, which Word cannot read.
        (
            vec![width(-0.5), width(-0.5)],
            format!("{auto}{fixed}"),
            vec![3960, 3960],
        ),
    ];
    for (widths, properties, expected) in cases {
        let label = format!("{widths:?}");
        let xml = sized_document(
            vec![table(widths)],
            &WriterOptions::default(),
            CompatMode::Pandoc3_14,
            None,
        );
        assert!(xml.contains(&properties), "{label}: {xml}");
        assert_eq!(grid(&xml), expected, "{label}");
    }
}

/// In a figure with `n` blocks, <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> scales each image by `1 / n`: a
/// missing width becomes `100 / n` percent. Pandoc writes the scaled length
/// with 5 decimals (rounded half to even) and reads it again, and it rounds
/// pixels half to even. The grid columns are `7920 / n` twips, rounded down.
#[test]
fn compat_figure_images_scale_with_the_number_of_blocks() {
    use weavon_ast::{Attr, Block, Caption, Inline};
    use weavon_core::CompatMode;

    let caption = Caption {
        short: None,
        long: vec![Block::Plain(vec![Inline::Str("cap".into())])],
    };
    let figure = |blocks: Vec<Block>| Block::figure(Attr::default(), caption.clone(), blocks);
    let plain =
        |attributes: &[(&str, &str)]| Block::Plain(vec![sized_image("odd.png", attributes)]);
    let cases: Vec<(Block, Vec<i64>, Vec<Extent>)> = vec![
        (
            figure(vec![plain(&[]), plain(&[]), plain(&[])]),
            vec![2640; 3],
            vec![(1_777_999, 411_129); 3],
        ),
        (
            figure(vec![plain(&[("width", "1in")]); 3]),
            vec![2640; 3],
            vec![(304_796, 70_478); 3],
        ),
        (
            figure(vec![plain(&[("height", "1in")]); 3]),
            vec![2640; 3],
            vec![(1_777_999, 411_129); 3],
        ),
        (
            figure(vec![plain(&[("width", "6pc")]); 3]),
            vec![2640; 3],
            vec![(304_800, 70_479); 3],
        ),
        (
            figure(vec![plain(&[("width", "101px")]); 2]),
            vec![3960; 2],
            vec![(476_250, 110_123); 2],
        ),
        (
            figure(vec![plain(&[("width", "103px")]); 2]),
            vec![3960; 2],
            vec![(495_300, 114_528); 2],
        ),
        // 0.2% / 3 has the scientific form 6.666666666666667e-2%, so Pandoc
        // ignores it.
        (
            figure(vec![plain(&[("width", "0.2%")]); 3]),
            vec![2640; 3],
            vec![(3_205_212, 741_145); 3],
        ),
        (
            figure(vec![Block::Plain(vec![
                sized_image("odd.png", &[("width", "0.123455in")]),
                sized_image("odd.png", &[("width", "0.123445in")]),
                sized_image("odd.png", &[("width", "1.234565cm")]),
            ])]),
            vec![7920],
            vec![(112_891, 26_104), (112_873, 26_099), (444_441, 102_768)],
        ),
        (
            figure(vec![figure(vec![plain(&[]), plain(&[])]), plain(&[])]),
            vec![3960, 3960, 3960, 3960],
            vec![
                (1_333_500, 308_346),
                (1_333_500, 308_346),
                (2_667_000, 616_693),
            ],
        ),
        (
            figure(vec![Block::Para(vec![Inline::Str("t".into())]); 17]),
            vec![465; 17],
            vec![],
        ),
    ];
    for (index, (block, columns, expected)) in cases.into_iter().enumerate() {
        let xml = sized_document(
            vec![block],
            &WriterOptions::default(),
            CompatMode::Pandoc3_14,
            None,
        );
        assert_eq!(grid(&xml), columns, "case {index}");
        assert_eq!(extents(&xml), expected, "case {index}");
    }
}

/// Native mode keeps its own sizes: the resolution without truncation, the
/// text width of the reference document, and rounding. Only a value outside
/// the range of `ST_PositiveCoordinate` changes.
#[test]
fn native_image_sizes_stay_and_stay_in_range() {
    use weavon_ast::{Attr, Block, Caption};
    use weavon_core::CompatMode;

    let xml = sized_document(
        vec![
            Block::Para(vec![
                sized_image("odd.png", &[]),
                sized_image("odd.png", &[("width", "1em")]),
                sized_image("odd.png", &[("width", "1in"), ("height", "99999999999in")]),
            ]),
            Block::figure(
                Attr::default(),
                Caption::default(),
                vec![Block::Plain(vec![sized_image("odd.png", &[])]); 2],
            ),
        ],
        &WriterOptions::default(),
        CompatMode::Native,
        None,
    );
    assert_eq!(
        extents(&xml),
        [
            (3_172_268, 733_527),
            (3_172_268, 733_527),
            (914_400, MAX_EMU),
            (3_172_268, 733_527),
            (3_172_268, 733_527),
        ]
    );
    assert_eq!(grid(&xml), [3960, 3960]);
}

#[test]
fn yaml_toc_metadata_writes_toc_field_in_compat_and_native() {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};
    use weavon_core::CompatMode;

    let read_doc_xml = |bytes: &[u8]| {
        let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
        String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap()
    };
    let mut doc = Pandoc {
        blocks: vec![Block::header(
            1,
            Attr::new("a", vec![], vec![]),
            vec![Inline::Str("A".into())],
        )],
        ..Pandoc::default()
    };
    doc.meta.insert("toc", MetaValue::MetaBool(true));

    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let mut context = Context::pure().with_compat(mode);
        let bytes = super::DocxWriter
            .write(&doc, &WriterOptions::default(), &mut context)
            .unwrap();
        let xml = read_doc_xml(&bytes);
        assert!(
            xml.contains(r#"TOC \o &quot;1-3&quot; \h \z \u"#),
            "{mode:?}: missing TOC field in {xml}"
        );
        assert!(xml.contains("<w:sdt>"), "{mode:?}: {xml}");
    }

    doc.meta.insert("toc", MetaValue::MetaBool(false));
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let mut context = Context::pure().with_compat(mode);
        let bytes = super::DocxWriter
            .write(&doc, &WriterOptions::default(), &mut context)
            .unwrap();
        let xml = read_doc_xml(&bytes);
        assert!(
            !xml.contains("TOC \\o"),
            "{mode:?}: unexpected TOC in {xml}"
        );
    }
}

#[test]
fn yaml_toc_lof_lot_match_pandoc_3_14_truthiness_and_var_precedence() {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};
    use weavon_core::CompatMode;
    use weavon_templates::Val;

    let read_doc_xml = |bytes: &[u8]| {
        let mut archive = Archive::open(bytes, ArchiveLimits::default()).unwrap();
        String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap()
    };

    let base_doc = || Pandoc {
        blocks: vec![Block::header(
            1,
            Attr::new("a", vec![], vec![]),
            vec![Inline::Str("A".into())],
        )],
        ..Pandoc::default()
    };

    // YAML `toc: true` + `-V toc=false` still emits TOC in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
    let mut doc = base_doc();
    doc.meta.insert("toc", MetaValue::MetaBool(true));
    let mut opts = WriterOptions::default();
    opts.variables.insert("toc", Val::Bool(false));
    let xml = read_doc_xml(
        &super::DocxWriter
            .write(
                &doc,
                &opts,
                &mut Context::pure().with_compat(CompatMode::Pandoc3_14),
            )
            .unwrap(),
    );
    assert!(xml.contains("Table of Contents"), "{xml}");

    // Quoted `"false"` (both MetaString and MetaInlines) is truthy in <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.
    for (field, gallery) in [
        ("toc", "Table of Contents"),
        ("lof", "List of Figures"),
        ("lot", "List of Tables"),
    ] {
        for value in [
            MetaValue::MetaString("false".into()),
            MetaValue::MetaInlines(vec![Inline::Str("false".into())]),
        ] {
            let mut doc = base_doc();
            doc.meta.insert(field, value);
            let xml = read_doc_xml(
                &super::DocxWriter
                    .write(
                        &doc,
                        &WriterOptions::default(),
                        &mut Context::pure().with_compat(CompatMode::Pandoc3_14),
                    )
                    .unwrap(),
            );
            assert!(xml.contains(gallery), "{field}: missing {gallery} in {xml}");
        }

        // Empty string, empty list, or `-V <field>=MARKER` must not emit or leak raw text.
        for value in [
            MetaValue::MetaString(String::new().into()),
            MetaValue::MetaList(vec![MetaValue::MetaString("LEAK_MARKER".into())]),
        ] {
            let mut doc = base_doc();
            doc.meta.insert(field, value);
            let xml = read_doc_xml(
                &super::DocxWriter
                    .write(
                        &doc,
                        &WriterOptions::default(),
                        &mut Context::pure().with_compat(CompatMode::Pandoc3_14),
                    )
                    .unwrap(),
            );
            assert!(
                !xml.contains(gallery),
                "{field}: unexpected {gallery} in {xml}"
            );
            assert!(
                !xml.contains("LEAK_MARKER"),
                "{field}: leaked value in {xml}"
            );
        }

        let mut opts = WriterOptions::default();
        opts.variables.insert(field, Val::text("LEAK_VAR"));
        let xml = read_doc_xml(
            &super::DocxWriter
                .write(
                    &base_doc(),
                    &opts,
                    &mut Context::pure().with_compat(CompatMode::Pandoc3_14),
                )
                .unwrap(),
        );
        assert!(
            !xml.contains(gallery),
            "{field}: unexpected {gallery} in {xml}"
        );
        assert!(!xml.contains("LEAK_VAR"), "{field}: leaked var in {xml}");
    }
}

#[test]
fn equation_number_splitting_requires_parenthesized_label_for_quad_and_qquad() {
    use super::inlines::split_equation_number;
    use std::borrow::Cow;

    assert_eq!(
        split_equation_number(r"E = mc^2 \qquad (1)"),
        Some((r"E = mc^2", Cow::Borrowed("(1)")))
    );
    assert_eq!(
        split_equation_number(r"a^2 + b^2 = c^2 \quad (2.3)"),
        Some((r"a^2 + b^2 = c^2", Cow::Borrowed("(2.3)")))
    );
    assert_eq!(
        split_equation_number(r"x + y = z \qquad (A.1)"),
        Some((r"x + y = z", Cow::Borrowed("(A.1)")))
    );

    // Math expressions and non-label trailing clauses must stay inside the equation.
    for expr in [
        r"x = 1 \qquad y^2 = 4",
        r"x = 1 \quad (y + 1)^2 = 4",
        r"f(x) = 0 \quad (x > 0)",
        r"x = 1 \qquad (x)",
        r"x = 1 \quad [1]",
    ] {
        assert_eq!(
            split_equation_number(expr),
            None,
            "expression must not split as an equation number: {expr}"
        );
    }

    // End-to-end check that display math with \qquad y^2 = 4 stays inside OMML.
    let doc = weavon_ast::Pandoc {
        blocks: vec![weavon_ast::Block::Para(vec![weavon_ast::Inline::Math(
            weavon_ast::MathType::DisplayMath,
            r"x = 1 \qquad y^2 = 4".into(),
        )])],
        ..weavon_ast::Pandoc::default()
    };
    let bytes = super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(weavon_core::CompatMode::Native),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        !xml.contains("<w:t>y^2 = 4</w:t>"),
        "math clause after \\qquad must stay in OMML instead of plain text: {xml}"
    );
}

#[test]
fn native_docx_emits_rtl_bidi_table_and_complex_script_styles() {
    use weavon_ast::{
        Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Meta, MetaValue, Pandoc,
        Row, Table, TableBody, TableFoot, TableHead,
    };
    use weavon_core::CompatMode;

    let mut meta = Meta::default();
    meta.0.insert(
        "title".into(),
        MetaValue::MetaInlines(vec![Inline::Str("تقرير".into())]),
    );
    meta.0.insert(
        "author".into(),
        MetaValue::MetaInlines(vec![Inline::Str("أحمد".into())]),
    );
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ar".into()));
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));

    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let table = Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            },
        ],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("أ"), cell("ب")],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("1"), cell("2")],
            }],
        }],
        foot: TableFoot::default(),
    };
    let doc = Pandoc {
        meta,
        blocks: vec![
            Block::header(1, Attr::default(), vec![Inline::Str("مقدمة".into())]),
            Block::Para(vec![Inline::Str("مرحبا".into())]),
            Block::Table(Box::new(table)),
        ],
    };

    let bytes = super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    let styles = String::from_utf8(archive.read("word/styles.xml").unwrap().unwrap()).unwrap();

    assert!(
        xml.contains(r#"<w:pStyle w:val="Title" /><w:bidi />"#),
        "Title paragraph must carry w:bidi: {xml}"
    );
    assert!(
        xml.contains(r#"<w:pStyle w:val="Author" /><w:bidi />"#),
        "Author paragraph must carry w:bidi: {xml}"
    );
    assert!(
        xml.contains(r#"<w:pStyle w:val="Heading1" /><w:bidi />"#),
        "Heading1 paragraph must carry w:bidi: {xml}"
    );
    assert!(xml.contains("<w:rtl />"), "RTL runs must emit w:rtl: {xml}");
    assert!(
        xml.contains("<w:bidiVisual />"),
        "RTL table must emit w:bidiVisual: {xml}"
    );
    assert!(
        xml.contains(r#"<w:lang w:val="ar" w:bidi="ar" />"#),
        "Arabic runs must set w:bidi on w:lang: {xml}"
    );
    assert!(styles.contains("<w:szCs "), "{styles}");
    assert!(styles.contains("<w:bCs />"), "{styles}");
    assert!(styles.contains(r#"w:eastAsia="Calibri""#), "{styles}");
    assert!(styles.contains(r#"w:cs="Calibri""#), "{styles}");

    // Compat mode must remain unchanged for <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> parity.
    let compat_bytes = super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc3_14),
        )
        .unwrap();
    let mut compat_archive = weavon_archive::zip::Archive::open(
        &compat_bytes,
        weavon_archive::zip::ArchiveLimits::default(),
    )
    .unwrap();
    let compat_xml =
        String::from_utf8(compat_archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(!compat_xml.contains("<w:bidiVisual />"), "{compat_xml}");
    assert!(!compat_xml.contains(r#"w:bidi="ar""#), "{compat_xml}");
}

#[test]
fn native_docx_handles_heading_rtl_attr_cjk_lang_and_hangul_jamo() {
    use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
    use weavon_core::CompatMode;

    let mut meta = Meta::default();
    meta.0
        .insert("lang".into(), MetaValue::MetaString("zh-CN".into()));
    let nfd_korean = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8}\u{110B}\u{1165}";
    let doc = Pandoc {
        meta,
        blocks: vec![
            Block::header(
                1,
                Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
                vec![Inline::Str("عنوان".into())],
            ),
            Block::Para(vec![Inline::Str(nfd_korean.into())]),
        ],
    };

    let bytes = super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        xml.contains(r#"<w:pStyle w:val="Heading1" /><w:bidi />"#),
        "RTL heading attribute must emit w:bidi: {xml}"
    );
    assert!(
        xml.contains(r#"<w:lang w:val="zh-CN" w:eastAsia="zh-CN" />"#),
        "CJK lang must emit w:eastAsia: {xml}"
    );
    assert!(
        xml.contains(r#"<w:rFonts w:hint="eastAsia" />"#),
        "Hangul Jamo NFD text must emit eastAsia font hint: {xml}"
    );
}

#[test]
fn compat_docx_does_not_split_hangul_jamo_runs() {
    use weavon_ast::{Block, Inline, Meta, Pandoc};
    use weavon_core::CompatMode;

    let text = "abc \u{1112}\u{1161}\u{11AB} xyz";
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![Inline::Str(text.into())])],
    };

    let bytes = super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc3_14),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        !xml.contains(r#"w:hint="eastAsia""#),
        "compat mode must not split Hangul Jamo into eastAsia run: {xml}"
    );
    assert!(
        xml.contains(&format!(r#"<w:t xml:space="preserve">{text}</w:t>"#)),
        "compat mode must preserve single run for Hangul Jamo text: {xml}"
    );
}

#[test]
fn native_docx_rtl_does_not_mark_strongly_ltr_runs_rtl() {
    use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc};
    use weavon_core::CompatMode;

    let mut meta = Meta::default();
    meta.0
        .insert("dir".into(), MetaValue::MetaString("rtl".into()));
    meta.0
        .insert("lang".into(), MetaValue::MetaString("ar".into()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![
            Inline::Str("مرحبا".into()),
            Inline::Space,
            Inline::Str("hello".into()),
            Inline::Space,
            Inline::Str("عالم".into()),
            Inline::Space,
            Inline::span(
                Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
                vec![Inline::Str("123".into())],
            ),
        ])],
    };

    let bytes = super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();

    assert!(
        xml.contains("<w:bidi />"),
        "RTL paragraph must keep w:bidi: {xml}"
    );
    // Extract each `<w:r>...</w:r>` run and verify `<w:rtl />` compliance.
    let runs: Vec<&str> = xml.split("<w:r>").skip(1).collect();
    let arabic_run = runs
        .iter()
        .find(|r| r.contains("مرحبا"))
        .copied()
        .unwrap_or("");
    let english_run = runs
        .iter()
        .find(|r| r.contains("hello"))
        .copied()
        .unwrap_or("");
    let digits_span_run = runs
        .iter()
        .find(|r| r.contains("123"))
        .copied()
        .unwrap_or("");
    assert!(
        arabic_run.contains("<w:rtl />"),
        "Arabic run must carry w:rtl: {arabic_run}"
    );
    assert!(
        !english_run.contains("<w:rtl />"),
        "Strongly LTR English run must not carry w:rtl: {english_run}"
    );
    assert!(
        digits_span_run.contains("<w:rtl />"),
        "Neutral-only explicit dir=\"rtl\" span must carry w:rtl: {digits_span_run}"
    );
}

#[test]
fn native_docx_propagates_rtl_table_dir_to_above_and_below_captions() {
    use weavon_ast::{
        Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Meta, Pandoc, Row, Table,
        TableBody, TableFoot, TableHead,
    };
    use weavon_core::{CaptionPosition, CompatMode};

    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let table = Table {
        attr: Attr::new("", vec![], vec![("dir".into(), "rtl".into())]),
        caption: Caption {
            short: None,
            long: vec![Block::Plain(vec![Inline::Str("عنوان الجدول".into())])],
        },
        col_specs: vec![ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }],
        head: TableHead {
            attr: Attr::default(),
            rows: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("عمود")],
            }],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![cell("قيمة")],
            }],
        }],
        foot: TableFoot::default(),
    };
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Table(Box::new(table))],
    };

    for position in [CaptionPosition::CaptionAbove, CaptionPosition::CaptionBelow] {
        let mut opts = WriterOptions::default();
        opts.table_caption_position = position;
        let bytes = super::DocxWriter
            .write(
                &doc,
                &opts,
                &mut Context::pure().with_compat(CompatMode::Native),
            )
            .unwrap();
        let mut archive = weavon_archive::zip::Archive::open(
            &bytes,
            weavon_archive::zip::ArchiveLimits::default(),
        )
        .unwrap();
        let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
        assert!(
            xml.contains(r#"<w:pStyle w:val="TableCaption" /><w:bidi />"#),
            "RTL table caption ({position:?}) must carry w:bidi: {xml}"
        );
        let cap_para = xml
            .split("<w:p>")
            .skip(1)
            .find(|p| p.contains("عنوان الجدول"))
            .unwrap_or("");
        assert!(
            cap_para.contains("<w:rtl />"),
            "RTL Arabic table caption ({position:?}) must carry w:rtl: {cap_para}"
        );
    }
}

#[test]
fn native_round_trip_keeps_code_blocks_inside_blockquotes_and_list_items() {
    use weavon_ast::{Attr, Block, Inline, Meta};
    use weavon_core::{BinaryReader, CompatMode, ReaderOptions};

    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![
            Block::BulletList(vec![vec![
                Block::Para(vec![Inline::Str("First".into())]),
                Block::BlockQuote(vec![
                    Block::Para(vec![Inline::Str("Quote".into())]),
                    Block::code_block(Attr::default(), "code".into()),
                ]),
            ]]),
            Block::BlockQuote(vec![
                Block::code_block(Attr::default(), "line1\nline2".into()),
                Block::Para(vec![Inline::Str("After".into())]),
            ]),
        ],
    };

    let mut write_ctx = Context::pure().with_compat(CompatMode::Native);
    let bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut write_ctx)
        .unwrap();

    let mut read_ctx = Context::pure().with_compat(CompatMode::Native);
    let round_tripped = crate::DocxReader
        .read(&bytes, &ReaderOptions::default(), &mut read_ctx)
        .unwrap();
    assert_eq!(round_tripped.blocks, doc.blocks);

    // Compat mode continues to emit <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->'s `SourceCode` style.
    let mut compat_ctx = Context::pure().with_compat(CompatMode::Pandoc3_14);
    let compat_bytes = super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut compat_ctx)
        .unwrap();
    let mut archive = weavon_archive::zip::Archive::open(
        &compat_bytes,
        weavon_archive::zip::ArchiveLimits::default(),
    )
    .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        !xml.contains("BlockQuoteSourceCode"),
        "compat mode must not emit BlockQuoteSourceCode: {xml}"
    );
}

#[test]
fn compat_docx_japanese_kana_run_splitting_matches_pandoc() {
    use weavon_ast::{Block, Inline, Meta, Pandoc};
    use weavon_core::CompatMode;

    // <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> only emits `w:hint="eastAsia"` for CJK Unified Ideographs /
    // Fullwidth / Compatibility ranges, not Hiragana, Katakana, or CJK punctuation.
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![
            Inline::Str("これはテストです。This".into()),
            Inline::Space,
            Inline::Str("is".into()),
            Inline::Space,
            Inline::Str("a".into()),
            Inline::Space,
            Inline::Str("test.".into()),
            Inline::Space,
            Inline::Str("日本語".into()),
        ])],
    };

    let bytes = super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc3_14),
        )
        .unwrap();
    let mut archive =
        weavon_archive::zip::Archive::open(&bytes, weavon_archive::zip::ArchiveLimits::default())
            .unwrap();
    let xml = String::from_utf8(archive.read("word/document.xml").unwrap().unwrap()).unwrap();
    assert!(
        xml.contains(r#"<w:t xml:space="preserve">これはテストです。This is a test. </w:t>"#),
        "compat mode must keep Hiragana/Katakana + Latin in one run like Pandoc: {xml}"
    );
    assert!(
        xml.contains(
            r#"<w:rPr><w:rFonts w:hint="eastAsia" /></w:rPr><w:t xml:space="preserve">日本語</w:t>"#
        ),
        "compat mode must emit eastAsia hint for Kanji run: {xml}"
    );

    // `split_equation_number` handles both `\tag{1}` (with parens) and `\tag*{1}` (without).
    use super::inlines::split_equation_number;
    assert_eq!(
        split_equation_number(r"a = b \tag{1}"),
        Some(("a = b", std::borrow::Cow::Owned("(1)".into())))
    );
    assert_eq!(
        split_equation_number(r"a = b \tag*{*}"),
        Some(("a = b", std::borrow::Cow::Borrowed("*")))
    );
}
