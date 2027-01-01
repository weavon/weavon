use super::*;

#[test]
fn writer_limits_work_on_a_two_mib_stack() {
    use weavon_ast::{Alignment, Block, Cell, ColSpec, ColWidth, Inline, Row, Table};
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let mut context = Context::pure();
            let options = WriterOptions::default();
            let writer = super::super::DocxWriter;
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
                ]
                .into(),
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

    let output = super::super::DocxWriter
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
fn native_settings_ask_word_for_its_current_layout_rules() {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    use weavon_core::CompatMode;

    let settings = |mode| {
        let mut context = Context::pure();
        context.set_compat_mode(mode);
        let output = super::super::DocxWriter
            .write(&Pandoc::default(), &WriterOptions::default(), &mut context)
            .unwrap();
        let mut archive = Archive::open(&output, ArchiveLimits::default()).unwrap();
        String::from_utf8(archive.read("word/settings.xml").unwrap().unwrap()).unwrap()
    };
    let native = settings(CompatMode::Native);
    assert!(
        native.contains(concat!(
            r#"</w:footnotePr><w:compat><w:compatSetting w:name="compatibilityMode" "#,
            r#"w:uri="http://schemas.microsoft.com/office/word" w:val="15" /></w:compat></w:settings>"#
        )),
        "{native}"
    );
    assert!(!settings(CompatMode::Pandoc).contains("compat"));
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
    let output = super::super::DocxWriter
        .write(&doc, &options, &mut ctx)
        .unwrap();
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
    let output = super::super::DocxWriter
        .write(&doc, &options, &mut ctx)
        .unwrap();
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

    let output = super::super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap();
    let xml = document_xml(&output, "word/document.xml");
    assert!(xml.contains(">Figure index</w:t>"));
    assert!(xml.contains(">Table index</w:t>"));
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
                }]
                .into(),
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
    let bytes = super::super::DocxWriter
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
    let bytes = super::super::DocxWriter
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
    let bytes = super::super::DocxWriter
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
    super::super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap();
    options.template = Some(template("<doc>$body$$body$</doc>"));
    let error = super::super::DocxWriter
        .write(&doc, &options, &mut context)
        .unwrap_err();
    assert_eq!(error.to_string(), "DOCX output exceeds the byte limit.");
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

