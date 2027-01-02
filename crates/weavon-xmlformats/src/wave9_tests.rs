use weavon_ast::*;
use weavon_core::{Context, Reader, ReaderOptions, Sources, WrapOption, WriterOptions};
use weavon_templates::Template;

include!("../../weavon-native/tests/shared/table.rs");

fn read(format: &str, input: &str) -> Pandoc {
    let Reader::Text(reader) = crate::reader(format).unwrap() else {
        unreachable!();
    };
    reader
        .read(
            &Sources::from_text(input),
            &ReaderOptions::default(),
            &mut Context::pure(),
        )
        .unwrap()
}

fn write(format: &str, doc: &Pandoc, options: &WriterOptions) -> String {
    let output = crate::writer(format)
        .unwrap()
        .write(doc, options, &mut Context::pure())
        .unwrap();
    String::from_utf8(output.into_bytes()).unwrap()
}

fn string(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn para(text: &str) -> Block {
    Block::Para(vec![string(text)])
}

fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        blocks,
        ..Pandoc::default()
    }
}

fn options() -> WriterOptions {
    let mut options = WriterOptions::default();
    options.wrap_text = WrapOption::WrapNone;
    options
}

fn template(source: &str) -> WriterOptions {
    let mut options = options();
    options.template = Some(
        Template::compile("test", source, 128, &mut |_| {
            Ok::<_, std::convert::Infallible>(String::new())
        })
        .unwrap(),
    );
    options
}

#[test]
fn docbook_list_title() {
    let parsed = read(
        "docbook",
        r#"<orderedlist id="steps" role="task"><title>Steps</title><listitem><para>Open.</para></listitem></orderedlist>"#,
    );
    assert_rows! {
        parsed.blocks
            => [Block::div(Attr::new("steps", vec![], vec![("role".into(), "task".into())]),
                ast! { Div {"" "title"} [Plain["Steps"]]
                (Block::ordered_list(ListAttributes { style: ListNumberStyle::Decimal,
                ..ListAttributes::default() }, vec![ast! { Para["Open."] }])) })];
    }
}

#[test]
fn docbook_mathphrase_preserves_spaces() {
    let parsed = read(
        "docbook",
        "<equation><mathphrase>\n x &lt; y\n</mathphrase></equation><informalequation><mathphrase> z </mathphrase></informalequation>",
    );
    let math = |tex: &str| Block::Para(vec![Inline::Math(MathType::DisplayMath, tex.into())]);
    assert_rows! {
        parsed.blocks
            => [math("\n x < y\n"), Block::div(Attr::new("", vec!["informalequation".into()],
                vec![]), ast! { Para[Math DisplayMath " z "] })];
    }
}

#[test]
fn docbook_release_info() {
    let parsed = read(
        "docbook",
        "<book><bookinfo><releaseinfo>2.4</releaseinfo></bookinfo></book>",
    );
    assert_rows! {
        parsed.meta.get("releaseinfo") => Some(&MetaValue::MetaInlines(ast! { "2.4" }));
    }
}

#[test]
fn docbook_emphasis_preserves_edge_spaces() {
    let parsed = read(
        "docbook",
        "<para>\n<emphasis> Ready </emphasis>now\n</para>",
    );
    assert_rows! { parsed.blocks => [Block::Para(ast! { Emph[_ "Ready" _] "now" })]; }
}

