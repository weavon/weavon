//! Checks how the Haddock writer writes the label of a link, as Pandoc does.

use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: &str) -> TestResult<String> {
    let json = format!(r#"{{"pandoc-api-version":[1,23,1,2],"meta":{{}},"blocks":{blocks}}}"#);
    let doc = weavon_ast::json::from_json(&json)?;
    let writer = weavon_light::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

#[test]
fn haddock_writer_writes_link_labels_as_plain_text_like_pandoc() -> TestResult {
    assert_rows! { write("haddock")?:
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"a"}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Strong","c":[{"t":"Str","c":"a"}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Code","c":[["",[],[]],"a"]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Code","c":[["",[],[]],"a/b*'"]}],["http://x",""]]}]}]"#
            => "<http://x a\\/b*\\'>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a/b*'\"<>@"}],["http://x",""]]}]}]"#
            => "<http://x a\\/b*\\'\\\"\\<>\\@>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"a/b"}]}],["http://x",""]]}]}]"#
            => "<http://x a\\/b>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Str","c":"b"}],["http://x",""]]}]}]"#
            => "<http://x a b>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"},{"t":"SoftBreak"},{"t":"Str","c":"b"}],["http://x",""]]}]}]"#
            => "<http://x a b>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"},{"t":"LineBreak"},{"t":"Str","c":"b"}],["http://x",""]]}]}]"#
            => "<http://x a b>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Quoted","c":[{"t":"DoubleQuote"},[{"t":"Str","c":"a"}]]}],["http://x",""]]}]}]"#
            => "<http://x “a”>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Quoted","c":[{"t":"SingleQuote"},[{"t":"Str","c":"a"}]]}],["http://x",""]]}]}]"#
            => "<http://x ‘a’>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Math","c":[{"t":"InlineMath"},"x^2"]}],["http://x",""]]}]}]"#
            => "<http://x x^2>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Strikeout","c":[{"t":"Str","c":"a"}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"SmallCaps","c":[{"t":"Str","c":"a"}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Superscript","c":[{"t":"Str","c":"a"}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Subscript","c":[{"t":"Str","c":"a"}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Underline","c":[{"t":"Str","c":"a"}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Span","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"a"}]}]]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Image","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"alt"}]}],["i.png",""]]}],["http://x",""]]}]}]"#
            => "<http://x alt>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"RawInline","c":["haddock","/r/"]}],["http://x",""]]}]}]"#
            => "<http://x >\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"RawInline","c":["html","<b>"]}],["http://x",""]]}]}]"#
            => "<http://x >\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"n"}]}]}],["http://x",""]]}]}]"#
            => "<http://x a>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Cite","c":[[],[{"t":"Str","c":"c"}]]}],["http://x",""]]}]}]"#
            => "<http://x c>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Link","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"in"}]}],["http://y",""]]}],["http://x",""]]}]}]"#
            => "<http://x in>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"http://x"}]}],["http://x",""]]}]}]"#
            => "<http://x http:\\/\\/x>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Emph","c":[{"t":"Str","c":"a@b"}]}],["mailto:a@b",""]]}]}]"#
            => "<mailto:a@b a\\@b>\n";
        r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[],["http://x",""]]}]}]"#
            => "<http://x >\n";
    }
    Ok(())
}
