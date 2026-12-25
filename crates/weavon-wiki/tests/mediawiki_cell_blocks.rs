//! Checks block tags inside MediaWiki table cells against <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use weavon_ast::json;
use weavon_core::{Context, Reader, ReaderOptions, Sources};

const PANDOC_CELLS: &[(&str, &str)] = &[
    (
        "{|\n| a <pre>code</pre> c\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",[],[]],"code"]},{"t":"Para","c":[{"t":"Str","c":"c"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| a <blockquote>q</blockquote> c\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"BlockQuote","c":[{"t":"Para","c":[{"t":"Str","c":"q"}]}]},{"t":"Para","c":[{"t":"Str","c":"c"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| a <pre>x</pre> || b\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}],[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",[],[]],"x"]}]],[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Para","c":[{"t":"Str","c":"b"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| <!-- <pre> --> [[x]] <source>s</source> tail\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Para","c":[{"t":"Link","c":[["",["wikilink"],[]],[{"t":"Str","c":"x"}],["x","x"]]}]},{"t":"CodeBlock","c":[["",[],[]],"s"]},{"t":"Para","c":[{"t":"Str","c":"tail"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| a <syntaxhighlight lang=\"c\">s</syntaxhighlight> b\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",["c"],[]],"s"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| [[a|<pre>]] x\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"[[a|"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| [[a|b<pre>c]] x\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"[[a|b"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| [[a|<blockquote>]] b\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"[[a|"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| [http://x <pre>] b\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"["},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"http://x"}],["http://x",""]]}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| {{t|<pre>}} b\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"RawBlock","c":["mediawiki","{{t|<pre>}}"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n|\na <pre>x</pre> b\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",[],[]],"x"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| [[a]] [[b|c]] x\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Link","c":[["",["wikilink"],[]],[{"t":"Str","c":"a"}],["a","a"]]},{"t":"Space"},{"t":"Link","c":[["",["wikilink"],[]],[{"t":"Str","c":"c"}],["b","c"]]},{"t":"Space"},{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
    (
        "{|\n| <pre>code</pre> c\n|}",
        r##"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"CodeBlock","c":[["",[],[]],"code"]},{"t":"Para","c":[{"t":"Str","c":"c"}]}]]]]]]],[["",[],[]],[]]]}]}"##,
    ),
];

#[test]
fn block_tags_in_cells_read_like_pandoc() {
    let Some(Reader::Text(reader)) = weavon_wiki::reader("mediawiki") else {
        panic!("missing wiki reader");
    };
    let wrong: Vec<&str> = PANDOC_CELLS
        .iter()
        .filter(|(input, expected)| {
            let doc = reader
                .read(
                    &Sources::from_text(*input),
                    &ReaderOptions::default(),
                    &mut Context::pure(),
                )
                .unwrap();
            json::to_json(&doc) != json::to_json(&json::from_json(expected).unwrap())
        })
        .map(|(input, _)| *input)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn mediawiki_table_unexpected_token_formats_quotes_like_pandoc() {
    let Some(Reader::Text(reader)) = weavon_wiki::reader("mediawiki") else {
        panic!("missing wiki reader");
    };
    let cases = [
        ("{|\n| a=b \"x\n|}\n", "unexpected '\"'"),
        ("{|\n| a=b 'x\n|}\n", "unexpected '\\''"),
        ("{|\n| a=b \\x\n|}\n", "unexpected '\\\\'"),
        ("{|\n| a=b \n|}\n", "unexpected '\\n'"),
        ("{|\n| a=b ax\n|}\n", "unexpected 'a'"),
        ("{|\n| a=b éx\n|}\n", "unexpected 'é'"),
    ];
    for (input, expected) in cases {
        let error = reader
            .read(
                &Sources::from_text(input),
                &ReaderOptions::default(),
                &mut Context::pure(),
            )
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(expected),
            "input {input:?}: expected {expected:?} in {error:?}"
        );
    }
}
