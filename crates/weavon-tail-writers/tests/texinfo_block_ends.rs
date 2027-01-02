//! Checks the blank lines that the Texinfo writer writes around code blocks in items, quotes, divs and notes, as Pandoc does.

use weavon_ast::{Block, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let writer = weavon_tail_writers::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

#[test]
fn texinfo_writer_spaces_code_blocks_in_containers_like_pandoc() -> TestResult {
    assert_rows! { write("texinfo")?:
        ast! { BulletList[[CodeBlock "x"]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n";
        ast! { BulletList[[Para["a"]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\na\n\n@end itemize\n";
        ast! { BulletList[[Plain["a"]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\na\n@end itemize\n";
        ast! { BulletList[[CodeBlock "x" Para["a"]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\na\n\n@end itemize\n";
        ast! { BulletList[[Para["a"] CodeBlock "x"]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\na\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n";
        ast! { BulletList[[Plain["a"]] [CodeBlock "x"]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\na\n@item\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n";
        ast! { BulletList[[BlockQuote[Para["a"]]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\n@quotation\na\n@end quotation\n@end itemize\n";
        ast! { BulletList[[RawBlock "texinfo" "x"]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\nx\n@end itemize\n";
        ast! { BulletList[[Div[CodeBlock "x"]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\n@end itemize\n";
        ast! { BulletList[[HorizontalRule]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\n@iftex\n@bigskip@hrule@bigskip\n@end iftex\n@ifnottex\n------------------------------------------------------------------------\n@end ifnottex\n\n@end itemize\n";
        ast! { OrderedList (1 Decimal Period) [[CodeBlock "x"]] }
            => "@node Top\n@top Top\n\n@enumerate \n@item\n\n@verbatim\nx\n@end verbatim\n\n@end enumerate\n";
        ast! { DefinitionList[["t"] ([CodeBlock "x"])] }
            => "@node Top\n@top Top\n\n@table @asis\n@item t\n\n@verbatim\nx\n@end verbatim\n\n@end table\n";
        ast! { BlockQuote[CodeBlock "x"] }
            => "@node Top\n@top Top\n\n@quotation\n\n@verbatim\nx\n@end verbatim\n\n@end quotation\n";
        ast! { BlockQuote[Para["a"]] } => "@node Top\n@top Top\n\n@quotation\na\n@end quotation\n";
        ast! { BlockQuote[Plain["a"]] } => "@node Top\n@top Top\n\n@quotation\na\n@end quotation\n";
        ast! { BlockQuote[CodeBlock "x" Para["a"]] }
            => "@node Top\n@top Top\n\n@quotation\n\n@verbatim\nx\n@end verbatim\n\na\n@end quotation\n";
        ast! { BlockQuote[Para["a"] CodeBlock "x"] }
            => "@node Top\n@top Top\n\n@quotation\na\n\n@verbatim\nx\n@end verbatim\n\n@end quotation\n";
        ast! { BlockQuote[] } => "@node Top\n@top Top\n\n@quotation\n@end quotation\n";
        ast! { BlockQuote[BlockQuote[Para["a"]]] }
            => "@node Top\n@top Top\n\n@quotation\n@quotation\na\n@end quotation\n@end quotation\n";
        ast! { BlockQuote[RawBlock "texinfo" "x"] }
            => "@node Top\n@top Top\n\n@quotation\nx\n@end quotation\n";
        ast! { BlockQuote[Div[CodeBlock "x"]] }
            => "@node Top\n@top Top\n\n@quotation\n\n@verbatim\nx\n@end verbatim\n\n@end quotation\n";
        ast! { BlockQuote[HorizontalRule] }
            => "@node Top\n@top Top\n\n@quotation\n@iftex\n@bigskip@hrule@bigskip\n@end iftex\n@ifnottex\n------------------------------------------------------------------------\n@end ifnottex\n\n@end quotation\n";
        ast! { BlockQuote[BulletList[[Plain["a"]]]] }
            => "@node Top\n@top Top\n\n@quotation\n@itemize\n@item\na\n@end itemize\n\n@end quotation\n";
        ast! { Div[CodeBlock "x"] } => "@node Top\n@top Top\n\n@verbatim\nx\n@end verbatim\n";
        ast! { Para["a"] Div[CodeBlock "x"] }
            => "@node Top\n@top Top\n\na\n\n@verbatim\nx\n@end verbatim\n";
        ast! { BulletList[[Div[Para["a"]]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\na\n@end itemize\n";
        ast! { BulletList[[Div[Plain["a"]]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\na\n@end itemize\n";
        ast! { BlockQuote[Div[Para["a"]]] }
            => "@node Top\n@top Top\n\n@quotation\na\n@end quotation\n";
        ast! { Div[Para["a"]] Para["b"] } => "@node Top\n@top Top\n\na\nb\n";
        ast! { Div[CodeBlock "x"] Para["b"] }
            => "@node Top\n@top Top\n\n@verbatim\nx\n@end verbatim\n\nb\n";
        ast! { Div[BulletList[[Plain["a"]]]] Para["b"] }
            => "@node Top\n@top Top\n\n@itemize\n@item\na\n@end itemize\n\nb\n";
        ast! { Div[Div[CodeBlock "x"]] Para["b"] }
            => "@node Top\n@top Top\n\n@verbatim\nx\n@end verbatim\n\nb\n";
        ast! { BulletList[[Div[CodeBlock "x"] Para["a"]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\n\n@verbatim\nx\n@end verbatim\n\na\n\n@end itemize\n";
        ast! { BlockQuote[DefinitionList[["t"] ([Plain["d"]])]] }
            => "@node Top\n@top Top\n\n@quotation\n@table @asis\n@item t\n\nd\n@end table\n\n@end quotation\n";
        ast! { BlockQuote[table!([AlignDefault], body: vec![row![cell!(ast!(Plain["c"]))]])] }
            => "@node Top\n@top Top\n\n@quotation\n@multitable {c} \n@item \nc\n@end multitable\n\n@end quotation\n";
        ast! { BlockQuote[OrderedList (1 Decimal Period) [[Plain["a"]]]] }
            => "@node Top\n@top Top\n\n@quotation\n@enumerate \n@item\na\n@end enumerate\n\n@end quotation\n";
        ast! { BlockQuote[CodeBlock "x" CodeBlock "y"] }
            => "@node Top\n@top Top\n\n@quotation\n\n@verbatim\nx\n@end verbatim\n\n@verbatim\ny\n@end verbatim\n\n@end quotation\n";
        ast! { BlockQuote[BlockQuote[CodeBlock "x"]] }
            => "@node Top\n@top Top\n\n@quotation\n@quotation\n\n@verbatim\nx\n@end verbatim\n\n@end quotation\n@end quotation\n";
        ast! { BlockQuote[CodeBlock "x"] Para["b"] }
            => "@node Top\n@top Top\n\n@quotation\n\n@verbatim\nx\n@end verbatim\n\n@end quotation\nb\n";
        ast! { BulletList[[BlockQuote[CodeBlock "x"]]] }
            => "@node Top\n@top Top\n\n@itemize\n@item\n@quotation\n\n@verbatim\nx\n@end verbatim\n\n@end quotation\n@end itemize\n";
        ast! { CodeBlock "x" CodeBlock "y" }
            => "@node Top\n@top Top\n\n@verbatim\nx\n@end verbatim\n\n@verbatim\ny\n@end verbatim\n";
        ast! { Plain["a"] CodeBlock "x" }
            => "@node Top\n@top Top\n\na\n\n@verbatim\nx\n@end verbatim\n";
        ast! { Header 1 {"h"} ["H"] CodeBlock "x" }
            => "@node Top\n@top Top\n\n@menu\n* H::\n@end menu\n\n@node H\n@chapter H\n\n@verbatim\nx\n@end verbatim\n";
        ast! { Para["a" Note[CodeBlock "x"]] }
            => "@node Top\n@top Top\n\na@footnote{\n\n@verbatim\nx\n@end verbatim\n\n}\n";
    }
    Ok(())
}
