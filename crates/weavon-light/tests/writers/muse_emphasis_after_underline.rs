//! Checks how the Muse writer writes emphasis right after underlined text.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

#[test]
fn muse_writer_writes_emphasis_tags_after_underline_like_pandoc() -> TestResult {
    let s = |text: &str| Inline::Str(text.into());
    let u = |xs: Vec<Inline>| Inline::Underline(xs);
    let em = |xs: Vec<Inline>| Inline::Emph(xs);
    let cases = [
        (vec![u(vec![s("a")]), em(vec![s("b")])], "_a_<em>b</em>\n"),
        (
            vec![u(vec![s("a")]), Inline::Strong(vec![s("b")])],
            "_a_<strong>b</strong>\n",
        ),
        (
            vec![u(vec![s("a")]), Inline::SmallCaps(vec![s("b")])],
            "_a_<em>b</em>\n",
        ),
        (
            vec![u(vec![em(vec![s("a")])]), em(vec![s("b")])],
            "_*a*_<em>b</em>\n",
        ),
        (
            vec![s("x"), u(vec![s("a")]), em(vec![s("b")])],
            "x_a_<em>b</em>\n",
        ),
        (
            vec![u(vec![s("a")]), s(""), em(vec![s("b")])],
            "_a_<em>b</em>\n",
        ),
        (vec![u(vec![]), em(vec![s("b")])], "__*b*\n"),
        (
            vec![u(vec![s("a")]), Inline::Space, em(vec![s("b")])],
            "_a_ *b*\n",
        ),
        (vec![em(vec![s("a")]), u(vec![s("b")])], "*a*_b_\n"),
        (
            vec![Inline::Strikeout(vec![s("a")]), em(vec![s("b")])],
            "<del>a</del>*b*\n",
        ),
    ];
    for (xs, expected) in cases {
        assert_eq!(write("muse", vec![Block::Para(xs)])?, expected);
    }
    Ok(())
}

#[test]
fn muse_writer_writes_emphasis_tags_after_underline_that_ends_a_word_like_pandoc() -> TestResult {
    let s = |text: &str| Inline::Str(text.into());
    let u = |xs: Vec<Inline>| Inline::Underline(xs);
    let em = |xs: Vec<Inline>| Inline::Emph(xs);
    let strong = |xs: Vec<Inline>| Inline::Strong(xs);
    let code = |text: &str| Inline::Code(Box::new((Attr::default(), text.into())));
    let cases = [
        (vec![u(vec![s("é")])], "_é_<em>b</em>\n"),
        (vec![u(vec![s("1")])], "_1_<em>b</em>\n"),
        (vec![u(vec![s("! a")])], "_! a_<em>b</em>\n"),
        (vec![u(vec![s("a"), s("")])], "_a_<em>b</em>\n"),
        (vec![u(vec![strong(vec![s("a")])])], "_**a**_<em>b</em>\n"),
        (vec![u(vec![em(vec![s("!")])])], "_*!*_<em>b</em>\n"),
        (vec![u(vec![u(vec![s("a")])])], "__a__<em>b</em>\n"),
        (
            vec![u(vec![u(vec![em(vec![s("a")])])])],
            "__*a*__<em>b</em>\n",
        ),
        (vec![u(vec![Inline::Space])], "_ _*b*\n"),
        (vec![u(vec![s("a"), Inline::Space])], "_a _*b*\n"),
        (vec![u(vec![s("a"), Inline::SoftBreak])], "_a _*b*\n"),
        (vec![u(vec![s("!")])], "_!_*b*\n"),
        (vec![u(vec![s("a!")])], "_a!_*b*\n"),
        (vec![u(vec![s("a*")])], "_<verbatim>a*</verbatim>_*b*\n"),
        (vec![u(vec![s("")])], "__*b*\n"),
        (vec![u(vec![code("c")])], "_=c=_*b*\n"),
        (
            vec![u(vec![Inline::Strikeout(vec![s("a")])])],
            "_<del>a</del>_*b*\n",
        ),
        (
            vec![u(vec![em(vec![s("x"), Inline::Space])])],
            "_<em>x </em>_*b*\n",
        ),
        (
            vec![u(vec![s("a"), strong(vec![s("c")])])],
            "_a<strong>c</strong>_*b*\n",
        ),
        (
            vec![u(vec![em(vec![s("a")]), Inline::Space])],
            "_*a* _*b*\n",
        ),
        (vec![u(vec![u(vec![s("!")])])], "__!__*b*\n"),
        (vec![u(vec![u(vec![])])], "____*b*\n"),
        (vec![u(vec![s("a")]), u(vec![s("!")])], "_a__!_*b*\n"),
    ];
    for (mut xs, expected) in cases {
        xs.push(em(vec![s("b")]));
        assert_eq!(write("muse", vec![Block::Para(xs)])?, expected);
    }
    let after = vec![u(vec![s("!")]), strong(vec![s("b")])];
    assert_eq!(write("muse", vec![Block::Para(after)])?, "_!_**b**\n");
    let inside = vec![strong(vec![u(vec![s("a")]), em(vec![s("b")])])];
    assert_eq!(
        write("muse", vec![Block::Para(inside)])?,
        "**_a_<em>b</em>**\n"
    );
    Ok(())
}
