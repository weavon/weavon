//! Compare small inputs with the recorded reader output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

include!("../../weavon-native/tests/shared/recorded_cases.rs");

#[test]
fn each_input_gives_the_recorded_document() {
    recorded_cases::assert_reader(
        weavon_xmlformats::reader,
        include_str!("reader_cases.jsonl"),
    );
}
