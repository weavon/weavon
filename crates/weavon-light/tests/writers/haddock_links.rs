//! Checks when the Haddock writer writes a link without its label.

use super::{TestResult, write};

#[test]
fn haddock_writer_drops_the_label_only_of_a_uri_like_pandoc() -> TestResult {
    assert_rows! { write("haddock")?:
        ast! { Para[Link["u"] -> "u"] } => "<u u>\n";
        ast! { Para[Link["#a"] -> "#a"] } => "<#a #a>\n";
        ast! { Para[Link["a.html"] -> "a.html"] } => "<a.html a.html>\n";
        ast! { Para[Link["www.a.b"] -> "www.a.b"] } => "<www.a.b www.a.b>\n";
        ast! { Para[Link["foo:bar"] -> "foo:bar"] } => "<foo:bar foo:bar>\n";
        ast! { Para[Link["mailto:a@b"] -> "mailto:a@b"] } => "<mailto:a@b>\n";
        ast! { Para[Link["a@b"] -> "mailto:a@b"] } => "<mailto:a@b a\\@b>\n";
        ast! { Para[Link["http://a.b"] -> "http://a.b"] } => "<http://a.b>\n";
        ast! { Para[Link["urn:a"] -> "urn:a"] } => "<urn:a>\n";
        ast! { Para[Link["a"] -> "http://a.b"] } => "<http://a.b a>\n";
        ast! { Para[Link["mailto:a b"] -> "mailto:a b"] } => "<mailto:a b mailto:a b>\n";
        ast! { Para[Link["mailto:a b"] -> "mailto:a%20b"] } => "<mailto:a%20b>\n";
        ast! { Para[Link["http://a b"] -> "http://a%20b"] } => "<http://a%20b>\n";
        ast! { Para[Link["http://a.b/%zz"] -> "http://a.b/%zz"] }
            => "<http://a.b/%zz http:\\/\\/a.b\\/%zz>\n";
        ast! { Para[Link["http://a.b/#a#b"] -> "http://a.b/#a#b"] }
            => "<http://a.b/#a#b http:\\/\\/a.b\\/#a#b>\n";
        ast! { Para[Link["http:" "//a.b"] -> "http://a.b"] } => "<http://a.b http:\\/\\/a.b>\n";
        ast! { Para[Link[Span["http://a.b"]] -> "http://a.b"] } => "<http://a.b http:\\/\\/a.b>\n";
    }
    Ok(())
}
