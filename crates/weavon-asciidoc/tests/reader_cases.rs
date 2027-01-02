//! Compare small inputs with the recorded reader output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_core::{Context, Reader, ReaderOptions, Sources};

include!("../../weavon-native/tests/shared/recorded_cases.rs");

#[test]
fn each_input_gives_the_recorded_blocks() {
    recorded_cases::assert_reader(weavon_asciidoc::reader, include_str!("reader_cases.jsonl"));
}

#[test]
fn an_attribute_line_after_a_list_adds_no_block() {
    let Some(Reader::Text(reader)) = weavon_asciidoc::reader("asciidoc") else {
        panic!("Expected a text reader for asciidoc.");
    };
    let read = |input: &str| {
        let options = ReaderOptions::default();
        reader.read(&Sources::from_text(input), &options, &mut Context::pure())
    };
    for list in ["* a\n", ". a\n", "a:: b\n", "* a\n+\nb\n"] {
        for line in ["[NOTE]\n", "[quote,a,b]\n", "[NOTE]\n.Title\n"] {
            let input = format!("{list}{line}");
            assert_eq!(read(&input), read(list), "{input:?}");
        }
    }
}
