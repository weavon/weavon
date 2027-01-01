//! A downstream consumer of the document model in Weavon 0.4.

use std::collections::BTreeMap;

use weavon_ast::{Block, Inline, Meta, MetaValue, OrderedMap, PANDOC_API_VERSION, Pandoc, Text};
use weavon_core::CompatMode;
use weavon_core::templates::Val as CoreVal;
use weavon_templates::{Context, Val};

const VERSION: &[i64] = PANDOC_API_VERSION;

fn metadata() -> Meta {
    let author = OrderedMap::from([(
        Text::from("name"),
        MetaValue::MetaInlines(vec![Inline::Str("Ada".into())]),
    )]);
    Meta(OrderedMap::from([
        (
            Text::from("title"),
            MetaValue::MetaString(Text::from("Guide")),
        ),
        (Text::from("draft"), MetaValue::MetaBool(true)),
        (
            Text::from("author"),
            MetaValue::MetaList(vec![MetaValue::MetaMap(author)]),
        ),
        (
            Text::from("abstract"),
            MetaValue::MetaBlocks(vec![Block::Plain(Vec::new())]),
        ),
    ]))
}

fn names(value: &MetaValue) -> Vec<&str> {
    match value {
        MetaValue::MetaMap(fields) => {
            let fields: &OrderedMap<MetaValue> = fields;
            fields.keys().map(Text::as_str).collect()
        }
        MetaValue::MetaList(items) => items.iter().flat_map(names).collect(),
        MetaValue::MetaBool(_)
        | MetaValue::MetaString(_)
        | MetaValue::MetaInlines(_)
        | MetaValue::MetaBlocks(_) => Vec::new(),
    }
}

fn option(mode: CompatMode) -> &'static str {
    match mode {
        CompatMode::Pandoc => "pandoc",
        CompatMode::Native => "native",
    }
}

#[test]
fn metadata_is_a_map_that_a_caller_builds_and_reads() {
    let document = Pandoc {
        meta: metadata(),
        blocks: vec![Block::Para(vec![Inline::Str("x".into())])],
    };
    let Meta(fields) = &document.meta;
    let fields: &OrderedMap<MetaValue> = fields;
    assert_eq!(names(&fields["author"]), ["name"]);
    let model: weavon::ast::Pandoc = document;
    assert_eq!(model.meta.get("draft"), Some(&MetaValue::MetaBool(true)));
}

#[test]
fn a_template_context_is_a_map_that_a_caller_builds_and_reads() {
    let variables: BTreeMap<String, Val> = BTreeMap::from([("draft".to_owned(), Val::Bool(true))]);
    let mut context = Context(variables.into());
    context.insert("nested", CoreVal::Map(Context::new()));
    let Context(variables) = context;
    let variables: OrderedMap<Val, String> = variables;
    assert_eq!(variables["draft"], Val::Bool(true));
}

#[test]
fn a_caller_selects_the_mode_and_reads_the_version_of_the_model() {
    for mode in [CompatMode::default(), CompatMode::Native] {
        assert_eq!(CompatMode::parse(option(mode)), Some(mode));
    }
    assert_eq!(CompatMode::default(), CompatMode::Pandoc);
    assert_eq!(VERSION, &[1, 24]);
    let document = r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[]}"#;
    let version: weavon::Result<String> = weavon::convert(document, "json", "json");
    assert!(
        version
            .unwrap()
            .contains(&format!("{VERSION:?}").replace(' ', ""))
    );
}

#[test]
fn a_writer_builds_a_template_body_without_the_layout_crate() {
    use weavon_core::{TemplateDoc, TemplateParts as _};

    let mut body = TemplateDoc::default();
    body.push(TemplateDoc::literal("Hello"));
    body.push_items(TemplateDoc::literal(" world"));
    let mut fields = Context::new();
    fields.insert("body", Val::Simple(body));
    let template =
        weavon_templates::Template::compile("test", "<$body$>", 8, &mut |_| Err::<String, ()>(()))
            .unwrap();
    let rendered: weavon_templates::Doc = template.render(&fields);
    assert_eq!(rendered.render(None), "<Hello world>");
}

#[test]
fn a_reader_can_recover_only_registered_input_ids() {
    use weavon_core::{ByteSpan, SourceMap, SpanTable};

    let mut files = SourceMap::new();
    let input = files.add_file("notes.md", "Hello");
    let span = ByteSpan::new(input, 0, 5);
    assert_eq!(files.file_id(input.index()), Some(span.file));
    assert_eq!(files.file_id(input.index() + 1), None);
    let nodes: weavon_ast::source::SpanTable = SpanTable::new();
    assert!(nodes.is_empty());
}

#[test]
fn table_column_specs_carry_value_provenance_and_deref_like_a_vec() {
    use weavon_ast::{Alignment, ColSpec, ColSpecs, ColWidth, Table};

    let specs = vec![
        ColSpec {
            align: Alignment::AlignLeft,
            width: ColWidth::ColWidth(0.5),
        },
        ColSpec {
            align: Alignment::AlignRight,
            width: ColWidth::ColWidth(0.5),
        },
    ];
    let explicit: weavon::ast::ColSpecs = specs.clone().into();
    let auto = ColSpecs::automatic(specs.clone());
    assert!(!explicit.is_automatic());
    assert!(auto.is_automatic());
    assert_eq!(auto, explicit);
    assert_eq!(auto, specs);
    assert_eq!(auto.len(), 2);

    let mut table = Table {
        col_specs: auto.clone(),
        ..Table::default()
    };
    assert!(table.col_specs.is_automatic());
    assert!(table.clone().col_specs.is_automatic());
    assert!(!ColSpecs::from(table.col_specs.to_vec()).is_automatic());

    fn observe_mut_ref(specs: &mut ColSpecs) -> bool {
        specs.is_automatic()
    }
    let mut borrowed = auto.clone();
    assert!(observe_mut_ref(&mut borrowed));
    assert!(borrowed.is_automatic());
    let _ = borrowed.iter_mut();
    assert!(!borrowed.is_automatic());

    table.col_specs[0].width = ColWidth::ColWidth(0.5);
    assert!(!table.col_specs.is_automatic());
    assert_eq!(table.col_specs.into_vec(), specs);
}