#[test]
fn native_jats_boxed_text_keeps_its_reference_target() {
    let source = r#"<article article-type="research-article" dtd-version="1.4">
      <front><article-meta>
        <title-group><article-title>Field measurement practice</article-title></title-group>
      </article-meta></front>
      <body>
        <p>Follow the <xref rid="box-calibration" ref-type="boxed-text">calibration procedure</xref>.</p>
        <boxed-text id="box-calibration">
          <caption><title>Calibration procedure</title></caption>
          <p>Zero the scale.</p>
        </boxed-text>
        <boxed-text><p>Record the temperature.</p></boxed-text>
      </body>
    </article>"#;
    let Reader::Text(reader) = crate::reader("jats").unwrap() else {
        unreachable!();
    };
    let mut context = Context::pure();
    context.set_compat_mode(weavon_core::CompatMode::Native);
    let native = reader
        .read(
            &Sources::from_text(source),
            &ReaderOptions::default(),
            &mut context,
        )
        .unwrap();
    let compat = read("jats", source);
    assert_eq!(
        native.blocks,
        [
            compat.blocks[0].clone(),
            Block::div(
                Attr::new("box-calibration", vec!["boxed-text".into()], vec![]),
                compat.blocks[1..3].to_vec()
            ),
            compat.blocks[3].clone()
        ]
    );
}

#[test]
fn jats_italic_preserves_edge_spaces() {
    let parsed = read("jats", "<p>\n<italic> Ready  </italic>now\n</p>");
    assert_rows! { parsed.blocks => [Block::Para(ast! { Emph[_ "Ready" _] "now" })]; }
}

#[test]
fn docbook_processing_instruction_scales_cals_widths() {
    let table = r#"<tgroup cols="2"><colspec colwidth="1*"/><colspec colwidth="3*"/><tbody><row><entry>A</entry><entry>B</entry></row></tbody></tgroup>"#;
    let parsed = read(
        "docbook",
        &format!(
            r#"<informaltable><!-- <?dbfo table-width="90%"?> --><?dbfo table-width='40%'?>{table}</informaltable><informaltable>{table}</informaltable>"#
        ),
    );
    for (block, widths) in parsed.blocks.iter().zip([[0.1, 0.3], [0.25, 0.75]]) {
        let Block::Table(table) = block else {
            unreachable!();
        };
        assert_eq!(table.col_specs.len(), 2);
        for (column, expected) in table.col_specs.iter().zip(widths) {
            let ColWidth::ColWidth(width) = column.width else {
                unreachable!();
            };
            assert!((width - expected).abs() < f64::EPSILON);
        }
    }
    assert_eq!(parsed.blocks.len(), 2);
}

#[test]
fn docbook_comment_with_dbfo_marker_preserves_table_widths() {
    let table = r#"<tgroup cols="2"><colspec colwidth="1*"/><colspec colwidth="3*"/><tbody><row><entry>A</entry><entry>B</entry></row></tbody></tgroup>"#;
    let parsed = read(
        "docbook",
        &format!(
            r#"<!-- invoice_dbfo --><informaltable><?dbfo table-width='40%'?>{table}</informaltable>"#
        ),
    );
    let [Block::Table(table)] = parsed.blocks.as_slice() else {
        panic!("expected one table, got {:?}", parsed.blocks);
    };
    assert_eq!(table.col_specs.len(), 2);
    for (column, expected) in table.col_specs.iter().zip([0.1, 0.3]) {
        let ColWidth::ColWidth(width) = column.width else {
            panic!("expected explicit width, got {:?}", column.width);
        };
        assert!(
            (width - expected).abs() < f64::EPSILON,
            "expected {expected}, got {width}"
        );
    }
}

#[test]
fn native_jats_keeps_references_from_separate_lists() {
    let source = r#"<article><back>
<ref-list><title>References</title><ref id="survey"><element-citation publication-type="journal">
<article-title>Shoreline survey results</article-title></element-citation></ref></ref-list>
<ref-list><title>Further reading</title><ref id="handbook"><element-citation publication-type="book">
<source>Estuary field handbook</source></element-citation></ref></ref-list>
</back></article>"#;
    let Reader::Text(reader) = crate::reader("jats").unwrap() else {
        unreachable!();
    };
    let parsed = reader
        .read(
            &Sources::from_text(source),
            &ReaderOptions::default(),
            &mut Context::pure().with_compat(weavon_core::CompatMode::Native),
        )
        .unwrap();
    let Some(MetaValue::MetaList(references)) = parsed.meta.get("references") else {
        panic!("expected references");
    };
    let ids = references
        .iter()
        .map(|reference| {
            let MetaValue::MetaMap(fields) = reference else {
                panic!("expected reference metadata");
            };
            let Some(MetaValue::MetaString(id)) = fields.get("id") else {
                panic!("expected reference ID");
            };
            id.as_str()
        })
        .collect::<Vec<_>>();
    assert_eq!(ids, ["survey", "handbook"]);
}

