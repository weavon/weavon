//! Checks the space around blocks and items that write nothing. The expected
//! texts are the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block, Format, Inline, Meta, Pandoc, Target};
use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn raw() -> Block {
    Block::raw_block(Format::new("x"), "b".into())
}

#[test]
fn a_part_without_content_adds_no_gap() -> TestResult {
    let empty_link = Inline::link(Attr::default(), vec![], Target::new("", ""));
    for (format, blocks, expected) in rows! {
        "t2t", ast! { BulletList[[Plain["a"] BulletList[[Plain["b"]] []]] [Plain["c"]]] }
            => "- a\n  - b\n  -\n- c\n";
        "t2t", ast! { Para["a" Note[Para["b" _] Para["c"]]] } => "a(b \n\nc)\n";
        "vimdoc", ast! { BlockQuote[Para[Emph[]] Para[empty_link]] Para["a"] } => "a\n";
        "haddock", ast! { OrderedList[[Para[Emph["a/b"]] raw()] [Plain["c"]]] Div[] Para["d"] }
            => "1.  /a\\/b/\n\n2.  c\n\nd\n";
        "muse", ast! { BlockQuote[Para[Strong["a"]] raw()] }
            => "<quote>\n**a**\n\n<literal style=\"x\">\nb\n</literal>\n</quote>\n";
    } {
        let writer = weavon_light::writer(format).ok_or("Missing writer.")?;
        let doc = Pandoc {
            meta: Meta::default(),
            blocks,
        };
        let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
        let text = String::from_utf8(output.into_bytes())?;
        assert_eq!(text.trim_end(), expected.trim_end(), "{format}");
    }
    Ok(())
}
