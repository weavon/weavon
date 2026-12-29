#![allow(
    clippy::unwrap_used,
    reason = "Invalid fixture data must stop the test"
)]
//! From the source of a document to the text that a screen reader gets.

mod common;

use common::{latex, omml, words};
use weavon_accessible_math::alt::AltText;
use weavon_accessible_math::lower;
use weavon_accessible_math::mathml::{Display, MathNode};
use weavon_accessible_math::speech::{EnglishSpeech, MathSpeechEngine, SpeechError};

#[test]
fn each_source_format_gives_the_same_mathml_and_the_same_words() {
    let from_latex = latex(r"x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}");
    let from_word = omml(
        "<m:r><m:t>x=</m:t></m:r><m:f><m:num><m:r><m:t>-b±</m:t></m:r><m:rad><m:radPr>\
         <m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:sSup><m:e><m:r><m:t>b</m:t></m:r></m:e>\
         <m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:r><m:t>-4ac</m:t></m:r></m:e></m:rad>\
         </m:num><m:den><m:r><m:t>2a</m:t></m:r></m:den></m:f>",
    );
    let from_html = MathNode::parse(
        "<math><mi>x</mi><mo>=</mo><mfrac><mrow><mrow><mo>-</mo><mi>b</mi></mrow><mo>&PlusMinus;</mo>\
         <msqrt><msup><mi>b</mi><mn>2</mn></msup><mo>-</mo><mrow><mn>4</mn><mo>&#x2062;</mo>\
         <mi>a</mi><mo>&#x2062;</mo><mi>c</mi></mrow></msqrt></mrow><mrow><mn>2</mn><mi>a</mi></mrow>\
         </mfrac></math>",
    )
    .unwrap()
    .canonical();
    let expected = "<math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>x</mi><mo>=</mo>\
        <mfrac><mrow><mo>−</mo><mi>b</mi><mo>±</mo><msqrt><msup><mi>b</mi><mn>2</mn></msup>\
        <mo>−</mo><mn>4</mn><mi>a</mi><mi>c</mi></msqrt></mrow><mrow><mn>2</mn><mi>a</mi></mrow>\
        </mfrac></math>";
    for formula in [&from_latex, &from_word, &from_html] {
        assert_eq!(formula.to_mathml(), expected);
        assert_eq!(MathNode::parse(expected).unwrap(), *formula);
        assert_eq!(
            words(formula),
            "x equals fraction with numerator negative b plus or minus square root of b squared \
             minus 4 a c end root and denominator 2 a end fraction"
        );
    }
}

fn alt(formula: &MathNode) -> AltText {
    AltText::new(&EnglishSpeech, formula).unwrap()
}

#[test]
fn html_gets_a_label() {
    let formula = lower::latex("x^2", Display::Block).unwrap();
    let alt = alt(&formula);
    assert_eq!(alt.language, "en");
    assert_eq!(alt.aria_label(), "aria-label=\"x squared\"");
    assert_eq!(
        alt.label(&formula),
        "<math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\" \
         aria-label=\"x squared\"><msup><mi>x</mi><mn>2</mn></msup></math>"
    );
}

#[test]
fn a_label_escapes_the_text_of_the_document() {
    let alt = alt(&latex(r#"\text{a "b" <c> \& d}"#));
    assert_eq!(alt.text, "a \"b\" <c> & d");
    assert_eq!(
        alt.aria_label(),
        "aria-label=\"a &quot;b&quot; &lt;c&gt; &amp; d\""
    );
}

#[test]
fn pdf_gets_a_text_string() {
    let string = |source| alt(&latex(source)).pdf_string();
    assert_eq!(string("x^2"), "(x squared)");
    assert_eq!(string(r"\text{a (b) \textbackslash}"), r"(a \(b\) \\)");
    // UTF-16 with a byte order mark, and a surrogate pair.
    assert_eq!(string(r"\text{é}"), "<FEFF00E9>");
    assert_eq!(string(r"\text{😀}"), "<FEFFD83DDE00>");
}

struct Source;

impl MathSpeechEngine for Source {
    fn language(&self) -> &str {
        "de-CH"
    }

    fn speak(&self, formula: &MathNode) -> Result<String, SpeechError> {
        match formula.to_mathml() {
            source if source.contains("msqrt") => Err(SpeechError("no rule for msqrt".into())),
            source => Ok(source.len().to_string()),
        }
    }

    fn braille(&self, _: &MathNode) -> Result<Option<String>, SpeechError> {
        Ok(Some("⠭⠘⠆".into()))
    }
}

#[test]
fn another_engine_can_replace_the_words() {
    let formula = latex("x^2");
    let alt = AltText::new(&Source, &formula).unwrap();
    assert_eq!(alt.text, formula.to_mathml().len().to_string());
    assert_eq!(alt.language, "de-CH");
    assert_eq!(Source.braille(&formula).unwrap().as_deref(), Some("⠭⠘⠆"));
    assert_eq!(EnglishSpeech.braille(&formula), Ok(None));

    let error = AltText::new(&Source, &latex(r"\sqrt{x}")).unwrap_err();
    assert!(error.to_string().contains("no rule for msqrt"), "{error}");
}

#[test]
fn navigation_preserves_empty_slots_and_source_order() {
    let source = "<math><mfrac intent='ratio'><msubsup><mi>x</mi><mrow/><mn>2</mn></msubsup>\
        <mtable><mtr><mtd/><mtd><mi>β</mi></mtd></mtr><mtr/></mtable></mfrac></math>";
    let formula = MathNode::parse(source).unwrap().canonical();
    let fraction = formula.children().next().unwrap();
    let mut slots = fraction.children();
    let numerator = slots.next().unwrap();
    let denominator = slots.next_back().unwrap();
    assert_eq!(slots.next(), None);
    let scripts: Vec<_> = numerator.children().map(MathNode::to_mathml).collect();
    assert_eq!(scripts, ["<mi>x</mi>", "<mrow></mrow>", "<mn>2</mn>"]);
    let rows: Vec<_> = denominator
        .children()
        .map(|row| row.children().count())
        .collect();
    assert_eq!(rows, [2, 0]);
    let written = formula.to_mathml();
    let read = MathNode::parse(&written).unwrap();
    assert_eq!(read, formula);
    assert_eq!(words(&read), words(&formula));
    assert_eq!(EnglishSpeech.braille(&read), Ok(None));
    assert_eq!(Source.braille(&read), Source.braille(&formula));
}
