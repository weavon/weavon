//! Tests for the behaviour of the document model types.

use crate::walk::{Visitor, query};
use crate::{
    Alignment, Attr, Block, Caption, Cell, Format, Inline, ListAttributes, MathType, Meta,
    MetaValue, Pandoc, QuoteType, Row, Table, TableBody, TableFoot, TableHead, Target, Text,
};

#[test]
fn compact_node_sizes_and_inline_text_storage() {
    #[cfg(target_pointer_width = "64")]
    {
        assert_eq!(std::mem::size_of::<Inline>(), 32);
        assert_eq!(std::mem::size_of::<Block>(), 32);
        assert_eq!(std::mem::size_of::<Text>(), 24);
    }
    assert!(!Text::new("hello").is_heap_allocated());
}

#[test]
fn format_names_are_equal_without_regard_to_letter_case() {
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> writes a raw block with the format `HTML` or `Html` in HTML
    // output, and it does not write a raw block with the format `latex`.
    assert_eq!(Format::new("HTML"), Format::new("html"));
    assert_eq!(Format::new("Html"), Format::new("hTML"));
    assert_eq!(Format::new("html"), Format::new("html"));
    assert_ne!(Format::new("html"), Format::new("latex"));
    assert_ne!(Format::new("html"), Format::new("html5"));
    assert_ne!(Format::new(""), Format::new("html"));
}

#[test]
fn a_format_compares_with_text_without_regard_to_letter_case() {
    let format = Format::new("LaTeX");
    assert!(format == *"latex");
    assert!(format == *"LaTeX");
    assert!(format != *"tex");
    assert!(format == "latex");
    assert!(format == "LATEX");
    assert!(format != "html");
    assert_eq!(format.as_str(), "LaTeX");
}

#[test]
fn format_comparison_uses_full_unicode_case_folding() {
    assert_eq!(Format::new("AΣ"), Format::new("aς"));
    assert_eq!(Format::new("AΣ"), Format::new("aσ"));
    assert_eq!(Format::new("aς"), Format::new("aσ"));
    assert!(Format::new("AΣ") == "aς");
    assert!(Format::new("AΣ") == *"aς");
    assert!(Format::new("AΣ") == "aσ");
    assert!(Format::new("aς") == "aσ");
    assert_eq!(Format::new("STRASSE"), Format::new("straße"));
    assert!(Format::new("STRASSE") == "straße");
    assert_eq!(Format::new("ſ"), Format::new("s"));
    assert!(Format::new("ſ") == "s");
    assert_eq!(Format::new("\u{13A0}"), Format::new("\u{AB70}"));
    assert_ne!(Format::new("\u{A7CE}"), Format::new("\u{A7CF}"));
    assert_ne!(Format::new("straße"), Format::new("strase"));
}

#[test]
fn query_shows_each_element_to_the_visitor() {
    #[derive(Default)]
    struct Count {
        blocks: usize,
        inlines: usize,
    }
    impl Visitor for Count {
        fn block(&mut self, _: &Block) {
            self.blocks += 1;
        }
        fn inline(&mut self, _: &Inline) {
            self.inlines += 1;
        }
    }
    let doc = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::div(
            Attr::default(),
            vec![Block::Para(vec![
                Inline::Emph(vec![Inline::Str("a".into())]),
                Inline::Space,
            ])],
        )],
    };
    let mut count = Count::default();
    query(&doc, &mut count);
    assert_eq!((count.blocks, count.inlines), (2, 3));
}

#[test]
fn attributes_report_classes_and_the_first_value_of_a_key() {
    let attr = Attr::new(
        "id",
        vec!["a".into(), "b".into()],
        vec![("k".into(), "1".into()), ("k".into(), "2".into())],
    );
    assert!(attr.has_class("b"));
    assert!(!attr.has_class("c"));
    assert_eq!(attr.get("k"), Some("1"));
    assert_eq!(attr.get("none"), None);
    assert!(!attr.is_empty());
    assert!(Attr::default().is_empty());
    assert!(!Attr::new("x", vec![], vec![]).is_empty());
    assert!(!Attr::new("", vec!["c".into()], vec![]).is_empty());
    assert!(!Attr::new("", vec![], vec![("k".into(), "v".into())]).is_empty());
}