#[test]
fn settings_have_an_empty_rsids_element_when_the_reference_has_none() {
    let base = super::super::DocxWriter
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

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> adds the `SourceCode` paragraph style that a reference lacks
/// when highlighting is on, based on `Normal` and linked to the verbatim
/// character style.
#[test]
fn highlighting_adds_a_linked_source_code_style() {
    let base = super::super::DocxWriter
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
        let bytes = super::super::DocxWriter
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

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes the section of its default reference document with
/// the indentation of the text nodes inside the footnote properties.
#[test]
fn the_default_section_keeps_the_reference_indentation() {
    let bytes = super::super::DocxWriter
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

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> sizes table columns for a text width of 7920 twips and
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
            bodies: vec![weavon_ast::TableBody {
                body: vec![weavon_ast::Row::default()],
                ..weavon_ast::TableBody::default()
            }],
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
            CompatMode::Pandoc,
            None,
        );
        assert!(xml.contains(&properties), "{label}: {xml}");
        assert_eq!(grid(&xml), expected, "{label}");
    }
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

    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        let mut context = Context::pure().with_compat(mode);
        let bytes = super::super::DocxWriter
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
    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        let mut context = Context::pure().with_compat(mode);
        let bytes = super::super::DocxWriter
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

    // YAML `toc: true` + `-V toc=false` still emits TOC in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    let mut doc = base_doc();
    doc.meta.insert("toc", MetaValue::MetaBool(true));
    let mut opts = WriterOptions::default();
    opts.variables.insert("toc", Val::Bool(false));
    let xml = read_doc_xml(
        &super::super::DocxWriter
            .write(
                &doc,
                &opts,
                &mut Context::pure().with_compat(CompatMode::Pandoc),
            )
            .unwrap(),
    );
    assert!(xml.contains("Table of Contents"), "{xml}");

    // Quoted `"false"` (both MetaString and MetaInlines) is truthy in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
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
                &super::super::DocxWriter
                    .write(
                        &doc,
                        &WriterOptions::default(),
                        &mut Context::pure().with_compat(CompatMode::Pandoc),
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
                &super::super::DocxWriter
                    .write(
                        &doc,
                        &WriterOptions::default(),
                        &mut Context::pure().with_compat(CompatMode::Pandoc),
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
            &super::super::DocxWriter
                .write(
                    &base_doc(),
                    &opts,
                    &mut Context::pure().with_compat(CompatMode::Pandoc),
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
    use super::super::inlines::split_equation_number;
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
    let bytes = super::super::DocxWriter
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
    let bytes = super::super::DocxWriter
        .write(&doc, &WriterOptions::default(), &mut write_ctx)
        .unwrap();

    let mut read_ctx = Context::pure().with_compat(CompatMode::Native);
    let round_tripped = crate::DocxReader
        .read(&bytes, &ReaderOptions::default(), &mut read_ctx)
        .unwrap();
    assert_eq!(round_tripped.blocks, doc.blocks);

    // Compat mode continues to emit <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->'s `SourceCode` style.
    let mut compat_ctx = Context::pure().with_compat(CompatMode::Pandoc);
    let compat_bytes = super::super::DocxWriter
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
fn non_block_abstract_metadata_never_emits_bare_runs_in_body() {
    use weavon_archive::xml::{XmlBudget, XmlOptions};
    use weavon_ast::{Block, Inline, Meta, MetaValue};
    use weavon_core::CompatMode;

    let mut list_meta = Meta::default();
    list_meta.0.insert(
        "title".into(),
        MetaValue::MetaInlines(vec![Inline::Str("T".into())]),
    );
    list_meta.0.insert(
        "abstract".into(),
        MetaValue::MetaList(vec![
            MetaValue::MetaInlines(vec![Inline::Str("First".into())]),
            MetaValue::MetaInlines(vec![Inline::Str("Second".into())]),
        ]),
    );
    let doc = Pandoc {
        meta: list_meta,
        blocks: vec![Block::Para(vec![Inline::Str("body".into())])],
    };

    let compat_bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc),
        )
        .unwrap();
    let compat_xml = document_xml(&compat_bytes, "word/document.xml");
    let compat_parsed = XmlBudget::default()
        .parse(&compat_xml, XmlOptions::default())
        .unwrap();
    let compat_body = compat_parsed.root.children_local("body").next().unwrap();
    let compat_tags: Vec<&str> = compat_body
        .elements()
        .map(|el| el.name.local.as_str())
        .collect();
    assert_eq!(compat_tags, vec!["p", "p", "sectPr"], "{compat_xml}");
    assert!(!compat_xml.contains(">First<"), "{compat_xml}");

    let native_bytes = super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let native_xml = document_xml(&native_bytes, "word/document.xml");
    let native_parsed = XmlBudget::default()
        .parse(&native_xml, XmlOptions::default())
        .unwrap();
    let native_body = native_parsed.root.children_local("body").next().unwrap();
    let native_tags: Vec<&str> = native_body
        .elements()
        .map(|el| el.name.local.as_str())
        .collect();
    assert!(
        native_tags.iter().all(|tag| matches!(*tag, "p" | "sectPr")),
        "unexpected bare elements in w:body: {native_tags:?}\n{native_xml}"
    );
    assert!(
        native_xml.contains("First") && native_xml.contains("Second"),
        "{native_xml}"
    );

    for bad_abstract in [
        MetaValue::MetaBool(true),
        MetaValue::MetaMap(weavon_ast::OrderedMap::new()),
    ] {
        let mut meta = Meta::default();
        meta.0.insert("abstract".into(), bad_abstract);
        let bad_doc = Pandoc {
            meta,
            blocks: vec![Block::Para(vec![Inline::Str("body".into())])],
        };
        for mode in [CompatMode::Pandoc, CompatMode::Native] {
            let bytes = super::super::DocxWriter
                .write(
                    &bad_doc,
                    &WriterOptions::default(),
                    &mut Context::pure().with_compat(mode),
                )
                .unwrap();
            let xml = document_xml(&bytes, "word/document.xml");
            let parsed = XmlBudget::default()
                .parse(&xml, XmlOptions::default())
                .unwrap();
            let body = parsed.root.children_local("body").next().unwrap();
            assert!(
                body.elements()
                    .all(|el| matches!(el.name.local.as_str(), "p" | "sectPr")),
                "{xml}"
            );
            assert!(!xml.contains("AbstractTitle"), "{xml}");
        }
    }
}

#[test]
fn abstract_list_footnote_emits_once_in_native_and_never_in_compat() {
    use weavon_ast::{Block, Inline, Meta, MetaValue};
    use weavon_core::CompatMode;

    let mut note_meta = Meta::default();
    note_meta.0.insert(
        "abstract".into(),
        MetaValue::MetaList(vec![
            MetaValue::MetaInlines(vec![
                Inline::Str("Mark".into()),
                Inline::Note(vec![Block::Para(vec![Inline::Str("UniqueNote".into())])]),
            ]),
            MetaValue::MetaInlines(vec![Inline::Str("Second".into())]),
        ]),
    );
    let note_doc = Pandoc {
        meta: note_meta,
        blocks: vec![Block::Para(vec![Inline::Str("Content".into())])],
    };

    let native_bytes = super::super::DocxWriter
        .write(
            &note_doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Native),
        )
        .unwrap();
    let native_doc_xml = document_xml(&native_bytes, "word/document.xml");
    let native_fn_xml = document_xml(&native_bytes, "word/footnotes.xml");
    assert_eq!(
        native_doc_xml.matches("<w:footnoteReference ").count(),
        1,
        "{native_doc_xml}"
    );
    assert_eq!(
        native_fn_xml.matches("UniqueNote").count(),
        1,
        "{native_fn_xml}"
    );

    let compat_bytes = super::super::DocxWriter
        .write(
            &note_doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(CompatMode::Pandoc),
        )
        .unwrap();
    let compat_doc_xml = document_xml(&compat_bytes, "word/document.xml");
    let compat_fn_xml = document_xml(&compat_bytes, "word/footnotes.xml");
    assert_eq!(
        compat_doc_xml.matches("<w:footnoteReference ").count(),
        0,
        "{compat_doc_xml}"
    );
    assert_eq!(
        compat_fn_xml.matches("UniqueNote").count(),
        0,
        "{compat_fn_xml}"
    );
}

#[test]
fn header_row_span_never_drops_body_cells_in_docx() {
    use weavon_ast::{
        Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Pandoc, Row, Table,
        TableBody, TableFoot, TableHead,
    };
    use weavon_core::CompatMode;

    let cell = |text: &str, row_span: i64| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let doc = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            }]
            .into(),
            head: TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![cell("Region", 2)],
                }],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body: vec![
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("North100", 1)],
                    },
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("South200", 1)],
                    },
                ],
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        let mut ctx = Context::pure().with_compat(mode);
        let bytes = super::super::DocxWriter
            .write(&doc, &WriterOptions::default(), &mut ctx)
            .unwrap();
        let xml = document_xml(&bytes, "word/document.xml");
        assert!(
            xml.contains("Region") && xml.contains("North100") && xml.contains("South200"),
            "{mode:?}: body cell dropped:\n{xml}"
        );
    }
}

