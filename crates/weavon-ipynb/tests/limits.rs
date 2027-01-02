//! The deadline, the cancel token and the output limit of a conversion.

use weavon_ast::{Attr, Block, MetaValue, Pandoc};
use weavon_testkit::format_tests::{
    assert_readers_stop, assert_writers_keep_the_output_limit, assert_writers_stop, paragraphs,
};

const READERS: &[(&str, &str)] = &[
    (
        "ipynb",
        r#"{"cells":[{"cell_type":"markdown","metadata":{},"source":["a"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    ),
    (
        "ipynb",
        r#"{"cells":[{"cell_type":"code","metadata":{},"execution_count":null,"outputs":[],"source":["a"]}],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    ),
    (
        "ipynb",
        r#"{"cells":[],"metadata":{},"nbformat":4,"nbformat_minor":5}"#,
    ),
];
const WRITERS: &[&str] = &["ipynb"];

#[test]
fn a_reader_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_readers_stop(weavon_ipynb::reader, READERS);
}

fn code_cell() -> Pandoc {
    let classes = vec!["cell".into(), "code".into()];
    let code = Block::code_block(Attr::default(), "a".into());
    Pandoc {
        blocks: vec![Block::div(Attr::new("", classes, Vec::new()), vec![code])],
        ..Pandoc::default()
    }
}

fn metadata() -> Pandoc {
    let mut document = Pandoc::default();
    let fields = [("key".into(), MetaValue::MetaString("value".into()))].into();
    document.meta.insert("jupyter", MetaValue::MetaMap(fields));
    document
}

#[test]
fn a_writer_stops_at_the_deadline_and_at_the_cancel_token() {
    assert_writers_stop(
        weavon_ipynb::writer,
        WRITERS,
        &[paragraphs(), code_cell(), Pandoc::default(), metadata()],
    );
}

#[test]
fn a_writer_keeps_the_output_limit() {
    assert_writers_keep_the_output_limit(weavon_ipynb::writer, WRITERS, &paragraphs());
}
