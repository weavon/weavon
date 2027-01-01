//! Checks how the Muse writer writes small caps, which Muse has no markup
//! for and so writes as emphasis.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

#[test]
fn muse_writer_writes_small_caps_as_emphasis_like_pandoc() -> TestResult {
    let s = |text: &str| Inline::Str(text.into());
    let sc = |xs: Vec<Inline>| Inline::SmallCaps(xs);
    let em = |xs: Vec<Inline>| Inline::Emph(xs);
    let para = |xs: Vec<Inline>| Block::Para(xs);
    let cases = [
        (para(vec![sc(vec![s("a")])]), "*a*\n"),
        (
            para(vec![sc(vec![s("a"), Inline::Space, s("b")])]),
            "*a b*\n",
        ),
        (para(vec![sc(vec![])]), "<em></em>\n"),
        (
            para(vec![s("x"), sc(vec![s("a")]), s("y")]),
            "x<em>a</em>y\n",
        ),
        (para(vec![sc(vec![s(" a")])]), "<em> a</em>\n"),
        (para(vec![em(vec![sc(vec![s("a")])])]), "**a**\n"),
        (para(vec![sc(vec![em(vec![s("a")])])]), "**a**\n"),
        (para(vec![sc(vec![sc(vec![s("a")])])]), "**a**\n"),
        (
            para(vec![Inline::Strong(vec![sc(vec![s("a")])])]),
            "***a***\n",
        ),
        (para(vec![em(vec![s("a")]), sc(vec![s("b")])]), "*ab*\n"),
        (para(vec![sc(vec![s("a")]), em(vec![s("b")])]), "*ab*\n"),
        (para(vec![sc(vec![s("a")]), sc(vec![s("b")])]), "*ab*\n"),
        (
            para(vec![sc(vec![s("a*b")])]),
            "*<verbatim>a*b</verbatim>*\n",
        ),
        (
            Block::header(1, Attr::default(), vec![sc(vec![s("a")])]),
            "* *a*\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write("muse", vec![block])?, expected);
    }
    Ok(())
}