#[test]
fn jats_reference_id_removes_one_prefix() {
    let parsed = read(
        "jats",
        r#"<ref-list><ref id="ref-ref-key"/><ref id="plain"/></ref-list>"#,
    );
    assert_eq!(
        parsed.meta.get("references"),
        Some(&MetaValue::MetaList(
            ["ref-key", "plain"]
                .map(|id| MetaValue::MetaMap(
                    [("id".into(), MetaValue::MetaString(id.into()))].into()
                ))
                .into()
        ))
    );
}

#[test]
fn native_jats_keeps_group_authors_in_references() {
    let source = r#"<ref-list><ref id="ref-survey"><element-citation publication-type="journal">
<person-group person-group-type="author"><collab-name>Coastal Survey Working Group</collab-name>
<name><surname>Chen</surname><given-names>Maya</given-names></name></person-group>
<person-group person-group-type="editor"><collab-name>Standards Board</collab-name></person-group>
<article-title>Shoreline survey results</article-title></element-citation></ref></ref-list>"#;
    let Reader::Text(reader) = crate::reader("jats").unwrap() else {
        unreachable!();
    };
    let parsed = reader
        .read(
            &Sources::from_text(source),
            &ReaderOptions::default(),
            &mut Context::pure().with_compat(weavon_core::CompatMode::Native),
        )
        .unwrap();
    let Some(MetaValue::MetaList(references)) = parsed.meta.get("references") else {
        panic!("expected references");
    };
    let [MetaValue::MetaMap(reference)] = references.as_slice() else {
        panic!("expected one reference");
    };
    assert_eq!(
        reference.get("author"),
        Some(&MetaValue::MetaList(vec![
            MetaValue::MetaMap(
                [(
                    "literal".into(),
                    MetaValue::MetaString("Coastal Survey Working Group".into())
                )]
                .into()
            ),
            MetaValue::MetaMap(
                [
                    ("family".into(), MetaValue::MetaString("Chen".into())),
                    ("given".into(), MetaValue::MetaString("Maya".into())),
                ]
                .into()
            ),
        ]))
    );
}

#[test]
fn docbook_image_title_from_object_info() {
    let parsed = read(
        "docbook",
        r#"<para><inlinemediaobject><imageobject><objectinfo><title>Diagram</title></objectinfo><imagedata fileref="figure.png"/></imageobject><textobject><phrase>Alt</phrase></textobject></inlinemediaobject></para>"#,
    );
    assert_rows! {
        parsed.blocks => [Block::Para(ast! { Image["Alt"] -> ("figure.png", "Diagram") })];
    }
}

#[test]
fn native_jats_keeps_group_author_names() {
    let source = r#"<article-meta><contrib-group>
<contrib contrib-type="author"><name><surname>Chen</surname><given-names>Maya</given-names></name></contrib>
<contrib contrib-type="author"><collab-name>Coastal Survey Working Group</collab-name></contrib>
<contrib contrib-type="author"><collab-wrap><collab-name>Estuary Data Consortium</collab-name>
<contrib-group><contrib contrib-type="author"><name><surname>Patel</surname></name></contrib></contrib-group>
</collab-wrap></contrib></contrib-group></article-meta>"#;
    let Reader::Text(reader) = crate::reader("jats").unwrap() else {
        unreachable!();
    };
    let parsed = reader
        .read(
            &Sources::from_text(source),
            &ReaderOptions::default(),
            &mut Context::pure().with_compat(weavon_core::CompatMode::Native),
        )
        .unwrap();
    let Some(MetaValue::MetaList(authors)) = parsed.meta.get("author") else {
        panic!("expected authors");
    };
    let names = authors
        .iter()
        .map(weavon_core::shared::stringify_meta)
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "Maya Chen",
            "Coastal Survey Working Group",
            "Estuary Data Consortium"
        ]
    );
}

