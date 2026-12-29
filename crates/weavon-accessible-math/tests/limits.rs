#![allow(
    clippy::unwrap_used,
    reason = "Invalid fixture data must stop the test"
)]
//! Large, deep and broken sources. Each one must give a result or an error.

mod common;

use weavon_accessible_math::equiv::ScoreTree;
use weavon_accessible_math::lower;
use weavon_accessible_math::mathml::{Display, MathNode};
use weavon_accessible_math::speech::EnglishSpeech;
use weavon_accessible_math::{MAX_DEPTH, Problem, SourceError};

const SMALL_STACK: usize = 1024 * 1024;

fn with_small_stack(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(SMALL_STACK);
    thread.spawn(test).unwrap().join().unwrap();
}

fn use_all(formula: &Result<MathNode, SourceError>) {
    if let Ok(formula) = formula {
        let source = formula.canonical().to_mathml();
        let words = EnglishSpeech.words(formula);
        assert!(!source.is_empty() && words.len() <= 200 * source.len());
        let _ = ScoreTree::parse(&source).map(|tree| tree.token_f1(&tree));
    }
}

fn latex(source: &str) -> Result<MathNode, SourceError> {
    lower::latex(source, Display::Inline)
}

fn nested(open: &str, close: &str, count: usize) -> String {
    format!("{}x{}", open.repeat(count), close.repeat(count))
}

const LATEX: [(&str, &str); 18] = [
    ("{", "}"),
    (r"\sqrt{", "}"),
    (r"\sqrt", ""),
    (r"\frac{1}{", "}"),
    ("x^{", "}"),
    (r"\hat", ""),
    (r"\mathbf{", "}"),
    (r"\text{$", "$}"),
    (r"\left(", r"\right)"),
    (r"\begin{matrix}", r"\end{matrix}"),
    (r"\begin{pmatrix}a&", r"\end{pmatrix}"),
    (r"a\over ", ""),
    (r"\not", ""),
    ("(", ")^2"),
    ("|", "|^2"),
    ("|(", ")|"),
    ("[", "]'"),
    (r"\operatorname{", "}"),
];

const MATHML: [(&str, &str); 12] = [
    ("<mrow>", "</mrow>"),
    ("<mfrac><mi>a</mi>", "</mfrac>"),
    ("<mover>", "<mo>→</mo></mover>"),
    ("<msubsup><mi>a</mi><mi>b</mi>", "</msubsup>"),
    ("<mtable>", "</mtable>"),
    ("<msqrt intent='root'>", "</msqrt>"),
    ("<msqrt>", "</msqrt>"),
    ("<msup><mi>a</mi>", "</msup>"),
    ("<mfenced>", "</mfenced>"),
    ("<mtable><mtr><mtd>", "</mtd></mtr></mtable>"),
    ("<mrow intent=\"a\">", "</mrow>"),
    ("<mo>(</mo>", "<msup><mo>)</mo><mn>2</mn></msup>"),
];

const OMML: [(&str, &str); 3] = [
    ("<d><e>", "</e></d>"),
    ("<f><num/><den>", "</den></f>"),
    ("<sSup><e>", "</e><sup/></sSup>"),
];

#[test]
fn a_deep_source_does_not_exhaust_the_stack() {
    with_small_stack(|| {
        for count in [
            MAX_DEPTH / 8,
            MAX_DEPTH / 2,
            MAX_DEPTH - 2,
            MAX_DEPTH,
            2_000,
        ] {
            for (open, close) in LATEX {
                use_all(&latex(&nested(open, close, count)));
            }
            for (open, close) in MATHML {
                let formula = nested(open, close, count).replace('x', "<mi>x</mi>");
                use_all(&MathNode::parse(&format!("<math>{formula}</math>")));
            }
            for (open, close) in OMML {
                let formula = nested(open, close, count).replace('x', "<r><t>x</t></r>");
                use_all(&lower::omml(&format!("<oMath>{formula}</oMath>")));
            }
        }
    });
}

#[test]
fn the_depth_limit_is_an_error_and_not_a_wrong_formula() {
    let depth = |count| latex(&nested(r"\sqrt{", "}", count));
    let math_and_identifier = 2;
    let deepest = MAX_DEPTH - math_and_identifier;
    assert!(depth(deepest).is_ok());
    assert_eq!(depth(deepest + 1).unwrap_err().problem, Problem::TooDeep);
    assert_eq!(depth(10 * MAX_DEPTH).unwrap_err().problem, Problem::TooDeep);
}

#[test]
fn the_reader_accepts_each_converted_formula() {
    with_small_stack(|| {
        for count in 1..=MAX_DEPTH {
            for (open, close) in LATEX {
                if let Ok(formula) = latex(&nested(open, close, count)) {
                    let read = MathNode::parse(&formula.to_mathml());
                    assert_eq!(read.as_ref(), Ok(&formula), "{open} {count}");
                }
            }
        }
    });
}

#[test]
fn a_long_source_gives_a_result() {
    with_small_stack(|| {
        for part in [
            "x", "'", "x'", ")^2", "(", "|", "|^2", "|(", "&", r"\\", r"\sum_i", "{}", "%",
            r"\dots", "+",
        ] {
            let formula = latex(&part.repeat(8_000));
            assert!(formula.is_ok(), "{part}");
            use_all(&formula);
        }
    });
}

#[test]
fn a_broken_source_is_an_error_or_a_formula() {
    let sources = [
        r"\sum_{i=1}^{n} \frac{\alpha_i'}{\sqrt[3]{x^2}} \text{ if $x$ \& y}",
        r"\left\{\begin{array}{cc}a&b\\\hline c&d\end{array}\right.",
        "<math display=\"block\"><mfrac linethickness='0'><mi>&alpha;</mi><mn>&#x32;</mn></mfrac></math>",
        "<m:oMath><m:nary><m:naryPr><m:chr m:val=\"∑\"/></m:naryPr><m:sub><m:r><m:t>i</m:t></m:r>\
         </m:sub><m:sup/><m:e><m:r><m:t>é1.5</m:t></m:r></m:e></m:nary></m:oMath>",
    ];
    let read_all = |source: &str| {
        use_all(&latex(source));
        use_all(&MathNode::parse(source));
        use_all(&lower::omml(source));
    };
    for source in sources {
        for (index, ch) in source.char_indices() {
            let (start, end) = source.split_at(index);
            read_all(start);
            read_all(end);
            read_all(&format!("{start}{}", &end[ch.len_utf8()..]));
            read_all(&format!("{start}{ch}{end}"));
        }
    }
}
