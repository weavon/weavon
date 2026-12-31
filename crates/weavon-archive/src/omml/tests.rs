use super::*;

fn tex(inner: &str) -> String {
    let xml = format!(
        "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">{inner}</m:oMath>"
    );
    let doc = crate::xml::parse(
        &xml,
        &crate::xml::XmlLimits::default(),
        crate::xml::XmlOptions::default(),
    )
    .expect("parse omml");
    omml_element_to_tex(&doc.root, 64)
        .expect("an m:oMath root")
        .into_string()
}

fn r(text: &str) -> String {
    format!("<m:r><m:t xml:space=\"preserve\">{text}</m:t></m:r>")
}

fn styled(sty: &str, text: &str) -> String {
    format!("<m:r><m:rPr><m:sty m:val=\"{sty}\"/></m:rPr><m:t>{text}</m:t></m:r>")
}

fn frac(kind: &str) -> String {
    format!(
        "<m:f><m:fPr><m:type m:val=\"{kind}\"/></m:fPr><m:num>{}</m:num><m:den>{}</m:den></m:f>",
        r("a"),
        r("b")
    )
}

fn delim(pr: &str, parts: &[&str]) -> String {
    let parts: String = parts
        .iter()
        .map(|part| format!("<m:e>{part}</m:e>"))
        .collect();
    format!("<m:d><m:dPr>{pr}</m:dPr>{parts}</m:d>")
}

// Each expected string is the oracle output for the same OMML.
#[test]
fn runs_match_pandoc() {
    assert_eq!(
        tex(&r("% non-concentrated fvnl")),
        "\\%\\ non - concentrated\\ fvnl"
    );
    assert_eq!(tex(&r("a,b;c:d")), "a,b;c:d");
    assert_eq!(tex(&r("x=-1")), "x = - 1");
    assert_eq!(tex(&r("{x}")), "\\{ x\\}");
    assert_eq!(
        tex(&r("#&amp;$_^~\\")),
        "\\#\\&\\$\\_\\hat{}\\sim\\backslash"
    );
    assert_eq!(tex(&r("sin")), "\\sin");
    assert_eq!(tex(&r("cos x")), "cos\\ x");
    assert_eq!(tex(&r("xℝ")), "x{\\mathbb{R}}");
    assert_eq!(tex(&r("ℝ")), "\\mathbb{R}");
    assert_eq!(tex(&r("°C")), "{^\\circ}C");
    assert_eq!(tex(&r("\u{200B}b")), " b");
    assert_eq!(tex(&r(" - ")), "\\  - \\ ");
    assert_eq!(tex(&r("a\u{2009}é")), "a\\, é");
    assert_eq!(tex(&styled("p", "x")), "\\mathrm{x}");
    assert_eq!(tex(&styled("i", "x")), "\\mathit{x}");
    assert_eq!(
        tex(&(styled("b", "a") + &styled("b", "+") + &styled("b", "b"))),
        "\\mathbf{a + b}"
    );
    assert_eq!(
        tex(&(styled("b", "a") + &styled("bi", "b"))),
        "\\mathbf{a}\\mathbf{b}"
    );
    assert_eq!(
        tex(
            "<m:r><m:rPr><m:sty m:val=\"b\"/><m:scr m:val=\"sans-serif\"/></m:rPr><m:t>x</m:t></m:r>"
        ),
        "\\mathbf{x}"
    );
    assert_eq!(
        tex("<m:r><m:rPr><m:nor/></m:rPr><m:t>~x</m:t></m:r>"),
        "\\text{\\textasciitilde{}x}"
    );
    assert_eq!(
        tex("<m:r><m:rPr><m:nor/></m:rPr><m:t>a\u{2009}b</m:t></m:r>"),
        "\\text{a\\,b}"
    );
    assert_eq!(
        tex("<m:r><m:rPr><m:nor/></m:rPr><m:t>a\u{2007}b</m:t></m:r>"),
        "\\text{a\\enspace{}b}"
    );
    assert_eq!(
        tex("<m:r><m:rPr><m:nor/></m:rPr><m:t>a\u{202F}b</m:t></m:r>"),
        "\\text{a\\,b}"
    );
    assert_eq!(
        tex("<m:r><m:rPr><m:nor m:val=\"0\"/></m:rPr><m:t>x</m:t></m:r>"),
        "\\text{x}"
    );
}

