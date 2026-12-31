//! The MathML reader and writer, and the canonical form.

mod common;

use common::{content, latex, mathml};
use weavon_accessible_math::Problem;
use weavon_accessible_math::mathml::{Display, MathNode};

#[test]
fn sources_of_the_same_formula_have_the_same_canonical_form() {
    let sum = "<munderover><mo>∑</mo><mi>i</mi><mi>n</mi></munderover>";
    let cases: &[(&str, &[&str])] = &[
        (
            "<mi>a</mi><mo>−</mo><mn>1</mn>",
            &[
                "<mrow><mrow><mi>a</mi></mrow><mo>-</mo><mrow><mn>1</mn></mrow></mrow>",
                "<mstyle displaystyle=\"true\"><mi>a</mi><mo>&minus;</mo><mn>1</mn></mstyle>",
                "<mi>𝑎</mi><mspace width=\"1em\"/><mo>\u{2013}</mo><mn> 1 </mn>",
                "<mi>a</mi><mo>&InvisibleTimes;</mo><mo>-</mo><mpadded><mn>1</mn></mpadded>",
                "<semantics><mrow><mi>a</mi><mo>-</mo><mn>1</mn></mrow>\
                 <annotation>a-1</annotation></semantics>",
            ],
        ),
        (
            sum,
            &[
                "<msubsup><mo>∑</mo><mi>i</mi><mi>n</mi></msubsup>",
                "<msup><munder><mo>&#x2211;</mo><mi>i</mi></munder><mi>n</mi></msup>",
            ],
        ),
        (
            "<msubsup><mo>∫</mo><mn>0</mn><mn>1</mn></msubsup>",
            &["<munderover><mo>∫</mo><mn>0</mn><mn>1</mn></munderover>"],
        ),
        (
            "<msup><mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow><mn>2</mn></msup>",
            &[
                "<mo>(</mo><mi>x</mi><msup><mo>)</mo><mn>2</mn></msup>",
                "<msup><mfenced><mi>x</mi></mfenced><mn>2</mn></msup>",
            ],
        ),
        (
            "<msup><mi>f</mi><mo>″</mo></msup>",
            &[
                "<mi>f</mi><mo>'</mo><mo>'</mo>",
                "<msup><mi>f</mi><mo>′′</mo></msup>",
                "<msup><mi>f</mi><mrow><mo>′</mo><mo>′</mo></mrow></msup>",
            ],
        ),
        (
            "<mi>𝐱</mi>",
            &[
                "<mi mathvariant=\"bold\">x</mi>",
                "<mstyle mathvariant=\"bold\"><mi>x</mi></mstyle>",
            ],
        ),
        (
            "<msubsup><mrow></mrow><mn>6</mn><mn>14</mn></msubsup><mi>C</mi>",
            &["<mmultiscripts><mi>C</mi><mprescripts/><mn>6</mn><mn>14</mn></mmultiscripts>"],
        ),
        (
            "<mi>sin</mi><mo>\u{2061}</mo><mi>x</mi>",
            &[
                "<mi>sin</mi><mi>x</mi>",
                "<mo>sin</mo><mo>&af;</mo><mi>x</mi>",
            ],
        ),
        ("<mo>≔</mo>", &["<mo>:=</mo>", "<mo>:</mo><mo>=</mo>"]),
        ("<mi>é</mi>", &["<mi>e\u{301}</mi>"]),
    ];
    for (canonical, sources) in cases {
        assert_eq!(content(&mathml(canonical)), *canonical);
        for source in *sources {
            assert_eq!(content(&mathml(source)), *canonical, "{source}");
        }
    }
}

