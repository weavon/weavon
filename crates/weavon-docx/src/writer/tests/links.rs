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