#[test]
fn structures_match_pandoc() {
    assert_eq!(tex(&frac("lin")), "\\frac{a}{b}");
    assert_eq!(tex(&frac("noBar")), "\\binom{a}{b}");
    assert_eq!(
        tex(&delim(
            "<m:begChr m:val=\"[\"/><m:endChr m:val=\"]\"/>",
            &[&frac("noBar")]
        )),
        "\\genfrac{[}{]}{0pt}{}{a}{b}"
    );
    assert_eq!(
        tex(&delim(
            "<m:begChr m:val=\"|\"/><m:endChr m:val=\"|\"/>",
            &[&frac("noBar")]
        )),
        "\\left| \\begin{matrix}\na \\\\\nb\n\\end{matrix} \\right|"
    );
    assert_eq!(tex(&delim("", &[&r("x")])), "(x)");
    assert_eq!(
        tex(&delim("", &[&frac("bar")])),
        "\\left( \\frac{a}{b} \\right)"
    );
    assert_eq!(
        tex(&delim(
            "<m:begChr m:val=\"[\"/><m:endChr m:val=\"]\"/>",
            &[&r("x")]
        )),
        "\\lbrack x\\rbrack"
    );
    assert_eq!(
        tex(&delim(
            "<m:begChr m:val=\"{\"/><m:endChr m:val=\"\"/>",
            &[&r("x")]
        )),
        "\\left\\{ x \\right."
    );
    assert_eq!(
        tex(&delim("", &[&r("x"), &r("")])),
        "\\left( x \\middle| \\right)"
    );
    assert_eq!(
        tex(&delim("<m:sepChr m:val=\"∣\"/>", &[&r("x"), &r("a")])),
        "\\left( x\\mid a \\right)"
    );
    assert_eq!(
        tex(&delim(
            "<m:begChr m:val=\"↑\"/><m:endChr m:val=\"↓\"/>",
            &[&r("x")]
        )),
        "\\left\\uparrow x \\right\\downarrow"
    );
    let matrix = "<m:m><m:mr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:mr></m:m>";
    assert_eq!(
        tex(&delim("", &[matrix])),
        "\\begin{pmatrix}\na & b\n\\end{pmatrix}"
    );
    assert_eq!(
        tex(&format!(
            "<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>",
            r("x+1"),
            r("2")
        )),
        "{x + 1}^{2}"
    );
    assert_eq!(
        tex(&format!(
            "<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>",
            r("x"),
            r("′")
        )),
        "x'"
    );
    assert_eq!(
        tex(&format!(
            "<m:sPre><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:sPre>",
            r("1"),
            r(""),
            r("XY")
        )),
        "{}_{1}^{}{XY}"
    );
    assert_eq!(
        tex(&format!(
            "<m:rad><m:deg>{}</m:deg><m:e>{}</m:e></m:rad>",
            r("n+1"),
            r("ab")
        )),
        "\\sqrt[{n + 1}]{ab}"
    );
    assert_eq!(
        tex(&format!("<m:rad><m:e>{}</m:e></m:rad>", r("x"))),
        "\\sqrt{x}"
    );
    assert_eq!(
        tex(&format!(
            "<m:nary><m:naryPr><m:chr m:val=\"∑\"/><m:supHide m:val=\"1\"/></m:naryPr><m:sub>{}</m:sub><m:sup/><m:e>{}</m:e></m:nary>",
            r("i"),
            r("x+y")
        )),
        "\\sum_{i}{x + y}"
    );
    assert_eq!(
        tex(&format!(
            "<m:func><m:fName>{}</m:fName><m:e>{}</m:e></m:func>",
            styled("p", "foo"),
            r("x")
        )),
        "{\\mathrm{f}\\mathrm{o}\\mathrm{o}}x"
    );
    assert_eq!(
        tex(&format!(
            "<m:func><m:fName><m:limLow><m:e>{}</m:e><m:lim>{}</m:lim></m:limLow></m:fName><m:e>{}</m:e></m:func>",
            styled("p", "lim"),
            r("x→0"),
            r("f")
        )),
        "\\lim_{x \\rightarrow 0}f"
    );
    assert_eq!(
        tex(&format!("<m:acc><m:e>{}</m:e></m:acc>", r("ab"))),
        "\\widehat{ab}"
    );
    assert_eq!(
        tex(&format!(
            "<m:acc><m:accPr><m:chr m:val=\"→\"/></m:accPr><m:e>{}</m:e></m:acc>",
            r("x")
        )),
        "\\overset{\\rightarrow}{x}"
    );
    assert_eq!(
        tex(&format!("<m:bar><m:e>{}</m:e></m:bar>", r("x"))),
        "\\underline{x}"
    );
    assert_eq!(
        tex(&format!("<m:groupChr><m:e>{}</m:e></m:groupChr>", r("a+b"))),
        "\\underbrace{a + b}"
    );
    assert_eq!(
        tex(&format!(
            "<m:borderBox><m:borderBoxPr><m:strikeBLTR m:val=\"1\"/><m:strikeTLBR m:val=\"1\"/></m:borderBoxPr><m:e>{}</m:e></m:borderBox>",
            r("x")
        )),
        "\\xcancel{x}"
    );
    assert_eq!(
        tex(&format!(
            "<m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr>",
            r("a&amp;=1"),
            r("b&amp;=2")
        )),
        "\\begin{aligned}\na & = 1 \\\\\nb & = 2\n\\end{aligned}"
    );
    assert_eq!(
        tex(&format!(
            "<m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr>",
            r("a=1"),
            r("b=2")
        )),
        "\\begin{array}{r}\na = 1 \\\\\nb = 2\n\\end{array}"
    );
}
