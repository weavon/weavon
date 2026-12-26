//! Torture tests for the TeX math parser and each renderer.
//!
//! Malformed, deep, long and random formulas must give a result or an error
//! within a time bound: no panic, no stack overflow, and an output size in
//! proportion to the input. Deep groups convert as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, which has
//! no nesting limit. `crates/weavon-cli/tests/math_parity.rs` compares the
//! output with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->; this file checks the failure modes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed check stops the test"
)]

use std::panic::catch_unwind;
use std::time::{Duration, Instant};

use weavon_ast::MathType::{self, DisplayMath, InlineMath};
use weavon_math::{
    MathError, MathMlFlavor, to_eqn, to_inlines, to_mathml, to_mathml_flavor, to_omml, to_starmath,
    to_svg, to_typst,
};

/// The default nesting limit of a library caller.
const LIBRARY_DEPTH: usize = 128;
/// The nesting limit of the command line, which runs on a large stack.
const CLI_DEPTH: usize = 16_384;

type Render = fn(MathType, &str, usize) -> Result<String, MathError>;

fn odt(kind: MathType, tex: &str, depth: usize) -> Result<String, MathError> {
    to_mathml_flavor(kind, tex, depth, MathMlFlavor::Odt)
}

fn docbook(kind: MathType, tex: &str, depth: usize) -> Result<String, MathError> {
    to_mathml_flavor(kind, tex, depth, MathMlFlavor::DocBook)
}

fn jats(kind: MathType, tex: &str, depth: usize) -> Result<String, MathError> {
    to_mathml_flavor(kind, tex, depth, MathMlFlavor::Jats)
}

fn inlines(kind: MathType, tex: &str, depth: usize) -> Result<String, MathError> {
    to_inlines(kind, tex, depth).map(|items| format!("{items:?}"))
}

/// The renderers that must match <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, with their names.
const PARITY: [(&str, Render); 9] = [
    ("mathml", to_mathml),
    ("odt", odt),
    ("docbook", docbook),
    ("jats", jats),
    ("inlines", inlines),
    ("typst", to_typst),
    ("omml", to_omml),
    ("eqn", to_eqn),
    ("starmath", to_starmath),
];

/// Each renderer: the parity renderers and the native SVG renderer.
fn all() -> Vec<(&'static str, Render)> {
    let mut renderers = PARITY.to_vec();
    renderers.push(("svg", to_svg));
    renderers
}

/// Malformed formulas: unclosed groups and environments, stray characters,
/// recursive macros and commands without arguments.
const MALFORMED: &[&str] = &[
    r"\frac{1",
    r"\frac{1}",
    r"\frac",
    r"\frac{}{",
    r"\begin{matrix} a",
    r"\begin{matrix} a & b",
    r"\begin{matrix} a & b \\",
    r"\begin{pmatrix} a \end{bmatrix}",
    r"\begin{",
    r"\begin{unknown} a \end{unknown}",
    r"\end{matrix}",
    r"\begin{array}{",
    r"\begin{array}{q} a \end{array}",
    r"\begin{array}{cc} a & b & c \end{array}",
    r"\begin{cases} a & b & c \end{cases}",
    r"\begin{align} a &= b && c &&& d \end{align}",
    "x^",
    "x_",
    "^",
    "_",
    "x^^2",
    "x__2",
    "x^2^3",
    "x_1_2",
    "{",
    "}",
    "}{",
    r"\left(",
    r"\right)",
    r"\left( x",
    r"\left. \right.",
    r"\left\unknown x \right)",
    r"\middle|",
    r"\sqrt[",
    r"\sqrt[3",
    r"\sqrt[3]",
    r"\sqrt{",
    "&",
    r"\\",
    r"a & b \\ c",
    r"\newcommand{\x}{\x}\x",
    r"\newcommand{\x}{\x\x}\x",
    r"\newcommand{\x}[1]{#1#1}\x{\x{\x{\x{\x{\x{a}}}}}}",
    r"\renewcommand{\frac}{x}\frac",
    r"\def\a{\a}\a",
    r"\newcommand",
    r"\newcommand{",
    r"\newcommand{\x}[9]{#9}\x",
    r"\text{",
    r"\text{\(",
    r"\text{$x",
    r"\mathbf{",
    r"\operatorname{",
    r"\operatorname*{",
    r"\color{",
    r"\color{red",
    r"\hat",
    r"\hat\hat",
    "''''''''''''''''''''''''''''''''",
    r"\overset{a}",
    r"\underbrace{x}_",
    r"\big",
    r"\Bigg\{",
    r"\substack{",
    r"\substack{a \\",
    r"\cases",
    r"\binom{a}",
    r"\stackrel{a}",
    r"\tag",
    r"\tag{",
    r"\label{",
    r"\$",
    "$",
    "$$",
    "%",
    "%\n",
    "#",
    "#1",
    "\u{85}",
    "\u{2028}",
    "\0",
    "😀",
    "\u{feff}",
    "\u{301}",
    r"\unknown",
    r"\unknown{x}",
    r"x^{y^{z^",
    r"\mathds{",
    r"\mathds{1",
    r"\boldsymbol{",
    r"\phantom{",
    r"\boxed{",
    r"\cancel{",
    r"\hyperref[",
    r"\mbox{",
    r"\char",
    r"\char`",
    r"\char'777777777777",
    r"\char9999999999999999",
    r"\rule{1em}{",
    r"\hspace{",
    r"\kern",
    r"\mkern-",
    r"\quad\quad\quad",
    r"\!\!\!\!\!",
    r"\displaystyle",
    r"\displaystyle\scriptstyle\textstyle",
];

