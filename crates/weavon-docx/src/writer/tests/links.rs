use std::collections::HashMap;

use weavon_ast::{Attr, Block, Inline, Pandoc, Target, Text};
use weavon_core::{BinaryWriter, CompatMode, Context, WriterOptions};

use super::{attribute_values, document_xml};

const TARGETS: usize = 2_500;
const LINKS: usize = 2 * TARGETS;

fn target(index: usize) -> String {
    format!("https://example.com/{}", index % TARGETS)
}

fn write(mode: CompatMode) -> Vec<u8> {
    let blocks = (0..LINKS)
        .map(|index| {
            Block::Para(vec![Inline::link(
                Attr::default(),
                vec![Inline::Str("link".into())],
                Target::new(target(index), Text::default()),
            )])
        })
        .collect();
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    super::super::DocxWriter
        .write(
            &doc,
            &WriterOptions::default(),
            &mut Context::pure().with_compat(mode),
        )
        .unwrap()
}

fn relationship_number(id: &str) -> usize {
    id.strip_prefix("rId").unwrap().parse().unwrap()
}

#[test]
fn each_link_target_gets_one_relationship_in_the_order_of_its_first_link() {
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let bytes = write(mode);
        let document = document_xml(&bytes, "word/document.xml");
        let rels = document_xml(&bytes, "word/_rels/document.xml.rels");
        let targets: HashMap<String, String> = attribute_values(&rels, "Relationship", "Id")
            .into_iter()
            .zip(attribute_values(&rels, "Relationship", "Target"))
            .filter(|(_, target)| target.starts_with("https://example.com/"))
            .collect();
        assert_eq!(targets.len(), TARGETS, "{mode:?}");

        let ids = attribute_values(&document, "w:hyperlink", "r:id");
        assert_eq!(ids.len(), LINKS, "{mode:?}");
        let first = relationship_number(&ids[0]);
        for (index, id) in ids.iter().enumerate() {
            assert_eq!(targets[id], target(index), "{mode:?} link {index}");
            assert_eq!(
                relationship_number(id),
                first + index % TARGETS,
                "{mode:?} link {index}"
            );
        }
    }
}

#[test]
fn image_relationships_precede_links_and_follow_the_order_of_their_sources() {
    const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x21\xf9\x04\x01\x00\x00\x00\x00\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x01\x44\x00\x3b";
    let image = |source: &str| {
        Inline::image(
            Attr::default(),
            vec![Inline::Str("alt".into())],
            Target::new(source, Text::default()),
        )
    };
    let link = |url: &str| {
        Inline::link(
            Attr::default(),
            vec![Inline::Str("link".into())],
            Target::new(url, Text::default()),
        )
    };
    let doc = Pandoc {
        blocks: vec![Block::Para(vec![
            image("b.gif"),
            link("https://example.com/z"),
            image("c.gif"),
            link("https://example.com/y"),
            image("a.gif"),
        ])],
        ..Pandoc::default()
    };
    for mode in [CompatMode::Pandoc3_14, CompatMode::Native] {
        let host = weavon_core::PureHost {
            files: ["a.gif", "b.gif", "c.gif"]
                .map(|name| (name.into(), GIF.to_vec()))
                .into(),
            ..weavon_core::PureHost::default()
        };
        let bytes = super::super::DocxWriter
            .write(
                &doc,
                &WriterOptions::default(),
                &mut Context::new(Box::new(host)).with_compat(mode),
            )
            .unwrap();
        let document = document_xml(&bytes, "word/document.xml");
        let rels = document_xml(&bytes, "word/_rels/document.xml.rels");
        let [b, c, a] =
            <[String; 3]>::try_from(attribute_values(&document, "a:blip", "r:embed")).unwrap();
        let [z, y] =
            <[String; 2]>::try_from(attribute_values(&document, "w:hyperlink", "r:id")).unwrap();
        let added: Vec<String> = attribute_values(&rels, "Relationship", "Id")
            .into_iter()
            .filter(|id| [&a, &b, &c, &y, &z].contains(&id))
            .collect();
        assert_eq!(added, [a, b, c, y, z], "{mode:?}");
    }
}
