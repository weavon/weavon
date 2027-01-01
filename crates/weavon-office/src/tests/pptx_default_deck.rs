use super::*;

fn table_and_code() -> Pandoc {
    let row = |text: &str| Row {
        cells: vec![Cell {
            content: plain_item(text),
            ..Cell::default()
        }],
        ..Row::default()
    };
    Pandoc {
        blocks: vec![
            header(1, "Table"),
            Block::Table(Box::new(weavon_ast::Table {
                col_specs: vec![weavon_ast::ColSpec::default()].into(),
                head: weavon_ast::TableHead {
                    rows: vec![row("Head")],
                    ..weavon_ast::TableHead::default()
                },
                bodies: vec![weavon_ast::TableBody {
                    body: vec![row("Body")],
                    ..weavon_ast::TableBody::default()
                }],
                ..weavon_ast::Table::default()
            })),
            header(1, "Code"),
            Block::code_block(Attr::default(), "x = 1".into()),
        ],
        ..Pandoc::default()
    }
}

fn text(parts: &BTreeMap<String, Vec<u8>>, path: &str) -> String {
    String::from_utf8(parts[path].clone()).unwrap()
}

fn between<'a>(xml: &'a str, start: &str, end: &str) -> &'a str {
    let rest = xml.split(start).nth(1).unwrap_or_default();
    rest.split(end).next().unwrap_or_default()
}

#[test]
fn default_deck_defines_the_table_style_that_its_tables_use() {
    for mut context in [Context::pure(), native()] {
        let bytes = write(&table_and_code(), &WriterOptions::default(), &mut context).unwrap();
        let parts = pptx_parts(&bytes);
        let slide = text(&parts, "ppt/slides/slide1.xml");
        let used = between(&slide, "<a:tableStyleId>", "</a:tableStyleId>");
        assert!(used.starts_with('{'), "{slide}");
        let styles = text(&parts, "ppt/tableStyles.xml");
        assert!(styles.contains(&format!("<a:tblStyle styleId=\"{used}\"")));
        assert!(styles.contains(&format!(" def=\"{used}\"")));
    }
}

#[test]
fn default_master_has_a_background_and_the_placeholders_of_its_layouts() {
    let bytes = write(
        &table_and_code(),
        &WriterOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let master = text(&pptx_parts(&bytes), "ppt/slideMasters/slideMaster1.xml");
    let count = |tag: &str| master.matches(tag).count();
    assert_eq!((count("<p:bg>"), count("<p:ph ")), (1, 2));
}

#[test]
fn code_uses_courier_new_only_in_the_default_deck() {
    let doc = table_and_code();
    let default = write(&doc, &WriterOptions::default(), &mut Context::pure()).unwrap();
    let mut context = Context::new(Box::new(PureHost {
        files: [("deck.pptx".into(), default.clone())].into(),
        ..PureHost::default()
    }));
    let mut options = WriterOptions::default();
    options.reference_doc = Some("deck.pptx".into());
    let imported = write(&doc, &options, &mut context).unwrap();
    for (bytes, font) in [(default, "Courier New"), (imported, "Courier")] {
        let slide = text(&pptx_parts(&bytes), "ppt/slides/slide2.xml");
        assert_eq!(between(&slide, "<a:latin typeface=\"", "\""), font);
    }
}
