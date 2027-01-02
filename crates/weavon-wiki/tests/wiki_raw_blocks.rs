//! Checks how the DokuWiki, ZimWiki, XWiki and Jira writers write raw blocks, as Pandoc does.

use weavon_ast::{Block, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        blocks,
        ..Pandoc::default()
    };
    let writer = weavon_wiki::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

#[test]
fn wiki_writers_keep_raw_block_text_like_pandoc() -> TestResult {
    assert_rows! { write("dokuwiki")?:
        ast! { Para["a"] RawBlock "dokuwiki" "" Para["b"] } => "a\n\n\nb\n";
        ast! { RawBlock "dokuwiki" "" Para["b"] } => "\nb\n";
        ast! { Para["a"] RawBlock "dokuwiki" "" } => "a\n\n";
        ast! { Div[RawBlock "dokuwiki" ""] } => "\n";
        ast! { BulletList[[RawBlock "dokuwiki" ""] [Plain["z"]]] }
            => "  * <WRAP>\n\n</WRAP>\n  * z\n";
        ast! { BlockQuote[RawBlock "dokuwiki" ""] } => "\n";
        ast! { Para["a"] RawBlock "dokuwiki" "\n" Para["b"] } => "a\n\n\n\nb\n";
        ast! { RawBlock "dokuwiki" "\n" Para["b"] } => "\n\nb\n";
        ast! { Para["a"] RawBlock "dokuwiki" "\n" } => "a\n\n\n";
        ast! { Div[RawBlock "dokuwiki" "\n"] } => "\n\n";
        ast! { BulletList[[RawBlock "dokuwiki" "\n"] [Plain["z"]]] }
            => "  * <WRAP>\n\n\n</WRAP>\n  * z\n";
        ast! { BlockQuote[RawBlock "dokuwiki" "\n"] } => "\n";
        ast! { Para["a"] RawBlock "dokuwiki" "\n\n" Para["b"] } => "a\n\n\n\n\nb\n";
        ast! { RawBlock "dokuwiki" "\n\n" Para["b"] } => "\n\n\nb\n";
        ast! { Para["a"] RawBlock "dokuwiki" "\n\n" } => "a\n\n\n\n";
        ast! { Div[RawBlock "dokuwiki" "\n\n"] } => "\n\n\n";
        ast! { BulletList[[RawBlock "dokuwiki" "\n\n"] [Plain["z"]]] }
            => "  * <WRAP>\n\n\n\n</WRAP>\n  * z\n";
        ast! { BlockQuote[RawBlock "dokuwiki" "\n\n"] } => "\n\n";
        ast! { Para["a"] RawBlock "dokuwiki" "x" Para["b"] } => "a\n\nx\nb\n";
        ast! { RawBlock "dokuwiki" "x" Para["b"] } => "x\nb\n";
        ast! { Para["a"] RawBlock "dokuwiki" "x" } => "a\n\nx\n";
        ast! { Div[RawBlock "dokuwiki" "x"] } => "x\n";
        ast! { BulletList[[RawBlock "dokuwiki" "x"] [Plain["z"]]] }
            => "  * <WRAP>\nx\n</WRAP>\n  * z\n";
        ast! { BlockQuote[RawBlock "dokuwiki" "x"] } => "x\n";
        ast! { Para["a"] RawBlock "dokuwiki" "x\n" Para["b"] } => "a\n\nx\n\nb\n";
        ast! { RawBlock "dokuwiki" "x\n" Para["b"] } => "x\n\nb\n";
        ast! { Para["a"] RawBlock "dokuwiki" "x\n" } => "a\n\nx\n";
        ast! { Div[RawBlock "dokuwiki" "x\n"] } => "x\n\n";
        ast! { BulletList[[RawBlock "dokuwiki" "x\n"] [Plain["z"]]] }
            => "  * <WRAP>\nx\n\n</WRAP>\n  * z\n";
        ast! { BlockQuote[RawBlock "dokuwiki" "x\n"] } => "x\n";
        ast! { Para["a"] RawBlock "dokuwiki" "x\n\n" Para["b"] } => "a\n\nx\n\n\nb\n";
        ast! { RawBlock "dokuwiki" "x\n\n" Para["b"] } => "x\n\n\nb\n";
        ast! { Para["a"] RawBlock "dokuwiki" "x\n\n" } => "a\n\nx\n\n";
        ast! { Div[RawBlock "dokuwiki" "x\n\n"] } => "x\n\n\n";
        ast! { BulletList[[RawBlock "dokuwiki" "x\n\n"] [Plain["z"]]] }
            => "  * <WRAP>\nx\n\n\n</WRAP>\n  * z\n";
        ast! { BlockQuote[RawBlock "dokuwiki" "x\n\n"] } => "x\n\n";
        ast! { Para["a"] RawBlock "dokuwiki" "\nx" Para["b"] } => "a\n\n\nx\nb\n";
        ast! { RawBlock "dokuwiki" "\nx" Para["b"] } => "\nx\nb\n";
        ast! { Para["a"] RawBlock "dokuwiki" "\nx" } => "a\n\n\nx\n";
        ast! { Div[RawBlock "dokuwiki" "\nx"] } => "\nx\n";
        ast! { BulletList[[RawBlock "dokuwiki" "\nx"] [Plain["z"]]] }
            => "  * <WRAP>\n\nx\n</WRAP>\n  * z\n";
        ast! { BlockQuote[RawBlock "dokuwiki" "\nx"] } => "\nx\n";
    }
    assert_rows! { write("zimwiki")?:
        ast! { Para["a"] RawBlock "zimwiki" "" Para["b"] } => "a\n\n\nb\n";
        ast! { RawBlock "zimwiki" "" Para["b"] } => "\nb\n";
        ast! { Para["a"] RawBlock "zimwiki" "" } => "a\n\n";
        ast! { Div[RawBlock "zimwiki" ""] } => "\n";
        ast! { BulletList[[RawBlock "zimwiki" ""] [Plain["z"]]] } => "* \n* z\n";
        ast! { BlockQuote[RawBlock "zimwiki" ""] } => "\n";
        ast! { Para["a"] RawBlock "zimwiki" "\n" Para["b"] } => "a\n\n\n\nb\n";
        ast! { RawBlock "zimwiki" "\n" Para["b"] } => "\n\nb\n";
        ast! { Para["a"] RawBlock "zimwiki" "\n" } => "a\n\n\n";
        ast! { Div[RawBlock "zimwiki" "\n"] } => "\n\n";
        ast! { BulletList[[RawBlock "zimwiki" "\n"] [Plain["z"]]] } => "* \n\n* z\n";
        ast! { BlockQuote[RawBlock "zimwiki" "\n"] } => "> \n";
        ast! { Para["a"] RawBlock "zimwiki" "\n\n" Para["b"] } => "a\n\n\n\n\nb\n";
        ast! { RawBlock "zimwiki" "\n\n" Para["b"] } => "\n\n\nb\n";
        ast! { Para["a"] RawBlock "zimwiki" "\n\n" } => "a\n\n\n\n";
        ast! { Div[RawBlock "zimwiki" "\n\n"] } => "\n\n\n";
        ast! { BulletList[[RawBlock "zimwiki" "\n\n"] [Plain["z"]]] } => "* \n\n\n* z\n";
        ast! { BlockQuote[RawBlock "zimwiki" "\n\n"] } => "> \n> \n";
        ast! { Para["a"] RawBlock "zimwiki" "x" Para["b"] } => "a\n\nx\nb\n";
        ast! { RawBlock "zimwiki" "x" Para["b"] } => "x\nb\n";
        ast! { Para["a"] RawBlock "zimwiki" "x" } => "a\n\nx\n";
        ast! { Div[RawBlock "zimwiki" "x"] } => "x\n";
        ast! { BulletList[[RawBlock "zimwiki" "x"] [Plain["z"]]] } => "* x\n* z\n";
        ast! { BlockQuote[RawBlock "zimwiki" "x"] } => "> x\n";
        ast! { Para["a"] RawBlock "zimwiki" "x\n" Para["b"] } => "a\n\nx\n\nb\n";
        ast! { RawBlock "zimwiki" "x\n" Para["b"] } => "x\n\nb\n";
        ast! { Para["a"] RawBlock "zimwiki" "x\n" } => "a\n\nx\n";
        ast! { Div[RawBlock "zimwiki" "x\n"] } => "x\n\n";
        ast! { BulletList[[RawBlock "zimwiki" "x\n"] [Plain["z"]]] } => "* x\n\n* z\n";
        ast! { BlockQuote[RawBlock "zimwiki" "x\n"] } => "> x\n";
        ast! { Para["a"] RawBlock "zimwiki" "x\n\n" Para["b"] } => "a\n\nx\n\n\nb\n";
        ast! { RawBlock "zimwiki" "x\n\n" Para["b"] } => "x\n\n\nb\n";
        ast! { Para["a"] RawBlock "zimwiki" "x\n\n" } => "a\n\nx\n\n";
        ast! { Div[RawBlock "zimwiki" "x\n\n"] } => "x\n\n\n";
        ast! { BulletList[[RawBlock "zimwiki" "x\n\n"] [Plain["z"]]] } => "* x\n\n\n* z\n";
        ast! { BlockQuote[RawBlock "zimwiki" "x\n\n"] } => "> x\n> \n";
        ast! { Para["a"] RawBlock "zimwiki" "\nx" Para["b"] } => "a\n\n\nx\nb\n";
        ast! { RawBlock "zimwiki" "\nx" Para["b"] } => "\nx\nb\n";
        ast! { Para["a"] RawBlock "zimwiki" "\nx" } => "a\n\n\nx\n";
        ast! { Div[RawBlock "zimwiki" "\nx"] } => "\nx\n";
        ast! { BulletList[[RawBlock "zimwiki" "\nx"] [Plain["z"]]] } => "* \nx\n* z\n";
        ast! { BlockQuote[RawBlock "zimwiki" "\nx"] } => "> \n> x\n";
    }
    assert_rows! { write("xwiki")?:
        ast! { Para["a"] RawBlock "xwiki" "" Para["b"] } => "a\n\n\nb\n";
        ast! { RawBlock "xwiki" "" Para["b"] } => "\nb\n";
        ast! { Para["a"] RawBlock "xwiki" "" } => "a\n\n";
        ast! { Div[RawBlock "xwiki" ""] } => "\n";
        ast! { BulletList[[RawBlock "xwiki" ""] [Plain["z"]]] } => "*. \n*. z\n";
        ast! { BlockQuote[RawBlock "xwiki" ""] } => ">\n";
        ast! { Para["a"] RawBlock "xwiki" "\n" Para["b"] } => "a\n\n\n\nb\n";
        ast! { RawBlock "xwiki" "\n" Para["b"] } => "\n\nb\n";
        ast! { Para["a"] RawBlock "xwiki" "\n" } => "a\n\n\n";
        ast! { Div[RawBlock "xwiki" "\n"] } => "\n";
        ast! { BulletList[[RawBlock "xwiki" "\n"] [Plain["z"]]] } => "*. \n*. z\n";
        ast! { BlockQuote[RawBlock "xwiki" "\n"] } => ">\n>\n";
        ast! { Para["a"] RawBlock "xwiki" "\n\n" Para["b"] } => "a\n\n\n\n\nb\n";
        ast! { RawBlock "xwiki" "\n\n" Para["b"] } => "\n\n\nb\n";
        ast! { Para["a"] RawBlock "xwiki" "\n\n" } => "a\n\n\n\n";
        ast! { Div[RawBlock "xwiki" "\n\n"] } => "\n\n";
        ast! { BulletList[[RawBlock "xwiki" "\n\n"] [Plain["z"]]] } => "*. \n*. z\n";
        ast! { BlockQuote[RawBlock "xwiki" "\n\n"] } => ">\n>\n>\n";
        ast! { Para["a"] RawBlock "xwiki" "x" Para["b"] } => "a\n\nx\nb\n";
        ast! { RawBlock "xwiki" "x" Para["b"] } => "x\nb\n";
        ast! { Para["a"] RawBlock "xwiki" "x" } => "a\n\nx\n";
        ast! { Div[RawBlock "xwiki" "x"] } => "x\n";
        ast! { BulletList[[RawBlock "xwiki" "x"] [Plain["z"]]] } => "*. x\n*. z\n";
        ast! { BlockQuote[RawBlock "xwiki" "x"] } => ">x\n";
        ast! { Para["a"] RawBlock "xwiki" "x\n" Para["b"] } => "a\n\nx\n\nb\n";
        ast! { RawBlock "xwiki" "x\n" Para["b"] } => "x\n\nb\n";
        ast! { Para["a"] RawBlock "xwiki" "x\n" } => "a\n\nx\n";
        ast! { Div[RawBlock "xwiki" "x\n"] } => "x\n";
        ast! { BulletList[[RawBlock "xwiki" "x\n"] [Plain["z"]]] } => "*. x\n*. z\n";
        ast! { BlockQuote[RawBlock "xwiki" "x\n"] } => ">x\n>\n";
        ast! { Para["a"] RawBlock "xwiki" "x\n\n" Para["b"] } => "a\n\nx\n\n\nb\n";
        ast! { RawBlock "xwiki" "x\n\n" Para["b"] } => "x\n\n\nb\n";
        ast! { Para["a"] RawBlock "xwiki" "x\n\n" } => "a\n\nx\n\n";
        ast! { Div[RawBlock "xwiki" "x\n\n"] } => "x\n\n";
        ast! { BulletList[[RawBlock "xwiki" "x\n\n"] [Plain["z"]]] } => "*. x\n*. z\n";
        ast! { BlockQuote[RawBlock "xwiki" "x\n\n"] } => ">x\n>\n>\n";
        ast! { Para["a"] RawBlock "xwiki" "\nx" Para["b"] } => "a\n\n\nx\nb\n";
        ast! { RawBlock "xwiki" "\nx" Para["b"] } => "\nx\nb\n";
        ast! { Para["a"] RawBlock "xwiki" "\nx" } => "a\n\n\nx\n";
        ast! { Div[RawBlock "xwiki" "\nx"] } => "\nx\n";
        ast! { BulletList[[RawBlock "xwiki" "\nx"] [Plain["z"]]] } => "*. x\n*. z\n";
        ast! { BlockQuote[RawBlock "xwiki" "\nx"] } => ">\n>x\n";
        ast! { RawBlock "xwiki" "" } => "\n";
        ast! { RawBlock "xwiki" "" RawBlock "xwiki" "" } => "\n";
        ast! { Para["a"] RawBlock "xwiki" "" RawBlock "xwiki" "x" } => "a\n\n\nx\n";
        ast! { Div[Para["a"]] RawBlock "xwiki" "" } => "a\n\n";
    }
    assert_rows! { write("jira")?:
        ast! { Para["a"] RawBlock "jira" "" Para["b"] } => "a\n\n\n\nb\n";
        ast! { RawBlock "jira" "" Para["b"] } => "\n\nb\n";
        ast! { Para["a"] RawBlock "jira" "" } => "a\n\n\n";
        ast! { Div[RawBlock "jira" ""] } => "\n";
        ast! { BulletList[[RawBlock "jira" ""] [Plain["z"]]] } => "* \n* z\n";
        ast! { BlockQuote[RawBlock "jira" ""] } => "bq. \n";
        ast! { Para["a"] RawBlock "jira" "\n" Para["b"] } => "a\n\n\n\n\nb\n";
        ast! { RawBlock "jira" "\n" Para["b"] } => "\n\n\nb\n";
        ast! { Para["a"] RawBlock "jira" "\n" } => "a\n\n\n\n";
        ast! { Div[RawBlock "jira" "\n"] } => "\n\n";
        ast! { BulletList[[RawBlock "jira" "\n"] [Plain["z"]]] } => "* \n\n* z\n";
        ast! { BlockQuote[RawBlock "jira" "\n"] } => "bq. \n";
        ast! { Para["a"] RawBlock "jira" "\n\n" Para["b"] } => "a\n\n\n\n\n\nb\n";
        ast! { RawBlock "jira" "\n\n" Para["b"] } => "\n\n\n\nb\n";
        ast! { Para["a"] RawBlock "jira" "\n\n" } => "a\n\n\n\n\n";
        ast! { Div[RawBlock "jira" "\n\n"] } => "\n\n\n";
        ast! { BulletList[[RawBlock "jira" "\n\n"] [Plain["z"]]] } => "* \n\n\n* z\n";
        ast! { BlockQuote[RawBlock "jira" "\n\n"] } => "bq. \n\n";
        ast! { Para["a"] RawBlock "jira" "x" Para["b"] } => "a\n\nx\n\nb\n";
        ast! { RawBlock "jira" "x" Para["b"] } => "x\n\nb\n";
        ast! { Para["a"] RawBlock "jira" "x" } => "a\n\nx\n";
        ast! { Div[RawBlock "jira" "x"] } => "x\n";
        ast! { BulletList[[RawBlock "jira" "x"] [Plain["z"]]] } => "* x\n* z\n";
        ast! { BlockQuote[RawBlock "jira" "x"] } => "bq. x\n";
        ast! { Para["a"] RawBlock "jira" "x\n" Para["b"] } => "a\n\nx\n\n\nb\n";
        ast! { RawBlock "jira" "x\n" Para["b"] } => "x\n\n\nb\n";
        ast! { Para["a"] RawBlock "jira" "x\n" } => "a\n\nx\n\n";
        ast! { Div[RawBlock "jira" "x\n"] } => "x\n\n";
        ast! { BulletList[[RawBlock "jira" "x\n"] [Plain["z"]]] } => "* x\n\n* z\n";
        ast! { BlockQuote[RawBlock "jira" "x\n"] } => "bq. x\n";
        ast! { Para["a"] RawBlock "jira" "x\n\n" Para["b"] } => "a\n\nx\n\n\n\nb\n";
        ast! { RawBlock "jira" "x\n\n" Para["b"] } => "x\n\n\n\nb\n";
        ast! { Para["a"] RawBlock "jira" "x\n\n" } => "a\n\nx\n\n\n";
        ast! { Div[RawBlock "jira" "x\n\n"] } => "x\n\n\n";
        ast! { BulletList[[RawBlock "jira" "x\n\n"] [Plain["z"]]] } => "* x\n\n\n* z\n";
        ast! { BlockQuote[RawBlock "jira" "x\n\n"] } => "bq. x\n\n";
        ast! { Para["a"] RawBlock "jira" "\nx" Para["b"] } => "a\n\n\nx\n\nb\n";
        ast! { RawBlock "jira" "\nx" Para["b"] } => "\nx\n\nb\n";
        ast! { Para["a"] RawBlock "jira" "\nx" } => "a\n\n\nx\n";
        ast! { Div[RawBlock "jira" "\nx"] } => "\nx\n";
        ast! { BulletList[[RawBlock "jira" "\nx"] [Plain["z"]]] } => "* \nx\n* z\n";
        ast! { BlockQuote[RawBlock "jira" "\nx"] } => "bq. \nx\n";
        ast! { BlockQuote[RawBlock "jira" "\n\n"] } => "bq. \n\n";
        ast! { BlockQuote[RawBlock "jira" "x\n\n"] Para["b"] } => "bq. x\n\n\nb\n";
        ast! { BlockQuote[RawBlock "jira" "x"] Para["b"] } => "bq. x\nb\n";
        ast! { BlockQuote[RawBlock "jira" "x\n"] Para["b"] } => "bq. x\n\nb\n";
        ast! { BlockQuote[Para["a"] RawBlock "jira" "x\n"] } => "{quote}\na\n\nx\n\n{quote}\n";
        ast! { RawBlock "jira" "x\n\n" } => "x\n\n\n";
    }
    Ok(())
}
