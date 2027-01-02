//! Compare small documents with the recorded output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

include!("../../weavon-native/tests/shared/recorded_cases.rs");

#[test]
fn each_case_matches_the_recorded_output() {
    recorded_cases::assert_writer(
        weavon_xmlformats::writer,
        include_str!("oracle_cases.jsonl"),
    );
}