#[test]
fn metadata_fields_can_be_set_read_and_replaced() {
    let mut meta = Meta::default();
    assert!(meta.is_empty());
    assert_eq!(meta.get("title"), None);
    assert_eq!(meta.insert("title", MetaValue::MetaBool(true)), None);
    assert!(!meta.is_empty());
    assert_eq!(meta.get("title"), Some(&MetaValue::MetaBool(true)));
    assert_eq!(meta.get("Title"), None);
    assert_eq!(
        meta.insert("title", MetaValue::MetaString("x".into())),
        Some(MetaValue::MetaBool(true))
    );
    assert_eq!(meta.get("title"), Some(&MetaValue::MetaString("x".into())));
}

#[test]
fn a_constant_block_can_be_a_pattern() {
    const RULE: Block = Block::HorizontalRule;
    assert!(matches!(Block::HorizontalRule, RULE));
    assert!(!matches!(Block::Para(vec![]), RULE));
}

fn assert_all_different<T: Clone + PartialEq + std::fmt::Debug>(nodes: &[T]) {
    for (i, a) in nodes.iter().enumerate() {
        for (j, b) in nodes.iter().enumerate() {
            assert_eq!(a.clone() == *b, i == j, "{a:?} and {b:?}");
        }
    }
}

#[test]
fn each_node_equals_its_copy_and_no_other_node() {
    let attr = || Attr::new("id", vec!["c".into()], vec![("k".into(), "v".into())]);
    let text = || Text::new("a text that is longer than 24 bytes");
    let target = || Target::new("a", "b");
    let words = || vec![Inline::Str("x".into())];
    let inlines = [
        Inline::Str("x".into()),
        Inline::Str(text()),
        Inline::Emph(words()),
        Inline::Emph(vec![]),
        Inline::Underline(words()),
        Inline::Strong(words()),
        Inline::Strikeout(words()),
        Inline::Superscript(words()),
        Inline::Subscript(words()),
        Inline::SmallCaps(words()),
        Inline::Quoted(QuoteType::SingleQuote, words()),
        Inline::Quoted(QuoteType::DoubleQuote, words()),
        Inline::cite(vec![], words()),
        Inline::code(attr(), text()),
        Inline::code(Attr::default(), text()),
        Inline::code(attr(), Text::default()),
        Inline::Space,
        Inline::SoftBreak,
        Inline::LineBreak,
        Inline::Math(MathType::InlineMath, text()),
        Inline::Math(MathType::DisplayMath, text()),
        Inline::raw_inline(Format::new("html"), text()),
        Inline::raw_inline(Format::new("tex"), text()),
        Inline::link(attr(), words(), target()),
        Inline::link(attr(), words(), Target::new("a", "")),
        Inline::image(attr(), words(), target()),
        Inline::Note(vec![]),
        Inline::span(attr(), words()),
    ];
    assert_all_different(&inlines);
    let quote = || vec![Block::Para(words())];
    let blocks = [
        Block::Plain(words()),
        Block::Para(words()),
        Block::Para(vec![]),
        Block::LineBlock(vec![words()]),
        Block::code_block(attr(), text()),
        Block::code_block(Attr::default(), text()),
        Block::raw_block(Format::new("html"), text()),
        Block::raw_block(Format::new("tex"), text()),
        Block::BlockQuote(quote()),
        Block::ordered_list(ListAttributes::default(), vec![quote()]),
        Block::BulletList(vec![quote()]),
        Block::DefinitionList(vec![(words(), vec![quote()])]),
        Block::header(1, attr(), words()),
        Block::header(2, attr(), words()),
        Block::HorizontalRule,
        Block::Table(Box::default()),
        Block::figure(attr(), Caption::default(), quote()),
        Block::div(attr(), quote()),
    ];
    assert_all_different(&blocks);
}

