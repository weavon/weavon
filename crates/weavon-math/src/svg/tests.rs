//! Tests of the SVG renderer through the public `to_svg` function.

use weavon_ast::MathType::{self, DisplayMath, InlineMath};

use crate::{MathError, to_mathml, to_svg};

const DEPTH: usize = 128;

fn svg(kind: MathType, tex: &str) -> String {
    match to_svg(kind, tex, DEPTH) {
        Ok(svg) => {
            check_xml(&svg).unwrap_or_else(|e| panic!("{tex}: {e}\n{svg}"));
            check_numbers(&svg).unwrap_or_else(|e| panic!("{tex}: {e}\n{svg}"));
            svg
        }
        Err(err) => panic!("{tex}: {err:?}"),
    }
}

/// Checks that `xml` is one well-formed element: balanced tags, quoted
/// attributes, and no raw `<`, `>` or `&` in text or attribute values.
fn check_xml(xml: &str) -> Result<(), String> {
    let mut stack: Vec<&str> = Vec::new();
    let mut rest = xml;
    let mut roots = 0;
    while !rest.is_empty() {
        if let Some(tag) = rest.strip_prefix('<') {
            let end = tag.find('>').ok_or("unclosed tag")?;
            let body = &tag[..end];
            rest = &tag[end + 1..];
            if let Some(name) = body.strip_prefix('/') {
                if stack.pop() != Some(name) {
                    return Err(format!("unbalanced </{name}>"));
                }
                continue;
            }
            let self_closing = body.ends_with('/');
            let body = body.trim_end_matches('/');
            let (name, mut attrs) = body.split_once(' ').unwrap_or((body, ""));
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(format!("bad tag name {name:?}"));
            }
            if stack.is_empty() {
                roots += 1;
            }
            while !attrs.trim().is_empty() {
                let (key, value) = attrs
                    .trim_start()
                    .split_once("=\"")
                    .ok_or(format!("bad attribute in {body:?}"))?;
                if !key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':')
                {
                    return Err(format!("bad attribute name {key:?}"));
                }
                let close = value.find('"').ok_or("unquoted attribute")?;
                check_text(&value[..close])?;
                attrs = &value[close + 1..];
            }
            if !self_closing {
                stack.push(name);
            }
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            if stack.is_empty() {
                return Err("text outside the root".into());
            }
            check_text(&rest[..end])?;
            rest = &rest[end..];
        }
    }
    if !stack.is_empty() || roots != 1 {
        return Err(format!("open elements {stack:?}, {roots} roots"));
    }
    Ok(())
}

fn check_text(text: &str) -> Result<(), String> {
    if text.contains(['<', '>', '"']) {
        return Err(format!("raw markup in {text:?}"));
    }
    if text
        .chars()
        .any(|c| c < ' ' && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Err(format!("control character in {text:?}"));
    }
    let mut parts = text.split('&');
    parts.next();
    for part in parts {
        let entity = part.split(';').next().unwrap_or_default();
        let known = matches!(entity, "amp" | "lt" | "gt" | "quot" | "#39")
            || entity
                .strip_prefix('#')
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
        if !known || !part.contains(';') {
            return Err(format!("bad entity in {text:?}"));
        }
    }
    Ok(())
}

/// Checks that each attribute value is a finite number in plain notation,
/// or a word.
fn check_numbers(svg: &str) -> Result<(), String> {
    for tag in svg.split('<').skip(1).filter(|t| !t.starts_with('/')) {
        let head = tag.split('>').next().unwrap_or_default();
        let parts: Vec<&str> = head.split('"').collect();
        for pair in parts.chunks(2) {
            let [key, value] = pair else { continue };
            // The accessible name holds the TeX source, such as `\infty`.
            if key.ends_with("aria-label=") {
                continue;
            }
            if value.contains("NaN") || value.contains("inf") {
                return Err(format!("{value:?} in <{head}>"));
            }
            let chars: Vec<char> = value.chars().collect();
            for w in chars.windows(3) {
                if w[0].is_ascii_digit()
                    && matches!(w[1], 'e' | 'E')
                    && (w[2].is_ascii_digit() || matches!(w[2], '+' | '-'))
                {
                    return Err(format!("exponent in {value:?}"));
                }
            }
        }
    }
    Ok(())
}

/// The value of attribute `name` in the first tag that holds it.
fn attr<'a>(svg: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let start = svg.find(&key)? + key.len();
    svg[start..].split('"').next()
}

/// Each glyph run: its text, `x`, `y` and font size in user units.
fn glyphs(svg: &str) -> Vec<(String, f64, f64, f64)> {
    svg.split("<text")
        .skip(1)
        .map(|part| {
            let (head, rest) = part.split_once('>').unwrap_or_default();
            let text = rest.split("</text>").next().unwrap_or_default().to_string();
            let num = |name| attr(head, name).and_then(|v| v.parse().ok());
            let size = num("font-size").unwrap_or(1000.0);
            (text, num("x").unwrap_or(0.0), num("y").unwrap_or(0.0), size)
        })
        .collect()
}

fn glyph(svg: &str, text: &str) -> (f64, f64, f64) {
    glyphs(svg)
        .into_iter()
        .find(|(t, ..)| t == text)
        .map(|(_, x, y, size)| (x, y, size))
        .unwrap_or_else(|| panic!("no glyph {text:?} in {svg}"))
}

