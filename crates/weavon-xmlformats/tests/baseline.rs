//! Baseline conversion tests.

use weavon_core::WriterOptions;
use weavon_templates::Template;
use weavon_testkit::format_tests::{
    assert_reads_recorded, assert_writes_recorded, assert_writes_recorded_with,
};
use weavon_xmlformats::{reader, writer};

#[test]
fn write_docbook() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "docbook");
}

#[test]
fn write_docbook4() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "docbook4");
}

#[test]
fn write_docbook5() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "docbook5");
}

#[test]
fn write_jats() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "jats");
}

#[test]
fn write_jats_archiving() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "jats_archiving");
}

#[test]
fn write_jats_publishing() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "jats_publishing");
}

#[test]
fn write_jats_articleauthoring() {
    assert_writes_recorded(
        writer,
        "writer-baseline",
        "xmlformats",
        "jats_articleauthoring",
    );
}

#[test]
fn write_tei() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "tei");
}

#[test]
fn write_fb2() {
    assert_writes_recorded(writer, "writer-baseline", "xmlformats", "fb2");
}

#[test]
fn write_jats_extensions() {
    let text = "<article>\n<body>\n$body$\n</body>\n<back>\n$back$\n</back>\n</article>\n";
    let template = Template::compile("citations.jats", text, 128, &mut |_| Err(()));
    let mut options = WriterOptions::default();
    options.template = Some(template.unwrap());
    assert_writes_recorded_with(writer, "extensions", "writer-extensions", "jats", options);
}

#[test]
fn read_fb2_inline_image() {
    assert_reads_recorded(
        reader,
        "fb2",
        "inline-image",
        r#"<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<body><section>
<p>The sign <image l:href="lamp.png" alt="A lantern"/> marked the steps.</p>
</section></body>
</FictionBook>
"#,
    );
}

#[test]
fn read_fb2_block_image() {
    assert_reads_recorded(
        reader,
        "fb2",
        "block-image",
        r#"<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<body><section>
<image l:href="bank.png" alt="Steps by the bank" title="The landing"/>
</section></body>
</FictionBook>
"#,
    );
}