#[test]
fn jats_article_meta_root_reads_permissions() {
    let parsed = read(
        "jats",
        r#"<article-meta xmlns:ali="http://www.niso.org/schemas/ali/1.0/"><title-group><article-title/></title-group><permissions><copyright-holder>A</copyright-holder><copyright-year>2025</copyright-year><copyright-statement>© A</copyright-statement><license license-type="open"><ali:license_ref>https://example.org/license</ali:license_ref><license-p>Free to share.</license-p></license></permissions></article-meta>"#,
    );
    let map = |pairs: &[(&str, &str)]| {
        MetaValue::MetaMap(
            pairs
                .iter()
                .map(|(key, value)| ((*key).into(), MetaValue::MetaString((*value).into())))
                .collect(),
        )
    };
    assert!(parsed.blocks.is_empty());
    assert_rows! {
        parsed.meta.0.len() => 2;
        parsed.meta.get("copyright")
            => Some(&map(&[("holder", "A"), ("statement", "© A"), ("year", "2025")]));
        parsed.meta.get("license")
            => Some(&map(&[("link", "https://example.org/license"), ("text", "Free to share."),
                ("type", "open")]));
    }
}

#[test]
fn bits_book_back_adds_heading_level() {
    let parsed = read(
        "bits",
        r#"<book><book-back><ack id="thanks"><title>Thanks</title><p>Help.</p></ack></book-back></book>"#,
    );
    assert_rows! {
        parsed.blocks
            => [Block::header(2, Attr::new("thanks", vec![], vec![]), ast! { "Thanks" }),
                para("Help.")];
    }
}

#[test]
fn jats_credit_roles_fill_template_names() {
    let mut doc = doc(vec![]);
    let roles = [
        "software",
        "writing-original-draft",
        "writing-review-editing",
        "unknown",
    ]
    .map(|role| MetaValue::MetaMap([("credit".into(), MetaValue::MetaString(role.into()))].into()));
    doc.meta.insert(
        "author",
        MetaValue::MetaList(vec![MetaValue::MetaMap(
            [("roles".into(), MetaValue::MetaList(roles.into()))].into(),
        )]),
    );
    let options = template("$for(author)$$for(author.roles)$[$it.credit-name$]$endfor$$endfor$");
    assert_eq!(
        write("jats", &doc, &options),
        "[Software][Writing – original draft][Writing – review &amp; editing][]"
    );
}

#[test]
fn jats_nested_figures_use_fig_group() {
    let doc = doc(ast! { Figure {"fig:group"} [Figure {"fig:item"} [Para["A"]]] });
    assert_eq!(
        write("jats", &doc, &options()),
        "<fig-group id=\"figU003Agroup\">\n  <fig id=\"figU003Aitem\">\n    <p>A</p>\n  </fig>\n</fig-group>"
    );
}

#[test]
fn xml_writers_drop_disallowed_characters() {
    let doc = doc(vec![para("h\u{4}i\u{fffe}\u{ffff}")]);
    for (format, expected) in [
        ("docbook", "<para>\n  hi\n</para>"),
        ("jats", "<p>hi</p>"),
        ("tei", "<p>hi</p>"),
    ] {
        assert_eq!(write(format, &doc, &options()), expected);
    }
}

