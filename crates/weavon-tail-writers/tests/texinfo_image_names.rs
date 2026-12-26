//! Checks the file name of a Texinfo image. The expected text is the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline, Pandoc, Target};
use weavon_core::{Context, WriterOptions};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn the_file_name_of_an_image_has_no_escapes_like_pandoc() -> TestResult {
    let writer = weavon_tail_writers::writer("texinfo").ok_or("Missing writer.")?;
    for (url, expected) in [
        ("logo@2x.png", "@image{logo@2x,,,,png}"),
        ("a{b}.png", "@image{a{b},,,,png}"),
        ("a’b—c–d…e.png", "@image{a’b—c–d…e,,,,png}"),
        ("a\u{a0}b.png", "@image{a\u{a0}b,,,,png}"),
        ("a.p@g", "@image{a,,,,p@g}"),
        ("http://h/a@b.png", "@image{http://h/a@b,,,,png}"),
        ("a%40b%7B.png", "@image{a@b{,,,,png}"),
    ] {
        let image = Inline::image(Attr::default(), vec![], Target::new(url, ""));
        let doc = Pandoc {
            blocks: vec![Block::Plain(vec![image])],
            ..Pandoc::default()
        };
        let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
        let output = String::from_utf8(output.into_bytes())?;
        assert_eq!(
            output.trim_end(),
            format!("@node Top\n@top Top\n\n{expected}")
        );
    }
    Ok(())
}