fn em(value: &str) -> f64 {
    value
        .trim_end_matches("em")
        .parse()
        .unwrap_or_else(|_| panic!("bad em value {value:?}"))
}

#[test]
fn the_root_element_has_the_accessible_and_sizing_attributes() {
    let inline = svg(InlineMath, "x^2");
    assert!(inline.starts_with(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" class=\"math inline\" role=\"img\" aria-label=\"x^2\""
    ));
    assert!(inline.contains("<title>x^2</title>"));
    assert!(inline.contains("fill=\"currentColor\" stroke=\"currentColor\""));
    assert!(inline.ends_with("</svg>"));
    let width = em(attr(&inline, "width").unwrap());
    let height = em(attr(&inline, "height").unwrap());
    assert!(width > 0.5 && height > 0.5, "{width} {height}");
    let view: Vec<f64> = attr(&inline, "viewBox")
        .unwrap()
        .split(' ')
        .map(|v| v.parse().unwrap())
        .collect();
    assert_eq!(view, [0.0, 0.0, width * 1000.0, height * 1000.0]);
    let style = attr(&inline, "style").unwrap();
    let align = em(style
        .strip_prefix("vertical-align:")
        .and_then(|s| s.split(';').next())
        .unwrap());
    assert!(align < 0.0 && align > -height, "{style}");

    let display = svg(DisplayMath, "x^2");
    assert!(display.contains("class=\"math display\""));
    // `x` is italic and `2` upright.
    assert!(display.contains("font-style=\"italic\">x</text>"));
    assert!(display.contains("font-size=\"700\">2</text>"));
}

#[test]
fn the_output_is_deterministic() {
    let tex = r"\int_0^\infty e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2}";
    assert_eq!(svg(DisplayMath, tex), svg(DisplayMath, tex));
}

#[test]
fn fractions_draw_a_bar_and_binomials_do_not() {
    let frac = svg(InlineMath, r"\frac{a}{b}");
    assert_eq!(frac.matches("<line").count(), 1);
    let (ax, ay, a_size) = glyph(&frac, "a");
    let (bx, by, _) = glyph(&frac, "b");
    assert!(ay < by, "the numerator is above the denominator");
    assert!((ax - bx).abs() < 60.0, "both parts are centred");
    assert_eq!(a_size, 700.0, "a text-style fraction uses script size");
    let display = svg(DisplayMath, r"\frac{a}{b}");
    assert_eq!(glyph(&display, "a").2, 1000.0);

    let binom = svg(DisplayMath, r"\binom{n}{k}");
    assert!(!binom.contains("<line"));
    assert!(glyph(&binom, "n").1 < glyph(&binom, "k").1);
}

#[test]
fn roots_draw_a_radical_sign_and_an_index() {
    let sqrt = svg(InlineMath, r"\sqrt{x+1}");
    assert_eq!(sqrt.matches("<path").count(), 1);
    assert!(sqrt.contains(">+</text>") && sqrt.contains(">1</text>"));
    let root = svg(InlineMath, r"\sqrt[3]{y}");
    let (ix, iy, size) = glyph(&root, "3");
    let (yx, yy, _) = glyph(&root, "y");
    assert_eq!(size, 500.0);
    assert!(ix < yx && iy < yy);
}

#[test]
fn superscripts_keep_the_same_trailing_space_on_italic_and_upright_bases() {
    let gap = |tex| {
        let out = svg(InlineMath, tex);
        glyph(&out, "(").0 - glyph(&out, "2").0
    };
    let upright = gap(r"\mathrm{f}^2(x)");
    for tex in [r"f^2(x)", r"\mathit{f}^2(x)", r"\mathbfit{f}^2(x)"] {
        let italic = gap(tex);
        assert!(
            (italic - upright).abs() < 1.0,
            "{tex}: {italic} vs {upright}"
        );
    }
}

#[test]
fn scripts_sit_above_and_below_the_base() {
    let out = svg(InlineMath, "x_1^2");
    let (xx, xy, _) = glyph(&out, "x");
    let (ix, iy, isize) = glyph(&out, "1");
    let (sx, sy, ssize) = glyph(&out, "2");
    assert_eq!((isize, ssize), (700.0, 700.0));
    assert!(sy < xy && iy > xy, "superscript up, subscript down");
    assert!(ix > xx && sx > xx);
    assert!(
        (90.0..110.0).contains(&(sx - ix)),
        "the superscript clears the slant above the subscript"
    );
    let euler = svg(InlineMath, r"e^{i\pi}+1=0");
    assert!(euler.contains(">\u{3c0}</text>"));
    // A script of a script is smaller still.
    let nested = svg(InlineMath, "x^{y^z}");
    assert_eq!(glyph(&nested, "z").2, 500.0);
}