#[test]
fn different_formulas_keep_different_canonical_forms() {
    let pairs = [
        (
            "<mfrac><mi>n</mi><mi>k</mi></mfrac>",
            "<mfrac linethickness=\"0\"><mi>n</mi><mi>k</mi></mfrac>",
        ),
        ("<mi>x</mi>", "<mi mathvariant=\"bold\">x</mi>"),
        ("<mi>d</mi>", "<mi mathvariant=\"normal\">d</mi>"),
        ("<mi>ϵ</mi>", "<mi>ε</mi>"),
        (
            "<mi>x</mi>",
            "<menclose notation=\"updiagonalstrike\"><mi>x</mi></menclose>",
        ),
        (
            "<mi>sin</mi><mi>x</mi>",
            "<mi>s</mi><mi>i</mi><mi>n</mi><mi>x</mi>",
        ),
        ("<mn>1</mn><mn>2</mn>", "<mn>12</mn>"),
        ("<mn>1</mn><mo>,</mo><mn>2</mn>", "<mn>1,2</mn>"),
        (
            "<mfrac><mrow/><mi>x</mi></mfrac>",
            "<mfrac><mi>x</mi><mrow/></mfrac>",
        ),
        (
            "<msqrt><mi>x</mi></msqrt>",
            "<mroot><mi>x</mi><mn>2</mn></mroot>",
        ),
        (
            "<msub><msup><mi>x</mi><mn>2</mn></msup><mi>i</mi></msub>",
            "<msubsup><mi>x</mi><mi>i</mi><mn>2</mn></msubsup>",
        ),
        (
            "<mtable><mtr><mtd><mi>x</mi></mtd></mtr></mtable>",
            "<mi>x</mi>",
        ),
        (
            "<mtable><mtr><mtd><mi>x</mi></mtd><mtd/></mtr></mtable>",
            "<mtable><mtr><mtd><mi>x</mi></mtd></mtr></mtable>",
        ),
        (
            "<mover><mi>x</mi><mo>¯</mo></mover>",
            "<munder><mi>x</mi><mo>¯</mo></munder>",
        ),
    ];
    for (left, right) in pairs {
        assert_ne!(mathml(left), mathml(right), "{left}");
    }
}

#[test]
fn a_bar_that_is_not_a_fence_does_not_start_a_group() {
    let formula = latex(r"\{ x | |x|^2 \}");
    let group = "<msup><mrow><mo>|</mo><mi>x</mi><mo>|</mo></mrow><mn>2</mn></msup>";
    let expected = format!("<mo>{{</mo><mi>x</mi><mo>|</mo>{group}<mo>}}</mo>");
    assert_eq!(content(&formula), expected);
}

#[test]
fn only_a_function_with_an_argument_is_applied() {
    for source in [
        r"(\sin)^2",
        r"|\sin|",
        r"\sin+1",
        r"a \bmod n",
        r"\sin,x",
        r"\max",
    ] {
        let source = content(&latex(source));
        assert!(!source.contains('\u{2061}'), "{source}");
    }
}

#[test]
fn the_reader_accepts_html_sources() {
    let source = "\u{feff}<?xml version=\"1.0\"?><!-- a formula -->\
        <m:math xmlns:m=\"http://www.w3.org/1998/Math/MathML\" display='block'>\
        <m:mi>&alpha;</m:mi><m:mo>&lt;</m:mo><m:mi>&#946;</m:mi></m:math>";
    let expected = MathNode::Math {
        display: Display::Block,
        body: vec![MathNode::mi("α"), MathNode::mo("<"), MathNode::mi("β")],
    };
    assert_eq!(MathNode::parse(source).unwrap(), expected);
}

#[test]
fn text_can_have_html_markup() {
    let text = |source: &str| MathNode::parse(&format!("<mtext>{source}</mtext>"));
    let link = text("see <a href=\"#eq\"><span class=\"tag\">3.8</span></a>");
    assert_eq!(link, Ok(MathNode::Mtext("see 3.8".into())));
    for name in ["mfrac", "math", "mglyph", "img", "sup", "br"] {
        let problem = text(&format!("<b>H<{name}/></b>")).unwrap_err().problem;
        assert_eq!(problem, Problem::UnsupportedElement(name.into()));
    }
}

#[test]
fn the_intent_attributes_stay_on_their_node() {
    let source = "<mrow intent=\"power($b,2)\"><msup><mi arg=\"b\">x</mi><mn>2</mn></msup></mrow>";
    let written = content(&mathml(source));
    assert!(written.contains("intent=\"power($b,2)\""), "{written}");
    assert!(written.contains("<mi arg=\"b\">x</mi>"), "{written}");
    assert_eq!(content(&mathml(&written)), written);
}

