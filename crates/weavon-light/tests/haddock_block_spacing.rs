//! Checks how the Haddock writer ends code blocks and spaces lists and rules, as Pandoc does.

use weavon_ast::{Block, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let writer = weavon_light::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

#[test]
fn haddock_writer_spaces_code_blocks_and_lists_like_pandoc() -> TestResult {
    assert_rows! { write("haddock")?:
        ast! { CodeBlock "" } => "\n";
        ast! { CodeBlock "\n" } => "\n";
        ast! { CodeBlock "\n\n" } => ">\n";
        ast! { CodeBlock "\n\n\n" } => ">\n>\n";
        ast! { CodeBlock "x\n\n" } => "> x\n";
        ast! { CodeBlock "x\n\n\n" } => "> x\n>\n";
        ast! { CodeBlock "\nx" } => ">\n> x\n";
        ast! { CodeBlock "a\n\nb" } => "> a\n>\n> b\n";
        ast! { CodeBlock " \n" } => ">  \n";
        ast! { CodeBlock "x\n \n" } => "> x\n>  \n";
        ast! { CodeBlock "\n\nx" } => ">\n>\n> x\n";
        ast! { Para["a"] CodeBlock "\n" Para["b"] } => "a\n\nb\n";
        ast! { Para["a"] CodeBlock "" Para["b"] } => "a\n\nb\n";
        ast! { BulletList[[CodeBlock "\n\n"]] } => "-   \n";
        ast! { BulletList[[CodeBlock "x"]] } => "-   x\n";
        ast! { BulletList[[CodeBlock "x\n\n"]] } => "-   x\n";
        ast! { BulletList[[CodeBlock "x\n\n\n"]] } => "-   x\n    >\n";
        ast! { BulletList[[CodeBlock "\nx"]] } => "-   \n    > x\n";
        ast! { BulletList[[CodeBlock "a\n\nb"]] } => "-   a\n    >\n    > b\n";
        ast! { BulletList[[CodeBlock "\n\n\n"]] } => "-   \n    >\n";
        ast! { BulletList[[CodeBlock "\n\n\nx"]] } => "-   \n    >\n    >\n    > x\n";
        ast! { CodeBlock "x\r\n" } => "> x\r\n";
        ast! { CodeBlock "a\r\nb" } => "> a\r\n> b\n";
        ast! { BulletList[[CodeBlock "\n\n"] [Plain["b"]]] } => "-   \n\n-   b\n";
        ast! { BlockQuote[CodeBlock "\n\n"] } => ">\n";
        ast! { Div[CodeBlock "\n\n"] } => ">\n";
        ast! { Para["a"] CodeBlock "\n\n" Para["b"] } => "a\n\n>\nb\n";
        ast! { CodeBlock "\n" } => "\n";
        ast! { CodeBlock "\n\n" } => ">\n";
        ast! { CodeBlock "\n\n\n" } => ">\n>\n";
        ast! { CodeBlock "x\n\n\n" } => "> x\n>\n";
        ast! { CodeBlock "x" } => "> x\n";
        ast! { CodeBlock "x\n" } => "> x\n";
        ast! { CodeBlock "\nx" } => ">\n> x\n";
        ast! { Para["a"] CodeBlock "\n\n" Para["b"] } => "a\n\n>\nb\n";
        ast! { Para["a"] CodeBlock "x\n\n" Para["b"] } => "a\n\n> x\n\nb\n";
        ast! { CodeBlock "\n\n" CodeBlock "y" } => ">\n> y\n";
        ast! { BulletList[[CodeBlock "\n\n"] [Plain["b"]]] } => "-   \n\n-   b\n";
        ast! { BulletList[[CodeBlock "\n\n"]] } => "-   \n";
        ast! { BlockQuote[CodeBlock "\n\n"] } => ">\n";
        ast! { BulletList[[CodeBlock "x"] [Plain["b"]]] } => "-   x\n\n-   b\n";
        ast! { BulletList[[CodeBlock "x\n"] [Plain["b"]]] } => "-   x\n\n-   b\n";
        ast! { BulletList[[CodeBlock "x\n\n"] [Plain["b"]]] } => "-   x\n\n-   b\n";
        ast! { BulletList[[CodeBlock "x\n\n\n"] [Plain["b"]]] } => "-   x\n    >\n-   b\n";
        ast! { BulletList[[CodeBlock "\n"] [Plain["b"]]] } => "-   \n\n-   b\n";
        ast! { BulletList[[CodeBlock "\n\n"] [Plain["b"]]] } => "-   \n\n-   b\n";
        ast! { BulletList[[CodeBlock "\n\n\n"] [Plain["b"]]] } => "-   \n    >\n-   b\n";
        ast! { BulletList[[CodeBlock "\nx"] [Plain["b"]]] } => "-   \n    > x\n\n-   b\n";
        ast! { BulletList[[CodeBlock "\n\n" Plain["c"]] [Plain["b"]]] }
            => "-   \n\n    c\n\n-   b\n";
        ast! { BulletList[[Plain["a"] CodeBlock "\n\n"] [Plain["b"]]] } => "-   a\n    >\n-   b\n";
        ast! { BulletList[[Plain["a"] CodeBlock "x\n\n"] [Plain["b"]]] }
            => "-   a\n    > x\n\n-   b\n";
        ast! { CodeBlock "\n\n" Plain["b"] } => ">\nb\n";
        ast! { CodeBlock "\n" Para["b"] } => "b\n";
        ast! { Para["a"] CodeBlock "\n" Para["b"] } => "a\n\nb\n";
        ast! { BlockQuote[CodeBlock "\n\n"] Para["b"] } => ">\nb\n";
        ast! { BulletList[[Plain["a"] Plain["c"]] [Plain["b"]]] } => "-   a\n    c\n-   b\n";
        ast! { BulletList[[Plain["a"]] [Plain["b"]]] } => "-   a\n-   b\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["c"]]]] [Plain["b"]]] }
            => "-   a\n    -   c\n-   b\n";
        ast! { BulletList[[Div[Plain["a"]]] [Plain["b"]]] } => "-   a\n\n-   b\n";
        ast! { BulletList[[Plain["a"]] [CodeBlock "x"]] } => "-   a\n\n-   x\n";
        ast! { BulletList[[Plain["a"]] [CodeBlock "x"] [Plain["b"]]] }
            => "-   a\n\n-   x\n\n-   b\n";
        ast! { BulletList[[HorizontalRule] [Plain["b"]]] }
            => "-   \n\n    ________________________________________________________________________\n\n-   b\n";
        ast! { BulletList[[Plain["a"] CodeBlock "x"]] } => "-   a\n    > x\n";
        ast! { BulletList[[Plain["a"] Para["c"]] [Plain["b"]]] } => "-   a\n    c\n\n-   b\n";
        ast! { BulletList[[Para["a"]] [Plain["b"]]] } => "-   a\n\n-   b\n";
        ast! { OrderedList (1 Decimal Period) [[CodeBlock "x"] [Plain["b"]]] }
            => "1.  x\n\n2.  b\n";
        ast! { BulletList[[BlockQuote[Plain["a"]]] [Plain["b"]]] } => "-   a\n\n-   b\n";
        ast! { BulletList[[RawBlock "haddock" "r"] [Plain["b"]]] } => "-   r\n\n-   b\n";
        ast! { CodeBlock "x" Plain["b"] } => "> x\n\nb\n";
        ast! { Plain["a"] CodeBlock "x" } => "a\n> x\n";
        ast! { DefinitionList[["t"] ([CodeBlock "x"]) ["u"] ([Plain["d"]])] }
            => "[t]\n    > x\n\n[u]\n    d\n";
        ast! { BulletList[[Plain["b"]] [Para["a"]]] } => "-   b\n\n-   a\n";
        ast! { BulletList[[Plain["b"]] [Para["a"]] [Plain["c"]]] } => "-   b\n\n-   a\n\n-   c\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["c"]]] Plain["d"]] [Plain["z"]]] }
            => "-   a\n    -   c\n\n    d\n-   z\n";
        ast! { BulletList[[Plain["a"] BulletList[[Para["c"]]]] [Plain["z"]]] }
            => "-   a\n    -   c\n\n-   z\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["c"]] [Para["e"]]]] [Plain["z"]]] }
            => "-   a\n    -   c\n\n    -   e\n\n-   z\n";
        ast! { BulletList[[Header 1 ["h"]] [Plain["z"]]] } => "-   = h\n\n-   z\n";
        ast! { BulletList[[LineBlock[["l"]]] [Plain["z"]]] } => "-   l\n\n-   z\n";
        ast! { BulletList[[DefinitionList[["t"] ([Plain["d"]])]] [Plain["z"]]] }
            => "-   [t]\n        d\n\n-   z\n";
        ast! { BulletList[[DefinitionList[["t"] ([Para["d"]])]] [Plain["z"]]] }
            => "-   [t]\n        d\n\n-   z\n";
        ast! { BulletList[[Div[Plain["a"]] Plain["c"]] [Plain["z"]]] }
            => "-   a\n\n    c\n\n-   z\n";
        ast! { BulletList[[Div[]] [Plain["z"]]] } => "-   \n\n-   z\n";
        ast! { BulletList[[BlockQuote[Para["a"]]] [Plain["z"]]] } => "-   a\n\n-   z\n";
        ast! { BulletList[[CodeBlock "x" Para["c"]] [Plain["z"]]] } => "-   x\n\n    c\n\n-   z\n";
        ast! { BulletList[[RawBlock "html" "r"] [Plain["z"]]] } => "-   \n\n-   z\n";
        ast! { BulletList[[Para["a"] Plain["c"]] [Plain["z"]]] } => "-   a\n\n    c\n\n-   z\n";
        ast! { BulletList[[Plain["a"] CodeBlock "\n\n\n"] [Plain["z"]]] }
            => "-   a\n    >\n    >\n-   z\n";
        ast! { BulletList[[Plain["a"]]] Para["p"] } => "-   a\n\np\n";
        ast! { BulletList[[CodeBlock "x"]] Para["p"] } => "-   x\n\np\n";
        ast! { BulletList[[CodeBlock "\n\n\n"]] Para["p"] } => "-   \n    >\np\n";
        ast! { Div[Plain["a"]] Plain["b"] } => "a\n\nb\n";
        ast! { Div[] Plain["b"] } => "b\n";
        ast! { OrderedList (9 Decimal Period) [[CodeBlock "x"] [Plain["b"]]] }
            => "9.  x\n\n10. b\n";
        ast! { BulletList[[] [Plain["b"]]] } => "-   \n\n-   b\n";
        ast! { BulletList[[Plain["a"]] []] } => "-   a\n-   \n";
        ast! { BulletList[[Plain["a"]] [] [Plain["c"]]] } => "-   a\n-   \n\n-   c\n";
        ast! { BulletList[[Plain["a"] RawBlock "haddock" "r"] [Plain["b"]]] }
            => "-   a\n    r\n\n-   b\n";
        ast! { BulletList[[Plain["a"] RawBlock "haddock" "r" Plain["c"]] [Plain["b"]]] }
            => "-   a\n    r\n    c\n-   b\n";
        ast! { BulletList[[BulletList[[Plain["c"]]]] [Plain["b"]]] } => "-   -   c\n-   b\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["c"]]] BulletList[[Plain["d"]]]]
            [Plain["b"]]] }
            => "-   a\n    -   c\n\n    -   d\n-   b\n";
        ast! { BulletList[[Plain["a"] OrderedList (1 Decimal Period) [[Plain["c"]] [Para["x"]]]]
            [Plain["b"]]] }
            => "-   a\n    1.  c\n\n    2.  x\n\n-   b\n";
        ast! { BulletList[[Plain["a"] DefinitionList[["t"] ([Plain["d"]])]] [Plain["b"]]] }
            => "-   a\n    [t]\n        d\n-   b\n";
        ast! { BulletList[[Plain["a"] Div[Plain["c"]]] [Plain["b"]]] } => "-   a\n    c\n\n-   b\n";
        ast! { DefinitionList[["t"] ([CodeBlock "x"]) ["u"] ([Plain["d"]])] }
            => "[t]\n    > x\n\n[u]\n    d\n";
        ast! { DefinitionList[["t"] ([Plain["d"]]) ["u"] ([Plain["e"]])] }
            => "[t]\n    d\n[u]\n    e\n";
        ast! { DefinitionList[["t"] ([Plain["d"] Para["e"]]) ["u"] ([Plain["f"]])] }
            => "[t]\n    d\n    e\n[u]\n    f\n";
        ast! { DefinitionList[["t"] ([Para["d"]]) ["u"] ([Plain["f"]])] }
            => "[t]\n    d\n\n[u]\n    f\n";
        ast! { DefinitionList[["t"] ([Plain["d"]] [Plain["e"]]) ["u"] ([Plain["f"]])] }
            => "[t]\n    d\n    e\n[u]\n    f\n";
        ast! { DefinitionList[["t"] ([CodeBlock "x"] [Plain["e"]]) ["u"] ([Plain["f"]])] }
            => "[t]\n    > x\n\n    e\n\n[u]\n    f\n";
        ast! { DefinitionList[["t"] ([CodeBlock "\n\n\n"]) ["u"] ([Plain["f"]])] }
            => "[t]\n    >\n    >\n[u]\n    f\n";
        ast! { RawBlock "haddock" "r" Plain["b"] } => "r\nb\n";
        ast! { Plain["a"] RawBlock "haddock" "r" } => "a\nr\n";
        ast! { BulletList[[OrderedList (1 Decimal Period) [[Plain["c"]]]] [Plain["b"]]] }
            => "-   1.  c\n-   b\n";
        ast! { BulletList[[DefinitionList[["t"] ([Plain["d"]])]] [Plain["b"]]] }
            => "-   [t]\n        d\n\n-   b\n";
        ast! { BulletList[[BulletList[[Plain["c"]]] Para["x"]] [Plain["b"]]] }
            => "-   -   c\n\n    x\n\n-   b\n";
        ast! { BulletList[[Plain["a"]] [BulletList[[Plain["c"]]]] [Plain["b"]]] }
            => "-   a\n-   -   c\n-   b\n";
        ast! { BulletList[[HorizontalRule] [Plain["b"]]] }
            => "-   \n\n    ________________________________________________________________________\n\n-   b\n";
        ast! { BulletList[[Plain["a"] HorizontalRule] [Plain["b"]]] }
            => "-   a\n\n    ________________________________________________________________________\n\n-   b\n";
        ast! { Plain["a"] HorizontalRule Plain["b"] }
            => "a\n\n________________________________________________________________________\n\nb\n";
        ast! { Para["a"] HorizontalRule Plain["b"] }
            => "a\n\n________________________________________________________________________\n\nb\n";
        ast! { HorizontalRule }
            => "________________________________________________________________________\n";
        ast! { DefinitionList[["t"] ([HorizontalRule])] }
            => "[t]\n\n    ________________________________________________________________________\n";
    }
    Ok(())
}