#[test]
fn large_operators_take_limits_in_display_style_only() {
    let tex = r"\sum_{i=1}^n i^2";
    let display = svg(DisplayMath, tex);
    let (sum_x, sum_y, size) = glyph(&display, "\u{2211}");
    let (n_x, n_y, _) = glyph(&display, "n");
    assert_eq!(size, 1400.0);
    assert!((n_x - sum_x).abs() < 1.0, "the upper limit is centred");
    assert!(n_y < sum_y - 500.0, "the upper limit is above");
    let inline = svg(InlineMath, tex);
    let (sum_x, _, size) = glyph(&inline, "\u{2211}");
    let (n_x, ..) = glyph(&inline, "n");
    assert_eq!(size, 1000.0);
    assert!(n_x > sum_x + 300.0, "the upper limit is at the side");

    let integral = svg(DisplayMath, r"\int_0^\infty e^{-x^2}\,dx");
    assert!(integral.contains(">\u{222b}</text>") && integral.contains(">\u{221e}</text>"));
    let (int_x, ..) = glyph(&integral, "\u{222b}");
    assert!(
        glyph(&integral, "0").0 > int_x,
        "an integral keeps side scripts"
    );
    let lim = svg(DisplayMath, r"\lim_{x\to 0} f(x)");
    assert!((glyph(&lim, "lim").0 - glyph(&lim, "\u{2192}").0).abs() < 50.0);
    assert!(!lim.contains("font-style=\"italic\">lim"));
}

#[test]
fn accents_stretch_over_the_body() {
    let hat = svg(InlineMath, r"\hat{x}");
    assert_eq!(hat.matches("<path").count(), 1);
    let bar = svg(InlineMath, r"\overline{a+b}");
    let x1: f64 = attr(&bar, "x1").unwrap().parse().unwrap();
    let x2: f64 = attr(&bar, "x2").unwrap().parse().unwrap();
    assert!(x2 - x1 > 1500.0, "the line covers a+b: {x1} {x2}");
    let (_, line_y) = (0, attr(&bar, "y1").unwrap().parse::<f64>().unwrap());
    assert!(line_y < glyph(&bar, "a").1 - 400.0);
    let under = svg(InlineMath, r"\underbrace{a+b}_{n}");
    assert!(
        glyph(&under, "n").1 > glyph(&under, "a").1,
        "the label is below"
    );
    for tex in [
        r"\vec{v}",
        r"\tilde{n}",
        r"\dot{x}",
        r"\ddot{x}",
        r"\bar{x}",
        r"\acute{e}",
        r"\breve{a}",
        r"\mathring{A}",
        r"\check{c}",
        r"\overrightarrow{AB}",
        r"\overleftarrow{AB}",
        r"\underline{x}",
        r"\widehat{xyz}",
        r"\overbrace{a+b}^{2}",
        r"\dddot{x}",
        r"\grave{a}",
        r"\utilde{x}",
        r"\overparen{ab}",
        r"\underbracket{ab}",
    ] {
        svg(InlineMath, tex);
    }
}

#[test]
fn left_and_right_delimiters_grow_with_the_content() {
    let small = svg(InlineMath, "(x)");
    assert!(small.contains(">(</text>") && !small.contains("<path"));
    let big = svg(DisplayMath, r"\left(\frac{a}{b}\right)");
    assert_eq!(big.matches("<path").count(), 2);
    let tall = svg(
        DisplayMath,
        r"\left\{\frac{\frac{a}{b}}{c}\middle| x\right\rangle",
    );
    assert_eq!(tall.matches("<path").count(), 2);
    assert_eq!(
        tall.matches("<line").count(),
        3,
        "two fraction bars and the bar"
    );
    for tex in [
        r"\left[x\right]",
        r"\left\lfloor\frac{a}{b}\right\rfloor",
        r"\left\lceil\frac{a}{b}\right\rceil",
        r"\left\|\frac{a}{b}\right\|",
        r"\left|\frac{a}{b}\right|",
        r"\left.\frac{a}{b}\right|_0",
        r"\big( \Big[ \bigg\{ \Bigg| x",
        r"\left\llbracket \frac{a}{b} \right\rrbracket",
    ] {
        svg(DisplayMath, tex);
    }
}

#[test]
fn matrices_place_each_cell_in_its_row_and_column() {
    let m = svg(DisplayMath, r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}");
    let (ax, ay, _) = glyph(&m, "a");
    let (bx, by, _) = glyph(&m, "b");
    let (cx, cy, _) = glyph(&m, "c");
    let (dx, dy, _) = glyph(&m, "d");
    assert!((ay - by).abs() < 1.0 && (cy - dy).abs() < 1.0);
    assert!((ax - cx).abs() < 60.0 && (bx - dx).abs() < 60.0);
    assert!(ax < bx && ay < cy);
    assert_eq!(m.matches("<path").count(), 2, "two tall parentheses");

    let cases = svg(
        DisplayMath,
        r"f(x) = \begin{cases} 1 & x > 0 \\ -1 & \text{otherwise} \end{cases}",
    );
    assert!(cases.contains(">otherwise</text>"));
    assert!(cases.matches("<path").count() >= 1, "a tall brace");
    let aligned = svg(
        DisplayMath,
        r"\begin{aligned} a &= b + c \\ d &= e \end{aligned}",
    );
    let (eq1, ..) = glyph(&aligned, "=");
    assert!(glyph(&aligned, "a").0 < eq1);
    for tex in [
        r"\begin{bmatrix} 1 & 0 \\ 0 & 1 \end{bmatrix}",
        r"\begin{vmatrix} a & b \\ c & d \end{vmatrix}",
        r"\begin{array}{rl} a & b \\ cc & d \end{array}",
        r"\begin{matrix} \end{matrix}",
        r"\sum_{\substack{0<i<m \\ 0<j<n}} P(i,j)",
    ] {
        svg(DisplayMath, tex);
    }
}