#[test]
fn jats_table_wraps_quotes_but_keeps_lists_and_code() {
    let doc = doc(ast! {
        table!([AlignDefault], body: vec![row![cell!(ast!(BlockQuote[Para["Quoted."]]
            BulletList[[Para["Item."]]] CodeBlock "code"))]])
    });
    assert_eq!(
        write("jats", &doc, &options()),
        concat!(
            "<table-wrap>\n  <table>\n    <tbody>\n      <tr>\n",
            "        <td><p specific-use=\"wrapper\">\n",
            "          <disp-quote>\n            <p>Quoted.</p>\n          </disp-quote>\n        </p>\n",
            "        <list list-type=\"bullet\">\n          <list-item>\n",
            "            <p>Item.</p>\n          </list-item>\n        </list>\n",
            "        <preformat>code</preformat></td>\n      </tr>\n    </tbody>\n  </table>\n</table-wrap>"
        )
    );
}

#[test]
fn jats_line_breaks_follow_the_xml_context() {
    let lines = vec![string("A"), Inline::LineBreak, string("B")];
    let mut doc = doc(ast! {
        (Block::header(1, Attr::new("s", vec![], vec![]), lines.clone()))
        (Block::Para(lines.clone()))
        table!([AlignDefault], body: vec![row![cell!(ast!((Block::Plain([lines.clone(),
            vec![Inline::Strong(lines.clone())]].concat()))))]])
    });
    doc.meta.insert("title", MetaValue::MetaInlines(lines));
    let rendered = write(
        "jats",
        &doc,
        &template("<article-title>$title$</article-title>\n$body$"),
    );
    assert!(rendered.starts_with("<article-title>A<break/>B</article-title>\n<sec id=\"s\">\n  <title>A<break/>B</title>\n  <p>A\n  B</p>"));
    assert!(rendered.contains("<td>A<break/>B<bold>A\n          B</bold></td>"));
}

#[test]
fn docbook_ascii_uses_uppercase_hex() {
    let mut options = options();
    options.prefer_ascii = true;
    assert_rows! { write("docbook"):
        &doc(ast! { Para["åé漢"] }), &options => "<para>\n  &#xE5;&#xE9;&#x6F22;\n</para>";
    }
}

#[test]
fn jats_ascii_uses_uppercase_hex() {
    let mut options = options();
    options.prefer_ascii = true;
    assert_rows! { write("jats"):
        &doc(ast! { Para["åé漢"] }), &options => "<p>&#xE5;&#xE9;&#x6F22;</p>";
    }
}

#[test]
fn jats_escapes_ids_and_cross_references() {
    let attr = |id| Attr::new(id, vec![], vec![]);
    let doc = doc(ast! {
        (Block::header(1, attr("a:b"), ast! { "Title" }))
        Para[(Inline::span(attr("c.d"), ast! { "Label" }))
            (Inline::link(attr("e:f"), ast! { "See" }, Target::new("#a:b", "")))
            (Inline::image(attr("g:h"), vec![], Target::new("a.png", "")))]
    });
    for format in ["jats_archiving", "jats_publishing", "jats_articleauthoring"] {
        assert_eq!(
            write(format, &doc, &options()),
            concat!(
                "<sec id=\"aU003Ab\">\n  <title>Title</title>\n",
                "  <p><styled-content id=\"c.d\">Label</styled-content>",
                "<xref id=\"eU003Af\" alt=\"See\" rid=\"aU003Ab\">See</xref>",
                "<inline-graphic id=\"gU003Ah\" mimetype=\"image\" mime-subtype=\"png\" xlink:href=\"a.png\" /></p>\n</sec>"
            )
        );
    }
}

