//! Baseline conversion tests.

use weavon_tail_writers::{reader, writer};
use weavon_testkit::format_tests::{assert_reads_recorded, assert_writes_recorded};

#[test]
fn write_ansi() {
    assert_writes_recorded(writer, "writer-baseline", "tail", "ansi");
}

#[test]
fn write_texinfo() {
    assert_writes_recorded(writer, "writer-baseline", "tail", "texinfo");
}

#[test]
fn write_icml() {
    assert_writes_recorded(writer, "writer-baseline", "tail", "icml");
}

#[test]
fn write_context() {
    assert_writes_recorded(writer, "writer-baseline", "tail", "context");
}

#[test]
fn write_xml() {
    assert_writes_recorded(writer, "writer-baseline", "tail", "xml");
}

#[test]
fn write_bbcode() {
    assert_writes_recorded(writer, "writer-baseline", "bbcode", "bbcode");
}

#[test]
fn write_bbcode_fluxbb() {
    assert_writes_recorded(writer, "writer-baseline", "bbcode", "bbcode_fluxbb");
}

#[test]
fn write_bbcode_hubzilla() {
    assert_writes_recorded(writer, "writer-baseline", "bbcode", "bbcode_hubzilla");
}

#[test]
fn write_bbcode_phpbb() {
    assert_writes_recorded(writer, "writer-baseline", "bbcode", "bbcode_phpbb");
}

#[test]
fn write_bbcode_steam() {
    assert_writes_recorded(writer, "writer-baseline", "bbcode", "bbcode_steam");
}

#[test]
fn write_bbcode_xenforo() {
    assert_writes_recorded(writer, "writer-baseline", "bbcode", "bbcode_xenforo");
}

#[test]
fn write_context_extensions() {
    assert_writes_recorded(writer, "extensions", "writer-extensions", "context");
}

#[test]
fn read_xml_metadata() {
    assert_reads_recorded(
        reader,
        "xml",
        "metadata",
        r#"<Pandoc api-version="1,23,1,2">
<meta><entry key="title"><MetaInlines>Rain log</MetaInlines></entry><entry key="draft"><MetaBool>true</MetaBool></entry><entry key="site"><MetaString>East bank</MetaString></entry></meta>
<blocks>
<Para>Meet at the north gate.</Para>
</blocks>
</Pandoc>
"#,
    );
}