#[test]
fn boxes_phantoms_and_spaces_take_their_room() {
    let boxed = svg(InlineMath, r"\boxed{x}");
    assert_eq!(boxed.matches("<rect").count(), 1);
    let phantom = svg(InlineMath, r"\phantom{xxx}y");
    assert!(!phantom.contains(">x</text>"));
    let plain = svg(InlineMath, "y");
    let width = |s: &str| em(attr(s, "width").unwrap());
    assert!(width(&phantom) > width(&plain) + 1.0);
    assert!(width(&svg(InlineMath, r"a\quad b")) > width(&svg(InlineMath, "ab")) + 0.9);
    let cancel = svg(InlineMath, r"\xcancel{x}");
    assert_eq!(cancel.matches("<line").count(), 2);
}

#[test]
fn mathop_takes_limits_on_a_compound_base() {
    let positions = |kind, tex: &str| {
        glyphs(&svg(kind, tex))
            .into_iter()
            .map(|(text, x, y, _)| (text, x, y))
            .collect::<Vec<_>>()
    };
    for (base, mark) in [
        (r"\boxed{x}", "<rect"),
        (r"\frac{x}{2}", "<line"),
        (r"\sqrt{x}", "<path"),
        (r"\left(x\right)", ">(</text>"),
    ] {
        let op = format!(r"\mathop{{{base}}}");
        let limits = format!(r"{op}\limits_n^m");
        let scripts = format!(r"{op}_n^m");
        let stacked = svg(InlineMath, &limits);
        assert!(stacked.contains(mark), "{op}: {stacked}");
        let (_, y, _) = glyph(&stacked, "x");
        let (n_x, n_y, _) = glyph(&stacked, "n");
        let (m_x, m_y, _) = glyph(&stacked, "m");
        assert!(m_y < y && n_y > y, "{op}: one limit above and one below");
        let side = svg(InlineMath, &scripts);
        assert!(
            glyph(&side, "n").0 > n_x && glyph(&side, "m").0 > m_x,
            "{op}: inline scripts are at the side"
        );
        assert_eq!(
            positions(DisplayMath, &scripts),
            positions(DisplayMath, &limits),
            "{op}: display scripts are limits"
        );
        assert_eq!(
            positions(InlineMath, &format!(r"{op}\nolimits_n^m")),
            positions(InlineMath, &scripts),
            "{op}"
        );
    }
}

#[test]
fn amsmath_spacing_aliases_set_the_svg_advance() {
    let width = |tex| em(attr(&svg(InlineMath, tex), "width").unwrap());
    let base = width("ab");
    for (tex, expected) in [
        (r"a\thinspace b", 0.167),
        (r"a\negthinspace b", -0.167),
        (r"a\medspace b", 0.222),
        (r"a\negmedspace b", -0.222),
        (r"a\thickspace b", 0.278),
        (r"a\negthickspace b", -0.278),
    ] {
        let advance = width(tex) - base;
        assert!((advance - expected).abs() < 0.001, "{tex}: {advance}");
    }
}

#[test]
fn macros_symbols_and_alphabets_render() {
    let macro_ = svg(InlineMath, r"\newcommand{\f}[1]{#1^2}\f{z}");
    assert_eq!(glyph(&macro_, "2").2, 700.0);
    assert!(macro_.contains(">z</text>"));
    let greek = svg(InlineMath, r"\alpha + \Gamma \leq \infty");
    for c in ["\u{3b1}", "\u{393}", "\u{2264}", "\u{221e}"] {
        assert!(greek.contains(&format!(">{c}</text>")), "{c}");
    }
    assert!(svg(InlineMath, "\u{3b2} \u{2264} 1").contains(">\u{2264}</text>"));
    assert!(svg(InlineMath, r"\mathbb{R}").contains(">\u{211d}</text>"));
    assert!(svg(InlineMath, r"\mathfrak{g}").contains(">\u{1d524}</text>"));
    assert!(svg(InlineMath, r"\mathbf{x}").contains("font-weight=\"bold\">x</text>"));
    assert!(svg(InlineMath, r"\mathtt{x}").contains("font-family=\"monospace\">x</text>"));
    assert!(svg(InlineMath, r"\mathsf{x}").contains("font-family=\"sans-serif\">x</text>"));
    assert!(svg(InlineMath, r"\mathrm{d}x").contains(">d</text>"));
    assert!(svg(InlineMath, r"\text{a b}").contains(">a\u{a0}b</text>"));
    assert!(svg(InlineMath, r"\textbf{a}").contains("font-weight=\"bold\">a</text>"));
    let sin = svg(InlineMath, r"\sin x");
    assert!(sin.contains(">sin</text>") && !sin.contains("italic\">sin"));
}