#[test]
fn the_writer_escapes_markup() {
    let text = "<script>\"a\" & b";
    let formula = MathNode::Math {
        display: Display::Inline,
        body: vec![MathNode::Mtext(text.into())],
    };
    let source = formula.to_mathml();
    assert!(!source.contains("<script>"), "{source}");
    assert_eq!(MathNode::parse(&source).unwrap(), formula);
}

#[test]
fn a_source_that_is_not_mathml_is_an_error() {
    let problem = |source| MathNode::parse(source).unwrap_err().problem;
    assert_eq!(problem("<math><mi>x</mi>"), Problem::UnexpectedEnd);
    assert_eq!(
        problem("<math><mfrac><mi>x</mi></mfrac></math>"),
        Problem::ChildCount {
            element: "mfrac".into(),
            expected: 2,
            found: 1,
        }
    );
    assert_eq!(
        problem("<math><mi>&nosuchname;</mi></math>"),
        Problem::UnknownEntity("nosuchname".into())
    );
    assert_eq!(
        problem("<math><table/></math>"),
        Problem::UnsupportedElement("table".into())
    );
    assert_eq!(
        problem("<!DOCTYPE m [<!ENTITY a \"b\">]><math/>"),
        Problem::Doctype
    );
    for source in [
        "",
        "x",
        "<math><mi>x</mo></math>",
        "<math/><math/>",
        "<math a=1/>",
    ] {
        assert!(MathNode::parse(source).is_err(), "{source}");
    }
}

struct Xorshift(u64);

impl Xorshift {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn text(&mut self) -> String {
        const TEXTS: [&str; 40] = [
            "x", "𝑥", "𝐱", "ℎ", "α", "ϵ", "Γ", "1", "2.5", "12", "sin", "lim", "lim sup", "+", "-",
            "−", "=", ":", ",", ".", "(", ")", "[", "]", "|", "‖", "{", "'", "′", "″", "∑", "∫",
            "^", "¯", "→", "\u{2061}", "\u{2062}", " a  b ", "<&\">", "e\u{301}",
        ];
        TEXTS[self.below(TEXTS.len())].to_owned()
    }

    fn nodes(&mut self, depth: usize) -> Vec<MathNode> {
        (0..self.below(6)).map(|_| self.node(depth)).collect()
    }

    fn slot(&mut self, depth: usize) -> Box<MathNode> {
        Box::new(self.node(depth))
    }

    fn table(&mut self, depth: usize) -> MathNode {
        let mut rows = Vec::new();
        for _ in 0..self.below(3) {
            let cells = (0..self.below(3)).map(|_| MathNode::Mtd(self.nodes(depth)));
            rows.push(MathNode::Mtr(cells.collect()));
        }
        MathNode::Mtable(rows)
    }

    fn node(&mut self, depth: usize) -> MathNode {
        let kinds = if depth == 0 { 6 } else { 18 };
        let depth = depth.saturating_sub(1);
        match self.below(kinds) {
            0 | 1 => MathNode::Mo(self.text()),
            2 => MathNode::mi(self.text()),
            3 => MathNode::Mn(self.text()),
            4 => MathNode::Mtext(self.text()),
            5 => MathNode::Mi {
                text: self.text(),
                upright: true,
            },
            6 => MathNode::Mfrac {
                numerator: self.slot(depth),
                denominator: self.slot(depth),
                bar: self.below(2) == 0,
            },
            7 => MathNode::Msup {
                base: self.slot(depth),
                superscript: self.slot(depth),
            },
            8 => MathNode::Msub {
                base: self.slot(depth),
                subscript: self.slot(depth),
            },
            9 => MathNode::Msubsup {
                base: self.slot(depth),
                subscript: self.slot(depth),
                superscript: self.slot(depth),
            },
            10 => MathNode::Msqrt(self.nodes(depth)),
            11 => MathNode::Mroot {
                radicand: self.slot(depth),
                index: self.slot(depth),
            },
            12 => MathNode::Munder {
                base: self.slot(depth),
                under: self.slot(depth),
            },
            13 => MathNode::Mover {
                base: self.slot(depth),
                over: self.slot(depth),
            },
            14 => MathNode::Munderover {
                base: self.slot(depth),
                under: self.slot(depth),
                over: self.slot(depth),
            },
            15 => MathNode::Menclose {
                notation: ["box", "circle", "box circle"][self.below(3)].to_owned(),
                body: self.nodes(depth),
            },
            16 => self.table(depth),
            _ => MathNode::Mrow(self.nodes(depth)),
        }
    }
}