/// The depths that the crate documentation gives as safe on a 2 MB stack.
const SAFE_TABLE_DEPTH: usize = 200;
const SAFE_CONTAINER_DEPTH: usize = 510;

fn nested_quotes(depth: usize) -> Vec<Block> {
    let mut blocks = vec![Block::Para(vec![Inline::Str("x".into())])];
    for _ in 0..depth {
        blocks = vec![Block::BlockQuote(blocks)];
    }
    blocks
}

fn nested_table_cells(depth: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    for _ in 0..depth {
        let cell = Cell {
            attr: Attr::default(),
            align: Alignment::AlignDefault,
            row_span: 1,
            col_span: 1,
            content: blocks,
        };
        let body = TableBody {
            body: vec![Row {
                attr: Attr::default(),
                cells: vec![cell],
            }],
            ..TableBody::default()
        };
        blocks = vec![Block::Table(Box::new(Table {
            bodies: vec![body],
            ..Table::default()
        }))];
    }
    blocks
}

fn nested_emphasis(depth: usize) -> Vec<Inline> {
    let mut inlines = vec![Inline::Str("x".into())];
    for _ in 0..depth {
        inlines = vec![Inline::Emph(inlines)];
    }
    inlines
}

fn nested_meta_lists(depth: usize) -> MetaValue {
    let mut value = MetaValue::MetaBool(true);
    for _ in 0..depth {
        value = MetaValue::MetaList(vec![value]);
    }
    value
}

fn clone_compare_and_drop<T: Clone + PartialEq + Send + 'static>(
    build: fn(usize) -> T,
    depth: usize,
) {
    let outcome = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let tree = build(depth);
            let copy = tree.clone();
            let equal = tree == copy;
            drop(tree);
            drop(copy);
            equal
        })
        .unwrap()
        .join();
    assert!(matches!(outcome, Ok(true)));
}

#[test]
fn a_tree_at_the_documented_depth_is_safe_on_a_small_stack() {
    clone_compare_and_drop(nested_quotes, SAFE_CONTAINER_DEPTH);
    clone_compare_and_drop(nested_table_cells, SAFE_TABLE_DEPTH);
    clone_compare_and_drop(nested_emphasis, SAFE_CONTAINER_DEPTH);
    clone_compare_and_drop(nested_meta_lists, SAFE_CONTAINER_DEPTH);
}

#[test]
fn table_rows_are_in_document_order() {
    let rows = |ids: &[&str]| -> Vec<Row> {
        let row = |id: &&str| Row {
            attr: Attr {
                id: Text::new(id),
                ..Attr::default()
            },
            ..Row::default()
        };
        ids.iter().map(row).collect()
    };
    let body = |head: &[&str], body: &[&str]| TableBody {
        head: rows(head),
        body: rows(body),
        ..TableBody::default()
    };
    let mut table = Table {
        head: TableHead {
            rows: rows(&["a"]),
            ..TableHead::default()
        },
        bodies: vec![body(&["b"], &["c", "d"]), body(&[], &["e"])],
        foot: TableFoot {
            rows: rows(&["f"]),
            ..TableFoot::default()
        },
        ..Table::default()
    };
    let ids: String = table.rows().map(|row| row.attr.id.as_str()).collect();
    assert_eq!(ids, "abcdef");
    let ids: String = table.body_rows().map(|row| row.attr.id.as_str()).collect();
    assert_eq!(ids, "bcde");
    let ids: String = table.rows_mut().map(|row| row.attr.id.as_str()).collect();
    assert_eq!(ids, "abcdef");
    assert_eq!(table.row_count(), 6);
}