#[test]
fn mixed_header_and_body_row_spans_never_drop_later_cells_in_docx() {
    use weavon_ast::{
        Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Inline, Pandoc, Row, Table,
        TableBody, TableFoot, TableHead,
    };
    use weavon_core::CompatMode;

    let cell = |text: &str, row_span: i64| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span,
        col_span: 1,
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
    };
    let doc = Pandoc {
        blocks: vec![Block::Table(Box::new(Table {
            attr: Attr::default(),
            caption: Caption::default(),
            col_specs: vec![
                ColSpec {
                    align: Alignment::AlignDefault,
                    width: ColWidth::ColWidthDefault,
                };
                3
            ]
            .into(),
            head: TableHead {
                attr: Attr::default(),
                rows: vec![Row {
                    attr: Attr::default(),
                    cells: vec![cell("H1", 3), cell("H2", 1), cell("H3", 1)],
                }],
            },
            bodies: vec![TableBody {
                attr: Attr::default(),
                row_head_columns: 0,
                head: Vec::new(),
                body: vec![
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("B", 2), cell("C", 1)],
                    },
                    Row {
                        attr: Attr::default(),
                        cells: vec![cell("E", 1), cell("F", 1)],
                    },
                ],
            }],
            foot: TableFoot::default(),
        }))],
        ..Pandoc::default()
    };
    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        let mut ctx = Context::pure().with_compat(mode);
        let bytes = super::super::DocxWriter
            .write(&doc, &WriterOptions::default(), &mut ctx)
            .unwrap();
        let xml = document_xml(&bytes, "word/document.xml");
        for label in ["H1", "H2", "H3", "B", "C", "E", "F"] {
            assert!(
                xml.contains(&format!(">{label}</w:t>")),
                "{mode:?}: missing cell {label}:\n{xml}"
            );
        }
    }
}
