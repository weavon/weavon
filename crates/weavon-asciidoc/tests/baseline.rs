//! Baseline conversion tests.

use weavon_asciidoc::{reader, writer};
use weavon_testkit::format_tests::{assert_reads_recorded, assert_writes_recorded};

#[test]
fn write_asciidoc() {
    assert_writes_recorded(writer, "writer-baseline", "wave3-4", "asciidoc");
}

#[test]
fn write_asciidoctor() {
    assert_writes_recorded(writer, "writer-baseline", "wave3-4", "asciidoctor");
}

#[test]
fn write_asciidoc_legacy() {
    assert_writes_recorded(writer, "writer-baseline", "wave3-4", "asciidoc_legacy");
}

#[test]
fn read_asciidoc_metadata() {
    assert_reads_recorded(
        reader,
        "asciidoc",
        "metadata",
        r#"= Salt shed
Ava North <ava@example.org>
2026-04-07
:description: Record of the salt store.

Open the upper hatch.
"#,
    );
}