/// Runs `check` on a thread with a 2 MiB stack, the smallest stack that the
/// library supports.
fn on_small_stack(check: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(check)
        .expect("a thread with a 2 MiB stack");
    assert!(
        thread.join().is_ok(),
        "the check failed or overflowed the stack"
    );
}

/// Renders `tex` with each renderer and returns the failures: panics, slow
/// conversions and outputs out of proportion to the input.
fn torture(tex: &str, depth: usize, bound: Duration) -> Vec<String> {
    let mut failures = Vec::new();
    for kind in [InlineMath, DisplayMath] {
        for (name, render) in all() {
            let start = Instant::now();
            let result = catch_unwind(|| render(kind, tex, depth));
            let elapsed = start.elapsed();
            match result {
                Err(_) => failures.push(format!("{name} {kind:?} {tex:?}: panic")),
                Ok(Ok(output)) => {
                    // Each input character gives a bounded amount of markup.
                    let limit = tex.len().saturating_mul(512).saturating_add(64 * 1024);
                    if output.len() > limit {
                        failures.push(format!(
                            "{name} {kind:?} {tex:?}: {} bytes of output",
                            output.len()
                        ));
                    }
                }
                Ok(Err(_)) => {}
            }
            if std::env::var_os("WEAVON_TIMING").is_some() && elapsed > bound {
                failures.push(format!("{name} {kind:?} {tex:?}: {elapsed:?}"));
            }
        }
    }
    failures
}