#[test]
fn xmlformats_match_pandoc_on_block_edge_spaces_and_breaks() {
    let plain_doc = doc(vec![Block::Plain(vec![string("x"), Inline::Space])]);
    assert_eq!(write("docbook", &plain_doc, &options()), "x");
    assert_eq!(write("docbook4", &plain_doc, &options()), "x");
    assert_eq!(write("docbook5", &plain_doc, &options()), "x");

    let list_doc = doc(ast! { BulletList[[Plain["☐" _]]] });
    assert_eq!(
        write("docbook", &list_doc, &options()),
        "<itemizedlist spacing=\"compact\">\n  <listitem>\n    <para>\n      ☐\n    </para>\n  </listitem>\n</itemizedlist>"
    );

    let lb_end = doc(ast! { LineBlock[["x" LineBreak] ["b"]] });
    let lb_start = doc(ast! { LineBlock[["a"] [LineBreak "x"]] });
    for format in ["docbook", "docbook4", "docbook5"] {
        assert_rows! { write(format):
            &lb_end, &options() => "<literallayout>x\nb</literallayout>";
            &lb_start, &options() => "<literallayout>a\n\nx</literallayout>";
        }
    }
    for format in [
        "jats",
        "jats_archiving",
        "jats_articleauthoring",
        "jats_publishing",
    ] {
        assert_eq!(write(format, &lb_end, &options()), "<p>x\nb</p>");
        assert_eq!(write(format, &lb_start, &options()), "<p>a\nx</p>");
    }
    assert_eq!(write("tei", &lb_end, &options()), "<p>x<lb /><lb />b</p>");
    assert!(
        write("fb2", &lb_start, &options())
            .contains("<section><poem><stanza><v>a</v><v>\nx</v></stanza></poem></section>")
    );
    let fb_hdr = doc(ast! { Header 1 {"h"} [LineBreak "x"] });
    assert!(
        write("fb2", &fb_hdr, &options())
            .contains("<section id=\"h\"><title><p /><p>x</p></title></section>")
    );
}

#[test]
fn docbook_writes_a_plain_child_of_a_div_as_a_para() {
    let div = |id: &str, classes: &[&str], blocks: Vec<Block>| {
        let classes = classes.iter().map(|class| (*class).into()).collect();
        Block::Div(Box::new((Attr::new(id, classes, vec![]), blocks)))
    };
    let options = WriterOptions::default();
    for (format, anchor) in [
        ("docbook", "<anchor xml:id=\"x\" />"),
        ("docbook4", "<anchor id=\"x\" />"),
        ("docbook5", "<anchor xml:id=\"x\" />"),
    ] {
        assert_rows! { write(format):
            &doc(vec![div("x", &["cell"], ast! { Plain["a"] })]), &options
                => format!("{anchor}\n<para>\n  a\n</para>");
            &doc(vec![div("", &[], ast! { Plain["a"] Plain["b"] })]), &options
                => "<para>\n  a\n</para>\n<para>\n  b\n</para>";
            &doc(vec![div("", &["note"], ast! { Plain["a"] })]), &options
                => "<note>\n  <para>\n    a\n  </para>\n</note>";
            // The rule is for direct children only.
            &doc(ast! { Plain["a"] }), &options => "a";
        }
    }
}

#[test]
fn refused_tex_math_falls_back_with_a_warning() {
    let doc = doc(ast! {
        Para["a" _ Math InlineMath "\\text{\\'{\\i}}"]
        Para[Math DisplayMath "\\frac{"]
    });
    for (format, expected) in rows! {
        "jats"
            => "<p>a\n<inline-formula><tex-math><![CDATA[\\text{\\'{\\i}}]]></tex-math></inline-formula></p>\n<p><disp-formula><tex-math><![CDATA[\\frac{]]></tex-math></disp-formula></p>";
        "jats_articleauthoring"
            => "<p>a <inline-formula><![CDATA[\\text{\\'{\\i}}]]></inline-formula></p>\n<p><disp-formula><![CDATA[\\frac{]]></disp-formula></p>";
        "docbook5" => "<para>\n  a $\\text{\\'{\\i}}$\n</para>\n<para>\n  $$\\frac{$$\n</para>";
    } {
        let mut context = Context::pure();
        let output = crate::writer(format)
            .unwrap()
            .write(&doc, &WriterOptions::default(), &mut context)
            .unwrap();
        assert_eq!(String::from_utf8(output.into_bytes()).unwrap(), expected);
        assert_eq!(context.log().len(), 2, "{format}");
    }
}

