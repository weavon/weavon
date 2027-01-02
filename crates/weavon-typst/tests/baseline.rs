//! Baseline conversion tests.

use weavon_testkit::format_tests::{assert_reads_recorded, assert_writes_recorded};
use weavon_typst::{reader, writer};

#[test]
fn write_typst() {
    assert_writes_recorded(writer, "writer-baseline", "wave3-4", "typst");
}

#[test]
fn read_typst_quote() {
    assert_reads_recorded(
        reader,
        "typst",
        "quote",
        r#"#quote(block: true, attribution: [Mira Lake])[Keep the sensor above the ledge.]
"#,
    );
}