#[test]
fn malformed_formulas_give_a_result_or_an_error() {
    on_small_stack(|| {
        let mut failures = Vec::new();
        for tex in MALFORMED {
            for depth in [LIBRARY_DEPTH, CLI_DEPTH] {
                failures.extend(torture(tex, depth, Duration::from_secs(5)));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn deep_braces_convert_as_in_pandoc() {
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> converts 200 nested groups. Each group counts two levels,
    // so the command line limit converts them on the thread of the caller.
    on_small_stack(|| {
        let tex = format!("{}x{}", "{".repeat(200), "}".repeat(200));
        for kind in [InlineMath, DisplayMath] {
            for (name, render) in PARITY {
                let output = render(kind, &tex, CLI_DEPTH);
                assert!(output.is_ok(), "{name} {kind:?}: {output:?}");
            }
            // The library limit and the native SVG renderer stop at the limit.
            for (name, render) in all() {
                let output = render(kind, &tex, LIBRARY_DEPTH);
                assert!(
                    matches!(&output, Err(MathError::Parse { message, .. }) if message.contains("depth")),
                    "{name} {kind:?}: {output:?}"
                );
            }
        }
    });
}

/// Forms that nest: an opening part and a closing part.
const NESTING_FORMS: &[(&str, &str)] = &[
    ("{", "}"),
    (r"\sqrt{", "}"),
    (r"\sqrt[3]{", "}"),
    (r"\frac{", "}{y}"),
    (r"\frac{y}{", "}"),
    (r"\binom{", "}{y}"),
    (r"\left(", r"\right)"),
    (r"\left|", r"\right|"),
    ("x^{", "}"),
    ("x_{", "}"),
    ("x_{a}^{", "}"),
    (r"\mathbf{", "}"),
    (r"\mathrm{", "}"),
    // The oracle refuses `\operatorname` directly in its own argument.
    (r"\operatorname{{", "}}"),
    (r"\hat{", "}"),
    (r"\acute{", "}"),
    (r"\overline{", "}"),
    (r"\underbrace{", "}"),
    (r"\overset{a}{", "}"),
    (r"\stackrel{a}{", "}"),
    (r"\boxed{", "}"),
    (r"\color{red}{", "}"),
    (r"\text{a $", "$}"),
    (r"\substack{", "}"),
    (r"\begin{matrix}", r"\end{matrix}"),
    (r"\begin{pmatrix}a&", r"\end{pmatrix}"),
    (r"\begin{array}{c}", r"\end{array}"),
    (r"\begin{cases}", r"&a\end{cases}"),
];

/// Tells whether `render` gives the depth error for `tex`.
fn depth_error(render: Render, tex: &str) -> bool {
    matches!(
        render(InlineMath, tex, CLI_DEPTH),
        Err(MathError::Parse { message, .. }) if message.contains("depth")
    )
}

#[test]
fn the_deepest_formulas_within_the_limit_fit_a_small_stack() {
    // The renderers run on the thread of the caller and start no thread.
    // The deepest formula of each form that parses within the command line
    // limit must convert on a 2 MiB stack with each renderer, and one more
    // level must give the depth error.
    on_small_stack(|| {
        let mut failures = Vec::new();
        for (open, close) in NESTING_FORMS {
            let nest = |count: usize| format!("{}x{}", open.repeat(count), close.repeat(count));
            let (mut fits, mut deep) = (0, 4096);
            assert!(
                depth_error(to_mathml, &nest(deep)),
                "{open}: no depth error"
            );
            while deep - fits > 1 {
                let middle = usize::midpoint(fits, deep);
                if depth_error(to_mathml, &nest(middle)) {
                    deep = middle;
                } else {
                    fits = middle;
                }
            }
            if fits == 0 {
                failures.push(format!("{open}: no level converts"));
            }
            for kind in [InlineMath, DisplayMath] {
                for (name, render) in all() {
                    let output = catch_unwind(|| render(kind, &nest(fits), CLI_DEPTH));
                    if output.is_err() {
                        failures.push(format!("{name} {open} {fits}: panic"));
                    }
                }
            }
            for (name, render) in PARITY {
                if !depth_error(render, &nest(deep)) {
                    failures.push(format!("{name} {open} {deep}: no depth error"));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

#[test]
fn very_deep_formulas_give_the_depth_error_quickly() {
    on_small_stack(|| {
        let mut failures = Vec::new();
        for (open, close) in [
            ("{", "}"),
            (r"\sqrt{", "}"),
            (r"\frac{", "}{y}"),
            (r"\left(", r"\right)"),
            ("x^{", "}"),
            (r"\mathbf{", "}"),
            (r"\begin{matrix}", r"\end{matrix}"),
        ] {
            let tex = format!("{}x{}", open.repeat(50_000), close.repeat(50_000));
            for depth in [LIBRARY_DEPTH, CLI_DEPTH] {
                for kind in [InlineMath, DisplayMath] {
                    for (name, render) in all() {
                        let start = Instant::now();
                        let output = catch_unwind(|| render(kind, &tex, depth));
                        let elapsed = start.elapsed();
                        let depth_error = matches!(
                            &output,
                            Ok(Err(MathError::Parse { message, .. })) if message.contains("depth")
                        );
                        if !depth_error {
                            failures.push(format!("{name} {open} {depth}: no depth error"));
                        }
                        if std::env::var_os("WEAVON_TIMING").is_some()
                            && elapsed > Duration::from_secs(20)
                        {
                            failures.push(format!("{name} {open} {depth}: {elapsed:?}"));
                        }
                    }
                }
            }
        }
        // Text mode reads braces as text: a result or any error is correct,
        // but it must come quickly and with no stack overflow.
        let tex = format!("{}x{}", r"\text{".repeat(50_000), "}".repeat(50_000));
        for depth in [LIBRARY_DEPTH, CLI_DEPTH] {
            failures.extend(torture(&tex, depth, Duration::from_secs(20)));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    });
}

/// The tokens of the random formulas.
const TOKENS: &[&str] = &[
    "x",
    "y",
    "2",
    "3.5",
    "+",
    "-",
    "=",
    "<",
    ",",
    "!",
    "'",
    "(",
    ")",
    "[",
    "]",
    "|",
    r"\{",
    r"\}",
    "{",
    "}",
    "^",
    "_",
    "&",
    r"\\",
    " ",
    r"\alpha",
    r"\Omega",
    r"\infty",
    r"\partial",
    r"\sum",
    r"\int",
    r"\lim",
    r"\sin",
    r"\frac",
    r"\dfrac",
    r"\binom",
    r"\sqrt",
    r"\sqrt[3]",
    r"\left(",
    r"\right)",
    r"\left.",
    r"\right|",
    r"\hat",
    r"\overline",
    r"\underbrace",
    r"\mathbf",
    r"\mathbb",
    r"\mathds",
    r"\text",
    r"\operatorname",
    r"\quad",
    r"\,",
    r"\!",
    r"\begin{matrix}",
    r"\end{matrix}",
    r"\begin{cases}",
    r"\end{cases}",
    r"\begin{array}{cc}",
    r"\end{array}",
    r"\substack",
    r"\color{red}",
    r"\pmod",
    r"\bmod",
    r"\ldots",
    r"\mid",
    r"\sim",
    r"\pm",
    r"\to",
    r"\langle",
    r"\rangle",
    r"\displaystyle",
    r"\newcommand{\a}{x}",
    r"\a",
    "%",
    "$",
];

/// A small linear congruential generator, so that the formulas are the same
/// in each run.
struct Random(u64);

impl Random {
    fn next(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or(0) % below
    }
}

#[test]
fn random_formulas_give_a_result_or_an_error() {
    on_small_stack(|| {
        let mut random = Random(0x5eed);
        let mut failures = Vec::new();
        let start = Instant::now();
        for _ in 0..1_500 {
            let length = 1 + random.next(24);
            let tex: String = (0..length)
                .map(|_| TOKENS[random.next(TOKENS.len())])
                .collect();
            failures.extend(torture(&tex, LIBRARY_DEPTH, Duration::from_secs(5)));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(
                start.elapsed() < Duration::from_secs(240),
                "the random formulas took {:?}",
                start.elapsed()
            );
        }
    });
}

/// The time of the slowest renderer for `tex`.
fn slowest(tex: &str) -> Duration {
    all()
        .iter()
        .map(|(_, render)| {
            let start = Instant::now();
            let _ = render(DisplayMath, tex, LIBRARY_DEPTH);
            start.elapsed()
        })
        .max()
        .unwrap_or_default()
}

#[test]
fn long_flat_formulas_take_linear_time() {
    on_small_stack(|| {
        for term in [
            "a+",
            r"\alpha_1^2 ",
            r"\frac{a}{b}",
            r"x\,",
            "(a)",
            r"|x|",
            r"\mathbf{x}",
            "a&",
            r"a\\",
        ] {
            let small = slowest(&term.repeat(1_000)).max(Duration::from_millis(1));
            let large = slowest(&term.repeat(8_000));
            // 8 times the input: linear is about 8 times, quadratic 64 times.
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(
                    large < small * 24 + Duration::from_millis(200),
                    "{term}: {small:?} for 1,000 terms, {large:?} for 8,000 terms"
                );
            }
        }
    });
}

#[test]
fn currency_and_text_dollars_stay_text() {
    // The Markdown reader decides what is math. In math, a `\$` is a dollar
    // sign and a bare `$` is an error, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    let output = to_mathml(InlineMath, r"\$5", LIBRARY_DEPTH).unwrap();
    assert!(
        output.contains("<mi>$</mi>") || output.contains("<mo>$</mo>"),
        "{output}"
    );
    assert!(to_mathml(InlineMath, "5$", LIBRARY_DEPTH).is_err());
}
