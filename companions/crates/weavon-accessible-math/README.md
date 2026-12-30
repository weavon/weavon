# weavon-accessible-math

Turns the math of a document into MathML and into words that a screen reader can speak.

- Reads LaTeX math, Word math (OMML) and MathML.
- Writes canonical Presentation MathML, so that you can compare formulas from different formats.
- Speaks a formula in English, and writes the words as an HTML `aria-label` or as a PDF text string.
- Scores a recognized formula against the correct one.

It has no dependencies and no `unsafe` code.

## Use

```rust
use weavon_accessible_math::alt::AltText;
use weavon_accessible_math::lower;
use weavon_accessible_math::mathml::Display;
use weavon_accessible_math::speech::EnglishSpeech;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let formula = lower::latex(r"\frac{a}{b}+x^2", Display::Block)?;
    let alt = AltText::new(&EnglishSpeech, &formula)?;

    // HTML: <math … aria-label="a over b plus x squared">…</math>
    let html = alt.label(&formula);
    assert!(html.contains(r#"aria-label="a over b plus x squared""#));

    // PDF: the value of /Alt or /ActualText
    assert_eq!(alt.pdf_string(), "(a over b plus x squared)");
    Ok(())
}
```

| Source | Function |
| --- | --- |
| LaTeX, and the TeX math of Markdown | `lower::latex` |
| Word, `m:oMath` or `m:oMathPara` | `lower::omml` |
| HTML, or a tool that writes MathML | `MathNode::parse`, then `canonical` |

A construct that the conversion does not know is an error with its position in the source. It is never dropped, because a listener cannot tell that a part is missing. Expand the macros of the document and replace `\ref` before the conversion.

## Navigate a formula

Use `MathNode::children()` to visit the arguments in MathML order. For a fraction, the first child is the numerator. The second child is the denominator. An empty argument keeps its position. Use `.next_back()` to visit the children in reverse order.

The readers accept up to 100 levels of nesting. This limit includes the rows and cells that the MathML reader adds to a table.

## Connect MathCAT

[MathCAT](https://github.com/daisy/MathCAT) speaks more languages and writes braille. It connects through the trait `MathSpeechEngine`:

```rust,ignore
struct MathCat;

impl MathSpeechEngine for MathCat {
    fn language(&self) -> &str {
        "en"
    }

    fn speak(&self, formula: &MathNode) -> Result<String, SpeechError> {
        libmathcat::set_mathml(formula.to_mathml()).map_err(failed)?;
        libmathcat::get_spoken_text().map_err(failed)
    }

    fn braille(&self, formula: &MathNode) -> Result<Option<String>, SpeechError> {
        libmathcat::set_mathml(formula.to_mathml()).map_err(failed)?;
        libmathcat::get_braille("").map(Some).map_err(failed)
    }
}

fn failed(error: impl std::fmt::Display) -> SpeechError {
    SpeechError(error.to_string())
}
```

With `mathcat` 0.7.8:

- Call `libmathcat::set_rules_dir` before all other functions. Its argument is the folder of the rules, or `"Rules"` with the feature `include-zip`, which puts the rules in the binary.
- Then set `Language`, `SpeechStyle` (`ClearSpeak` or `SimpleSpeak`), `BrailleCode` (`Nemeth` or `UEB`) and `TTS` (`None`) with `set_preference`.
- MathCAT keeps its state for each thread. Set it up on each thread that uses it.

## Score

`equiv::score` compares a prediction with the correct formula and gives an exact verdict and a token F1. `equiv::CONTROLS` has 14 planted errors and 6 variants of the same formula. Run them before you trust the numbers of a scorer.

```sh
cargo run --example score < pairs.tsv
echo 'x^2' | cargo run --example describe latex
```

## Data

`src/nfc/unicode18.txt` and `src/symbols/names.txt` use the Unicode Character Database 18.0.0. The reference scorer supplies `tests/data/score_golden.tsv`.

## License

MIT or Apache-2.0, at your option. [NOTICE.md](NOTICE.md) has the license of the Unicode data.