#[test]
fn tei_formula_keeps_the_tex_unescaped_in_compat_mode() {
    let doc = doc(ast! { Para[Math InlineMath "\\text{\\\"{A}} < x & y"] });
    let render = |context: Context| {
        let mut context = context;
        let output = crate::writer("tei")
            .unwrap()
            .write(&doc, &WriterOptions::default(), &mut context)
            .unwrap();
        String::from_utf8(output.into_bytes()).unwrap()
    };
    assert_rows! { render:
        Context::pure() => "<p><formula notation=\"TeX\">\\text{\\\"{A}} < x & y</formula></p>";
        Context::pure().with_compat(weavon_core::CompatMode::Native)
            => "<p><formula notation=\"TeX\">\\text{\\&quot;{A}} &lt; x &amp; y</formula></p>";
    }
}

#[test]
fn jats_citation_ids_remove_one_ref_prefix() {
    let source =
        r#"<p><xref ref-type="bibr" rid="ref-survey plain ref-ref-handbook">1–3</xref></p>"#;
    let parsed = read("jats", source);
    let [Block::Para(inlines)] = parsed.blocks.as_slice() else {
        panic!("expected paragraph");
    };
    let [Inline::Cite(citations)] = inlines.as_slice() else {
        panic!("expected citations");
    };
    assert_eq!(
        citations
            .0
            .iter()
            .map(|citation| citation.id.as_str())
            .collect::<Vec<_>>(),
        ["survey", "plain", "ref-handbook"]
    );
}

#[test]
fn jats_native_keeps_linked_supplements() {
    let source = r#"<article xmlns:xlink="http://www.w3.org/1999/xlink">
<body><sec><title>Results</title>
<p>See <xref ref-type="supplementary-material" rid="data">Supplement 1</xref>.</p>
<supplementary-material id="data" xlink:href="shoreline-data.csv" xlink:title="Raw data">
<label>Supplement 1</label><caption><title>Measurements</title><p>Unrounded readings.</p></caption>
</supplementary-material>
<p>Before <supplementary-material xlink:href="protocol.pdf"/> after.</p>
<supplementary-material id="no-link"><caption><p>Caption without a file.</p></caption></supplementary-material>
</sec></body></article>"#;
    let Reader::Text(reader) = crate::reader("jats").unwrap() else {
        unreachable!();
    };
    let parse = |mode| {
        reader
            .read(
                &Sources::from_text(source),
                &ReaderOptions::default(),
                &mut Context::pure().with_compat(mode),
            )
            .unwrap()
    };
    let native = parse(weavon_core::CompatMode::Native);
    let Block::Div(supplement) = &native.blocks[2] else {
        panic!("missing supplement: {:?}", native.blocks);
    };
    assert_eq!(supplement.0.id, "data");
    let Block::Para(link) = &supplement.1[0] else {
        panic!("missing download link");
    };
    let [Inline::Link(link)] = link.as_slice() else {
        panic!("expected a download link");
    };
    assert_eq!(link.2.url, "shoreline-data.csv");
    assert_eq!(link.2.title, "Raw data");
    assert!(matches!(supplement.1[1], Block::Div(_)));
    assert!(matches!(&native.blocks[4], Block::Div(block)
        if matches!(&block.1[0], Block::Para(inlines)
            if matches!(inlines.as_slice(), [Inline::Link(link)] if link.2.url == "protocol.pdf"))));
    let compat = parse(weavon_core::CompatMode::Pandoc);
    assert!(matches!(&compat.blocks[2], Block::Div(caption) if caption.0.id.is_empty()));
}