#[test]
fn every_construct_converts() {
    for tex in [
        "",
        "12.5",
        r"a,b;c",
        r"x'",
        r"f''(x)",
        r"\operatorname{f}(x)",
        r"\operatorname*{ab}_x",
        r"\mathop{ab}_n",
        r"\dfrac{a}{b} + \tfrac{c}{d}",
        r"\cancel{x} \bcancel{y}",
        r"\xrightarrow[a]{bcd} \xleftarrow{x}",
        r"\overset{a}{=} \underset{b}{\to} \stackrel{c}{\sim}",
        r"\int\limits_0^1 \sum\nolimits_i",
        r"a \bmod b \pmod{n}",
        r"\not= \not\in",
        r"\color{red}{x}",
        r"\displaystyle\sum_i x",
        r"\left( x \middle| y \right)",
        r"\genfrac{(}{)}{0pt}{0}{a}{b}",
        r"\lVert x \rVert",
        r"\tag{1} x",
        r"\mathbfit{x} \mathsfit{y} \mathcal{L} \mathscr{F} \bm{\alpha}",
        r"\mathbb{\big(}",
        r"\! \, \: \; \enspace \qquad",
        "\u{e9}\u{2264}\u{4e2d}",
        r"\text{\% $x$ }",
        r"a\mathrel{\text{ and }}b",
        r"{}^{14}_{6}C",
        r"\sqrt[\frac{1}{2}]{\frac{a}{b}}",
    ] {
        svg(InlineMath, tex);
        svg(DisplayMath, tex);
    }
}

#[test]
fn markup_in_the_formula_cannot_escape() {
    for tex in [
        r#"\text{" onload="alert(1)<script>}"#,
        r"\text{<script>alert(1)</script>}",
        r#"x"y'<&>"#,
        "\\text{a\u{1}b\u{7}}",
        r"\text{]]> &amp; &#x3c;}",
        r"\mathrm{</svg><svg onload=alert(1)>}",
    ] {
        let out = match to_svg(InlineMath, tex, DEPTH) {
            Ok(out) => out,
            // A formula that does not parse gives no markup at all.
            Err(MathError::Parse { .. }) => continue,
            Err(err) => panic!("{tex}: {err:?}"),
        };
        check_xml(&out).unwrap_or_else(|e| panic!("{tex}: {e}\n{out}"));
        assert!(!out.contains("<script"), "{out}");
        assert!(!out.contains(" onload=\""), "{out}");
        assert_eq!(out.matches("<svg").count(), 1);
    }
    let out = svg(InlineMath, r#"\text{" onload="alert(1)<script>}"#);
    assert!(out.contains("aria-label=\"\\text{&quot; onload=&quot;alert(1)&lt;script&gt;}\""));
}

#[test]
fn parse_errors_match_the_other_renderers() {
    for tex in ["x^", r"\frac{a}", r"\foo", r"\begin{matrix}"] {
        let svg_err = to_svg(InlineMath, tex, DEPTH).unwrap_err();
        let mathml_err = to_mathml(InlineMath, tex, DEPTH).unwrap_err();
        assert_eq!(svg_err, mathml_err, "{tex}");
    }
}

#[test]
fn the_output_limits_give_unsupported() {
    let many = "x".repeat(20_000);
    assert_eq!(
        to_svg(InlineMath, &many, DEPTH),
        Err(MathError::Unsupported)
    );
    let long = format!(r"\text{{{}}}", "a".repeat(600_000));
    assert_eq!(
        to_svg(InlineMath, &long, DEPTH),
        Err(MathError::Unsupported)
    );
    assert!(to_svg(InlineMath, &"x".repeat(5_000), DEPTH).is_ok());
}

#[test]
fn deep_nesting_terminates_with_finite_output() {
    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let start = std::time::Instant::now();
            for &(open, core, close) in crate::tests::NESTINGS {
                for levels in [1, 2, 5, 20, 60, 130, 300, 10_000] {
                    let tex = format!("{}{core}{}", open.repeat(levels), close.repeat(levels));
                    for kind in [InlineMath, DisplayMath] {
                        for depth in [DEPTH, usize::MAX] {
                            match to_svg(kind, &tex, depth) {
                                Ok(out) => {
                                    check_xml(&out).unwrap_or_else(|e| panic!("{open}: {e}"));
                                    check_numbers(&out).unwrap_or_else(|e| panic!("{open}: {e}"));
                                }
                                Err(MathError::Parse { message, .. }) => {
                                    assert!(
                                        message.contains("depth"),
                                        "{open} {levels}: {message}"
                                    );
                                }
                                // The layout limit equals the parser limit,
                                // so a parsed tree always fits.
                                Err(MathError::Unsupported) => {
                                    panic!("{open} at {levels} levels: unsupported")
                                }
                            }
                        }
                    }
                }
            }
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(start.elapsed().as_secs() < 120, "{:?}", start.elapsed());
            }
        });
    assert!(
        handle.is_ok_and(|h| h.join().is_ok()),
        "the conversion overflowed the stack or panicked"
    );
}