#[test]
fn the_canonical_form_is_stable_and_survives_its_source() {
    let mut random = Xorshift(0x9E37_79B9_7F4A_7C15);
    for _ in 0..8_000 {
        let formula = MathNode::Math {
            display: Display::Inline,
            body: random.nodes(3),
        };
        let canonical = formula.canonical();
        assert_eq!(canonical.canonical(), canonical, "{}", formula.to_mathml());
        let read = MathNode::parse(&canonical.to_mathml()).unwrap();
        assert_eq!(read, canonical, "{}", formula.to_mathml());
    }
}

#[test]
fn malformed_xml_cannot_change_the_formula() {
    for source in [
        "<a:mi>x</b:mi>",
        "<:mi/>",
        "<x:y:mi/>",
        "<mi a='x'a='y'/>",
        "<mi a='x' a='y'/>",
        "<mi a='<'/>",
        "<mi>]]></mi>",
        "<mi>α&#x1;</mi>",
        "<mi>&#+65;</mi>",
        "<mi>&#x+41;</mi>",
        "<mi>&#65535;</mi>",
        "<mi>\0</mi>",
        "<mi><!--a--b--></mi>",
        "<math>x<mi>y</mi></math>",
        "<mi>x<mn>2</mn></mi>",
    ] {
        assert!(MathNode::parse(source).is_err(), "accepted {source:?}");
    }
    let bad = "<mi>𝑥&#x1;</mi>";
    assert_eq!(MathNode::parse(bad).unwrap_err().offset, "<mi>𝑥".len());
}

#[test]
fn implicit_table_rows_and_cells_count_toward_the_depth_limit() {
    let source = format!(
        "{}<mi>x</mi>{}",
        "<mtable>".repeat(34),
        "</mtable>".repeat(34)
    );
    assert!(matches!(MathNode::parse(&source), Err(e) if e.problem == Problem::TooDeep));
}

#[test]
fn nested_intents_have_separate_elements_after_normalization() {
    let source = r#"<mrow intent="outer"><mi intent="inner">x</mi></mrow>"#;
    let formula = MathNode::parse(source).unwrap().canonical();
    assert_eq!(formula.to_mathml(), source);
    assert_eq!(MathNode::parse(source).unwrap(), formula);
}

#[test]
fn empty_fences_do_not_create_operator_nodes() {
    let source = "<mfenced open='' close='' separators=' '><mi>α</mi><mi>β</mi></mfenced>";
    assert_eq!(
        MathNode::parse(source).unwrap().to_mathml(),
        "<mrow><mi>α</mi><mi>β</mi></mrow>"
    );
}

#[test]
fn invalid_xml_characters_cannot_escape_into_labels_or_tokens() {
    use weavon_accessible_math::alt::AltText;
    let node = MathNode::mi("x\0");
    let label = AltText {
        text: "a\u{b}<&\"".into(),
        language: "en".into(),
    };
    assert_eq!(
        label.label(&node),
        "<mi aria-label=\"a�&lt;&amp;&quot;\">x�</mi>"
    );
}

#[test]
fn multiscripts_need_a_base_and_complete_pairs() {
    for body in [
        "",
        "<mprescripts/><mi>x</mi>",
        "<mi>x</mi><mi>i</mi>",
        "<mi>x</mi><mprescripts/><mprescripts/>",
        "<mi>x</mi><mn>1</mn><mprescripts/><mn>2</mn>",
    ] {
        let source = format!("<mmultiscripts>{body}</mmultiscripts>");
        assert!(MathNode::parse(&source).is_err(), "{source}");
    }
}
