//! Baseline conversion tests.

use weavon_testkit::format_tests::{assert_reads_recorded, assert_writes_recorded};
use weavon_wiki::{reader, writer};

#[test]
fn write_mediawiki() {
    assert_writes_recorded(writer, "writer-baseline", "wiki", "mediawiki");
}

#[test]
fn write_dokuwiki() {
    assert_writes_recorded(writer, "writer-baseline", "wiki", "dokuwiki");
}

#[test]
fn write_jira() {
    assert_writes_recorded(writer, "writer-baseline", "wiki", "jira");
}

#[test]
fn write_xwiki() {
    assert_writes_recorded(writer, "writer-baseline", "wiki", "xwiki");
}

#[test]
fn write_zimwiki() {
    assert_writes_recorded(writer, "writer-baseline", "wiki", "zimwiki");
}

#[test]
fn read_dokuwiki_preformatted() {
    assert_reads_recorded(
        reader,
        "dokuwiki",
        "preformatted",
        r#"  Keep  the  spaces.
  Check the second line.
"#,
    );
}
