//! A downstream crate written against the document model API of the 0.3.2
//! release, with the changes that `spec/api-breaks.toml` approves for 0.3.3.
//! Each public type is named in full, so a change that breaks such a crate
//! stops this test from compiling.

use std::collections::BTreeMap;

use weavon_ast::{Block, Inline, Meta, MetaValue, OrderedMap, PANDOC_API_VERSION, Pandoc, Text};
use weavon_core::CompatMode;
use weavon_core::templates::Val as CoreVal;
use weavon_templates::{Context, Val};

const VERSION: &[i64] = PANDOC_API_VERSION;
#[allow(deprecated, reason = "a crate for 0.3.2 can still name the constant")]
const OLD_VERSION: [i64; 4] = weavon_ast::API_VERSION;

fn metadata() -> OrderedMap<MetaValue> {
    let author = OrderedMap::from([(
        Text::from("name"),
        MetaValue::MetaInlines(vec![Inline::Str("Ada".into())]),
    )]);
    OrderedMap::from([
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
    ])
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
        CompatMode::Pandoc3_14 => "pandoc-3.14",
        CompatMode::Native => "native",
    }
}

#[test]
fn metadata_is_a_map_that_a_caller_builds_and_reads() {
    let document = Pandoc {
        meta: Meta(metadata()),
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
    assert_eq!(CompatMode::Pandoc, CompatMode::Pandoc3_14);
    let document = format!(r#"{{"pandoc-api-version":{OLD_VERSION:?},"meta":{{}},"blocks":[]}}"#);
    let version: weavon::Result<String> = weavon::convert(&document, "json", "json");
    assert!(
        version
            .unwrap()
            .contains(&format!("{VERSION:?}").replace(' ', ""))
    );
}
