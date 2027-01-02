//! Checks how the Muse writer writes emphasis right after underlined text.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

#[test]
fn muse_writer_writes_emphasis_tags_after_underline_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para[Underline["a"] Emph["b"]] } => "_a_<em>b</em>\n";
        ast! { Para[Underline["a"] Strong["b"]] } => "_a_<strong>b</strong>\n";
        ast! { Para[Underline["a"] SmallCaps["b"]] } => "_a_<em>b</em>\n";
        ast! { Para[Underline[Emph["a"]] Emph["b"]] } => "_*a*_<em>b</em>\n";
        ast! { Para["x" Underline["a"] Emph["b"]] } => "x_a_<em>b</em>\n";
        ast! { Para[Underline["a"] "" Emph["b"]] } => "_a_<em>b</em>\n";
        ast! { Para[Underline[] Emph["b"]] } => "__*b*\n";
        ast! { Para[Underline["a"] _ Emph["b"]] } => "_a_ *b*\n";
        ast! { Para[Emph["a"] Underline["b"]] } => "*a*_b_\n";
        ast! { Para[Strikeout["a"] Emph["b"]] } => "<del>a</del>*b*\n";
    }
    Ok(())
}

#[test]
fn muse_writer_writes_emphasis_tags_after_underline_that_ends_a_word_like_pandoc() -> TestResult {
    let s = |text: &str| Inline::Str(text.into());
    let u = |xs: Vec<Inline>| Inline::Underline(xs);
    let em = |xs: Vec<Inline>| Inline::Emph(xs);
    let strong = |xs: Vec<Inline>| Inline::Strong(xs);
    for (mut xs, expected) in rows! {
        ast! { Underline["é"] } => "_é_<em>b</em>\n";
        ast! { Underline["1"] } => "_1_<em>b</em>\n";
        ast! { Underline["! a"] } => "_! a_<em>b</em>\n";
        ast! { Underline["a" ""] } => "_a_<em>b</em>\n";
        ast! { Underline[Strong["a"]] } => "_**a**_<em>b</em>\n";
        ast! { Underline[Emph["!"]] } => "_*!*_<em>b</em>\n";
        ast! { Underline[Underline["a"]] } => "__a__<em>b</em>\n";
        ast! { Underline[Underline[Emph["a"]]] } => "__*a*__<em>b</em>\n";
        ast! { Underline[_] } => "_ _*b*\n";
        ast! { Underline["a" _] } => "_a _*b*\n";
        ast! { Underline["a" SoftBreak] } => "_a _*b*\n";
        ast! { Underline["!"] } => "_!_*b*\n";
        ast! { Underline["a!"] } => "_a!_*b*\n";
        ast! { Underline["a*"] } => "_<verbatim>a*</verbatim>_*b*\n";
        ast! { Underline[""] } => "__*b*\n";
        ast! { Underline[Code "c"] } => "_=c=_*b*\n";
        ast! { Underline[Strikeout["a"]] } => "_<del>a</del>_*b*\n";
        ast! { Underline[Emph["x" _]] } => "_<em>x </em>_*b*\n";
        ast! { Underline["a" Strong["c"]] } => "_a<strong>c</strong>_*b*\n";
        ast! { Underline[Emph["a"] _] } => "_*a* _*b*\n";
        ast! { Underline[Underline["!"]] } => "__!__*b*\n";
        ast! { Underline[Underline[]] } => "____*b*\n";
        ast! { Underline["a"] Underline["!"] } => "_a__!_*b*\n";
    } {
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