#[test]
fn layout_tex_positions_fractions_radicals_integrals_matrices_and_scripts() {
    use crate::{DisplayList, EstimatedMetrics, MathFont, MathItem, MathPathSeg, layout_tex};

    fn find_glyph(list: &DisplayList, text: &str) -> (f64, f64, f64, MathFont) {
        list.items
            .iter()
            .find_map(|item| match item {
                MathItem::Glyph {
                    x,
                    y,
                    size,
                    font,
                    text: t,
                    ..
                } if t == text => Some((*x, *y, *size, *font)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing glyph {text:?} in {list:?}"))
    }

    // 1. Fraction: numerator above bar, denominator below bar, rule present.
    let frac = layout_tex(r"\frac{a}{b}", true, DEPTH, &EstimatedMetrics).unwrap();
    assert!(frac.width > 0.5 && frac.ascent > 0.5 && frac.descent > 0.5);
    let (ax, ay, a_size, a_font) = find_glyph(&frac, "a");
    let (_, by, _, b_font) = find_glyph(&frac, "b");
    assert_eq!(a_font, MathFont::Italic);
    assert_eq!(b_font, MathFont::Italic);
    assert!((a_size - 1.0).abs() < 1e-9);
    assert!(ay < 0.0 && by > 0.0, "ay={ay} by={by}");
    let rule = frac
        .items
        .iter()
        .find_map(|item| match item {
            MathItem::Rule {
                x,
                y,
                width,
                height,
            } => Some((*x, *y, *width, *height)),
            _ => None,
        })
        .expect("fraction bar rule");
    assert!(rule.2 > 0.0 && rule.3 > 0.0);
    assert!(ax + 1e-9 >= rule.0 && ay < rule.1 && by > rule.1);

    // 2. Radical with index: vector path + positioned index.
    let rad = layout_tex(r"\sqrt[3]{x+1}", true, DEPTH, &EstimatedMetrics).unwrap();
    assert!(
        rad.items.iter().any(
            |item| matches!(item, MathItem::Path { segs, stroke_width: Some(w), .. } if !segs.is_empty() && *w > 0.0)
        )
    );
    let (i3x, i3y, i3size, i3font) = find_glyph(&rad, "3");
    let (xx, xy, _, _) = find_glyph(&rad, "x");
    assert_eq!(i3font, MathFont::Roman);
    assert!((i3size - 0.5).abs() < 1e-9);
    assert!(i3x < xx && i3y < xy);

    // 3. Integral with limits and display sum with stacked limits.
    let integral = layout_tex(
        r"\int_0^\infty e^{-x^2}\,dx",
        true,
        DEPTH,
        &EstimatedMetrics,
    )
    .unwrap();
    let (ix, _, isize, _) = find_glyph(&integral, "\u{222b}");
    let (z_x, z_y, _, _) = find_glyph(&integral, "0");
    let (inf_x, inf_y, _, _) = find_glyph(&integral, "\u{221e}");
    assert!((isize - 1.4).abs() < 1e-9);
    assert!(z_x > ix && inf_x > ix && inf_y < z_y);

    let sum = layout_tex(r"\sum_{i=1}^n i^2", true, DEPTH, &EstimatedMetrics).unwrap();
    let (_, sum_y, _, _) = find_glyph(&sum, "\u{2211}");
    let (_, n_y, _, _) = find_glyph(&sum, "n");
    let (_, eq_y, _, _) = find_glyph(&sum, "=");
    assert!(n_y < sum_y && eq_y > sum_y);

    // 4. Matrix: aligned rows and columns + tall stretched delimiter paths.
    let mat = layout_tex(
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        true,
        DEPTH,
        &EstimatedMetrics,
    )
    .unwrap();
    let (ax, ay, _, _) = find_glyph(&mat, "a");
    let (bx, by, _, _) = find_glyph(&mat, "b");
    let (cx, cy, _, _) = find_glyph(&mat, "c");
    let (dx, dy, _, _) = find_glyph(&mat, "d");
    assert!((ay - by).abs() < 1e-9 && (cy - dy).abs() < 1e-9);
    assert!(ax < bx && cx < dx && ay < cy);
    let path_count = mat
        .items
        .iter()
        .filter(|item| matches!(item, MathItem::Path { .. }))
        .count();
    assert_eq!(path_count, 2);

    // 5. Subscripts, superscripts, accents (filled dot & stroked ring), boxed, font styles.
    let scripts = layout_tex(
        r"x_i^2 + \dot{a} + \mathring{b} + \boxed{c}",
        false,
        DEPTH,
        &EstimatedMetrics,
    )
    .unwrap();
    let (xx, xy, _, _) = find_glyph(&scripts, "x");
    let (sub_x, sub_y, sub_size, _) = find_glyph(&scripts, "i");
    let (sup_x, sup_y, sup_size, _) = find_glyph(&scripts, "2");
    assert!((sub_size - 0.7).abs() < 1e-9 && (sup_size - 0.7).abs() < 1e-9);
    assert!(sub_x > xx && sup_x > xx && sup_y < xy && sub_y > xy);
    // Filled dot has stroke_width == None and closed path.
    assert!(scripts.items.iter().any(|item| matches!(
        item,
        MathItem::Path { segs, stroke_width: None, .. } if segs.contains(&MathPathSeg::Close)
    )));
    // Ring and box both emit stroked closed paths.
    assert!(
        scripts
            .items
            .iter()
            .filter(|item| matches!(
                item,
                MathItem::Path { segs, stroke_width: Some(_), .. } if segs.contains(&MathPathSeg::Close)
            ))
            .count()
            >= 2
    );

    let fonts = layout_tex(
        r"\textbf{A} \mathbfit{B} \mathsf{C} \mathtt{D} \mathcal{A} \mathfrak{g} \mathbb{R}",
        false,
        DEPTH,
        &EstimatedMetrics,
    )
    .unwrap();
    assert_eq!(find_glyph(&fonts, "A").3, MathFont::Bold);
    assert_eq!(find_glyph(&fonts, "B").3, MathFont::BoldItalic);
    assert_eq!(find_glyph(&fonts, "C").3, MathFont::Sans);
    assert_eq!(find_glyph(&fonts, "D").3, MathFont::Mono);
    assert_eq!(find_glyph(&fonts, "\u{1d49c}").3, MathFont::Script);
    assert_eq!(find_glyph(&fonts, "\u{1d524}").3, MathFont::Fraktur);
    assert_eq!(find_glyph(&fonts, "\u{211d}").3, MathFont::DoubleStruck);
}

#[test]
fn layout_tex_respects_custom_math_metrics() {
    use crate::{GlyphMetrics, MathFont, MathMetrics, layout_tex};

    struct WideMetrics;
    impl MathMetrics for WideMetrics {
        fn measure(&self, _font: MathFont, text: &str, size_em: f64) -> GlyphMetrics {
            GlyphMetrics {
                width: text.chars().count() as f64 * 2.0 * size_em,
                ascent: 0.9 * size_em,
                descent: 0.3 * size_em,
            }
        }
    }

    let est = layout_tex(r"\frac{a}{b}", true, DEPTH, &crate::EstimatedMetrics).unwrap();
    let wide = layout_tex(r"\frac{a}{b}", true, DEPTH, &WideMetrics).unwrap();
    assert!(
        wide.width > est.width * 2.0,
        "wide={} est={}",
        wide.width,
        est.width
    );
    assert!(
        wide.ascent > est.ascent,
        "wide={} est={}",
        wide.ascent,
        est.ascent
    );
    assert!(
        wide.descent > est.descent,
        "wide={} est={}",
        wide.descent,
        est.descent
    );
    assert!(layout_tex("x^", false, DEPTH, &WideMetrics).is_err());
}

#[test]
fn styled_math_preserves_pre_mapping_estimated_width_and_passes_unicode_to_font_metrics() {
    use std::cell::RefCell;

    use crate::{EstimatedMetrics, GlyphMetrics, MathFont, MathItem, MathMetrics, layout_tex};

    // 1. EstimatedMetrics (`layout_tex` and `--math-svg`) keeps pre-mapping width 0.32 em for `\mathbb{i}`.
    let list = layout_tex(r"\mathbb{i}", false, DEPTH, &EstimatedMetrics).unwrap();
    assert!(
        (list.width - 0.32).abs() < 1e-9,
        "expected \\mathbb{{i}} width 0.32 em, got {}",
        list.width
    );
    assert!(list.items.iter().any(|item| matches!(
        item,
        MathItem::Glyph { text, font: MathFont::DoubleStruck, .. } if text == "\u{1d55a}"
    )));

    let bb_svg = svg(InlineMath, r"\mathbb{i}");
    let rm_svg = svg(InlineMath, r"\mathrm{i}");
    assert!(bb_svg.contains(">\u{1d55a}</text>"), "{bb_svg}");
    let bb_w = em(attr(&bb_svg, "width").unwrap());
    let rm_w = em(attr(&rm_svg, "width").unwrap());
    assert!(
        (bb_w - rm_w).abs() < 1e-6,
        "expected \\mathbb{{i}} SVG width ({bb_w}em) to match \\mathrm{{i}} ({rm_w}em)"
    );

    // 2. Font-backed MathMetrics receives the mapped Unicode character `\u{1d55a}` and sets width.
    struct RecordingFontMetrics {
        seen: RefCell<Vec<(MathFont, String)>>,
    }
    impl MathMetrics for RecordingFontMetrics {
        fn measure(&self, font: MathFont, text: &str, size_em: f64) -> GlyphMetrics {
            self.seen.borrow_mut().push((font, text.to_owned()));
            GlyphMetrics {
                width: 0.55 * size_em,
                ascent: 0.68 * size_em,
                descent: 0.02 * size_em,
            }
        }
    }
    let recorder = RecordingFontMetrics {
        seen: RefCell::new(Vec::new()),
    };
    let font_list = layout_tex(r"\mathbb{i}", false, DEPTH, &recorder).unwrap();
    assert!(
        (font_list.width - 0.55).abs() < 1e-9,
        "expected font-backed width 0.55 em, got {}",
        font_list.width
    );
    assert_eq!(
        *recorder.seen.borrow(),
        vec![(MathFont::DoubleStruck, "\u{1d55a}".to_owned())]
    );
}

#[test]
fn mathds_matches_mathbb_in_svg_and_layout() {
    use crate::{EstimatedMetrics, MathFont, MathItem, layout_tex};

    for (arg, glyph) in [
        ("1", "\u{1d7d9}"),
        ("R", "\u{211d}"),
        ("h", "\u{1d559}"),
        ("k", "\u{1d55c}"),
        ("A", "\u{1d538}"),
        ("a", "\u{1d552}"),
    ] {
        let ds = format!(r"\mathds{{{arg}}}");
        let bb = format!(r"\mathbb{{{arg}}}");
        let ds_svg = svg(InlineMath, &ds);
        assert!(ds_svg.contains(&format!(">{glyph}</text>")), "{ds_svg}");

        let ds_list = layout_tex(&ds, false, DEPTH, &EstimatedMetrics).unwrap();
        let bb_list = layout_tex(&bb, false, DEPTH, &EstimatedMetrics).unwrap();
        assert_eq!(ds_list, bb_list, "{ds} vs {bb}");
        assert!(ds_list.items.iter().any(|item| matches!(
            item,
            MathItem::Glyph { text, font: MathFont::DoubleStruck, .. } if text == glyph
        )));
    }
}

#[test]
fn scripted_delimiter_and_operator_spacing_in_layout() {
    use crate::{EstimatedMetrics, MathItem, layout_tex};

    let glyph_x = |tex: &str, target: &str| {
        let list = layout_tex(tex, false, DEPTH, &EstimatedMetrics).unwrap();
        list.items
            .iter()
            .find_map(|item| match item {
                MathItem::Glyph { x, text, .. } if text == target => Some(*x),
                _ => None,
            })
            .unwrap()
    };

    // `|g|^{2} + e` keeps binary-operator spacing around `+`, unlike bare `|g| + e`.
    let scripted_gap = glyph_x(r"|g|^{2} + e", "e") - glyph_x(r"|g|^{2} + e", "+");
    let bare_gap = glyph_x(r"|g| + e", "e") - glyph_x(r"|g| + e", "+");
    let med_space = 4.0 / 18.0;
    assert!(
        ((scripted_gap - bare_gap) - med_space).abs() < 1e-9,
        "scripted_gap={scripted_gap} bare_gap={bare_gap}"
    );

    // `\sin^{2} x` and nested `{\sin^{2}}^{3} x` keep thin-space (`Op` -> `Ord`) before `x`.
    let thin_space = 3.0 / 18.0;
    for (with_x, base_only) in [
        (r"\sin^{2} x", r"\sin^{2}"),
        (r"{\sin^{2}}^{3} x", r"{\sin^{2}}^{3}"),
    ] {
        let full = layout_tex(with_x, false, DEPTH, &EstimatedMetrics).unwrap();
        let base = layout_tex(base_only, false, DEPTH, &EstimatedMetrics).unwrap();
        let x_pos = full
            .items
            .iter()
            .find_map(|item| match item {
                MathItem::Glyph { x, text, .. } if text == "x" => Some(*x),
                _ => None,
            })
            .unwrap();
        assert!(
            ((x_pos - base.width) - thin_space).abs() < 1e-9,
            "{with_x}: x_pos={x_pos} base_width={}",
            base.width
        );
    }

    // SVG renders cleanly on all Issue #4 edge cases.
    for tex in [
        r"|g|^{2} + e",
        r"|a|^{p} - |b|",
        r"|g|_{1}^{2} + e",
        r"\sin^{2} x",
        r"\sum_{i} x_{i} + y",
    ] {
        svg(InlineMath, tex);
    }
}

#[test]
fn rtl_mixed_digits_and_latin_coalesce_into_one_bidi_text_element() {
    for (tex, expected_text, expect_rtl_dir) in [
        (r"\mathrm{אב12גד}", "אב12גד", true),
        (r"\mathrm{שלום123ABC}", "שלום123ABC", true),
        (r"\mathrm{مرحبا123ABC}", "مرحبا123ABC", true),
        (r"\mathrm{ABCאב12גדDEF}", "ABCאב12גדDEF", false),
        (r"\text{אב12גד}", "אב12גד", true),
        (r"\text{שלום123ABC}", "שלום123ABC", true),
        (r"\text{ABC אב12גד DEF}", "ABC\u{a0}אב12גד\u{a0}DEF", false),
    ] {
        let out = svg(InlineMath, tex);
        assert_eq!(out.matches("<text").count(), 1, "{tex}: {out}");
        assert!(
            out.contains(&format!(">{expected_text}</text>")),
            "{tex}: {out}"
        );
        assert_eq!(
            out.contains("direction=\"rtl\""),
            expect_rtl_dir,
            "{tex}: {out}"
        );
    }
    let sub = svg(InlineMath, r"x_{\mathrm{אב12גד}}");
    assert!(sub.contains("direction=\"rtl\">אב12גד</text>"), "{sub}");
    let frac = svg(InlineMath, r"\frac{\text{אב12גד}}{\mathrm{אב12גד}}");
    let single = svg(InlineMath, r"\text{אב12גד}");
    assert_eq!(
        frac.matches("direction=\"rtl\">אב12גד</text>").count(),
        2,
        "{frac}"
    );
    assert!(
        single.contains("direction=\"rtl\">אב12גד</text>"),
        "{single}"
    );
}

#[test]
fn ltr_math_run_scans_linearly_in_svg_layout() {
    for n in [250usize, 1000] {
        let tex = format!(r"\mathrm{{{}}}", "a".repeat(n));
        let _ = super::layout::take_bidi_inspections();
        let out = svg(InlineMath, &tex);
        let inspections = super::layout::take_bidi_inspections();
        assert_eq!(out.matches("<text").count(), n, "n={n}");
        assert!(
            inspections <= 2 * n + 10,
            "expected O(N) bidi inspections for n={n}, got {inspections}"
        );
    }
}
