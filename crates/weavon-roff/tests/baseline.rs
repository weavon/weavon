//! Baseline conversion tests.

use weavon_roff::{reader, writer};
use weavon_testkit::format_tests::{assert_reads_recorded, assert_writes_recorded};

#[test]
fn write_man() {
    assert_writes_recorded(writer, "writer-baseline", "roff", "man");
}

#[test]
fn write_ms() {
    assert_writes_recorded(writer, "writer-baseline", "roff", "ms");
}

#[test]
fn read_man_escapes() {
    assert_reads_recorded(
        reader,
        "man",
        "escapes",
        r#"Read 7\(de, allow \(+-2 units, and enter \e to quit.
"#,
    );
}
