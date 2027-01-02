//! Baseline conversion tests.

use weavon_djot::{reader, writer};
use weavon_testkit::format_tests::{assert_reads_recorded, assert_writes_recorded};

#[test]
fn write_djot() {
    assert_writes_recorded(writer, "writer-baseline", "wave3-4", "djot");
}

#[test]
fn read_djot_unordered_list() {
    assert_reads_recorded(
        reader,
        "djot",
        "unordered-list",
        r#"- Sled
  - Runner
  - Rope
- Rack
"#,
    );
}
