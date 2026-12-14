use std::io;
use std::ops::Range;

use weavon_pages::{
    EncodeError, MarkedContentSpan, Page, PageArena, PageBoxes, PageItem, PageNumber, StructChild,
    StructNode, ValidationError,
};

use crate::common::{line, point, rect};

fn tagged_page() -> Page {
    let mut page = Page::new(
        PageNumber::FIRST,
        PageBoxes::new(rect(0.0, 0.0, 612.0, 792.0)),
    );
    page.items.push(PageItem::GlyphRun(line(
        "Serif",
        12.0,
        "äb",
        point(72.0, 72.0),
    )));
    page.marked_content
        .push(MarkedContentSpan::new("MCX", 0..1));
    let mut root = StructNode::new("SNX");
    root.children = vec![StructChild::Node(1)];
    let mut middle = StructNode::new("SNY");
    middle.children = vec![StructChild::Node(2)];
    page.structure = vec![root, middle, StructNode::new("P")];
    page
}

fn first_glyph_range(page: &mut Page) -> &mut Range<u32> {
    let PageItem::GlyphRun(run) = &mut page.items[0] else {
        panic!("the first item is a run");
    };
    &mut run.glyphs[0].text_range
}

fn le(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn text(value: &str) -> Vec<u8> {
    [le(&[value.len() as u32]), value.as_bytes().to_vec()].concat()
}

struct Patched {
    bytes: Vec<u8>,
    field_offset: usize,
}

fn with_field(page: &Page, before: &[u8], old: u32, new: u32) -> Patched {
    let mut bytes = page.encode().unwrap();
    let pattern = [before, &old.to_le_bytes()].concat();
    let found: Vec<usize> = bytes
        .windows(pattern.len())
        .enumerate()
        .filter(|(_, window)| *window == pattern)
        .map(|(at, _)| at + before.len())
        .collect();
    assert_eq!(found.len(), 1, "{pattern:?}");
    bytes[found[0]..found[0] + 4].copy_from_slice(&new.to_le_bytes());
    Patched {
        bytes,
        field_offset: found[0],
    }
}

type Change = fn(&mut Page);

type Broken<'a> = (&'a str, &'a [u8], u32, u32, Change, ValidationError);

type Reversed<'a> = (&'a [u8], u32, Change, ValidationError);

#[test]
fn each_broken_rule_fails_validation_and_decoding() {
    let page = tagged_page();
    assert_eq!(page.validate(), Ok(()));
    let glyph = le(&[0xE4, 0]);
    let span = [text("MCX"), vec![0; 4], le(&[0])].concat();
    let root = [text("SNX"), vec![0; 4], le(&[1]), vec![0]].concat();
    let middle = [text("SNY"), vec![0; 4], le(&[1]), vec![0]].concat();
    let cases: [Broken<'_>; 6] = [
        (
            "a glyph range that ends inside a character",
            &glyph,
            2,
            1,
            |page| *first_glyph_range(page) = 0..1,
            ValidationError::GlyphTextRange { item: 0, glyph: 0 },
        ),
        (
            "a glyph range that ends after the text",
            &glyph,
            2,
            9,
            |page| *first_glyph_range(page) = 0..9,
            ValidationError::GlyphTextRange { item: 0, glyph: 0 },
        ),
        (
            "an item range that ends after the items",
            &span,
            1,
            2,
            |page| page.marked_content[0].item_range = 0..2,
            ValidationError::MarkedContentRange { span: 0 },
        ),
        (
            "a child that names a missing node",
            &middle,
            2,
            3,
            |page| page.structure[1].children[0] = StructChild::Node(3),
            ValidationError::MissingNode { node: 1, child: 0 },
        ),
        (
            "a node that is its own child",
            &root,
            1,
            0,
            |page| page.structure[0].children[0] = StructChild::Node(0),
            ValidationError::StructureCycle { node: 0 },
        ),
        (
            "two nodes that are each a child of the other",
            &middle,
            2,
            0,
            |page| page.structure[1].children[0] = StructChild::Node(0),
            ValidationError::StructureCycle { node: 0 },
        ),
    ];
    for (name, before, old, new, change, error) in cases {
        let mut broken = page.clone();
        change(&mut broken);
        assert_eq!(broken.validate(), Err(error), "{name}");
        assert_eq!(broken.encode(), Err(EncodeError::Invalid(error)), "{name}");
        let patched = with_field(&page, before, old, new);
        let decoded = Page::decode(&patched.bytes).unwrap_err();
        assert_eq!(decoded.offset(), 6, "{name}");
        assert!(
            decoded.to_string().ends_with(&error.to_string()),
            "{name}: {decoded}"
        );
    }
}

#[test]
fn a_reversed_range_fails_validation_and_decoding() {
    let page = tagged_page();
    let glyph = le(&[0xE4]);
    let span = [text("MCX"), vec![0; 4]].concat();
    let cases: [Reversed<'_>; 2] = [
        (
            &glyph,
            3,
            |page| *first_glyph_range(page) = Range { start: 3, end: 2 },
            ValidationError::GlyphTextRange { item: 0, glyph: 0 },
        ),
        (
            &span,
            2,
            |page| page.marked_content[0].item_range = Range { start: 2, end: 1 },
            ValidationError::MarkedContentRange { span: 0 },
        ),
    ];
    for (before, start, change, error) in cases {
        let mut broken = page.clone();
        change(&mut broken);
        assert_eq!(broken.validate(), Err(error));
        let patched = with_field(&page, before, 0, start);
        let decoded = Page::decode(&patched.bytes).unwrap_err();
        assert_eq!(decoded.offset(), patched.field_offset);
        assert!(
            decoded.to_string().ends_with("range starts after its end"),
            "{decoded}"
        );
    }
}

#[test]
fn a_node_with_two_parents_and_a_deep_chain_are_valid() {
    let mut page = tagged_page();
    page.structure[0].children.push(StructChild::Node(2));
    assert_eq!(page.validate(), Ok(()));

    let depth = 200_000;
    page.structure = (1..=depth)
        .map(|next| {
            let mut node = StructNode::new("Div");
            if next < depth {
                node.children = vec![StructChild::Node(next)];
            }
            node
        })
        .collect();
    assert_eq!(page.validate(), Ok(()));
    let last = page.structure.len() - 1;
    page.structure[last].children = vec![StructChild::Node(0)];
    assert_eq!(
        page.validate(),
        Err(ValidationError::StructureCycle { node: 0 })
    );
}

#[test]
fn an_arena_refuses_a_page_that_breaks_a_rule() {
    let mut page = tagged_page();
    page.structure[0].children[0] = StructChild::Node(0);
    let mut arena = PageArena::new(1 << 20);
    let error = arena.push(page).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(arena.is_empty());
    assert_eq!(arena.push(tagged_page()).unwrap(), 0);
}
