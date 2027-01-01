//! Tests that the steps of the parser grow with the size of the input.

use weavon_ast::{Block, Inline};
use weavon_core::Context;

use crate::parse::{COPIED_LINE_BYTES, Cold, RETURNED_BLOCKS, new_parser};
use crate::tests::options;

/// The parser steps for each construct repeated: four times the input
/// takes at most five times the steps.
#[test]
fn repeated_constructs_take_linear_steps() {
    for unit in LINEAR_UNITS {
        let steps = |n: usize| {
            let mut context = Context::pure();
            let input = wrap_unit(unit, n);
            let mut parser = new_parser(&input, options("latex+raw_tex").extensions, &mut context)
                .expect("parser");
            let _ = Cold(&mut parser).document();
            Cold(&mut parser).steps()
        };
        let (small, large) = (steps(1_000).max(1), steps(4_000));
        assert!(large <= small * 5, "{unit:?}: {small} steps, then {large}");
    }
}

const LINEAR_UNITS: &[&str] = &[
    "\\emph{x} ",
    "{a}",
    "\\item x\n",
    "a & b \\\\\n",
    "\\verb|x| ",
    "\\verb|x ",
    "$x$ ",
    "\\begin{quote}x\\end{quote}\n",
    "\\begin{zz",
    "\\section{x}\n",
    "\\label{x} ",
    "`` x ",
    "\\cite[p]{k} ",
    "\\newcommand{\\x}{y}\\x ",
    "\\foo{a}[b] ",
    "\\begin{verbatim}",
    "x\n\n",
    "{\\begin{quote}x\\end{quote}} y ",
    "{a\n\n",
    "{x ",
    "\\emph{{x}} ",
    "\\cites{a}[p]{b} ",
    "\\cites[",
    "\\cites{a}[",
    "\\mbox{x y} ",
    "\\iffalse ",
    "\\iftrue a\\fi ",
    "\\iffalse a\\else b\\fi ",
    "\\newif\\iffoo \\footrue\\iffoo y\\fi ",
    "\\enquote{x} ",
    "\\char65 ",
    "\\begin{itemize}\\item x}\\end{itemize}\n",
    "\\begin{tabular}{l}a & b\\end{tabular}\n",
    "\\begin{tabular}{l}a \\end{x} b\\\\\\end{tabular}\n",
    "\\begin{zz} & x \\\\\n",
    "\\documentclass{a}",
    "MISSING ARGUMENTS",
    "LETTER ARGUMENTS",
    "VERB DELIMITERS",
    "IF WITHOUT FI",
    "SCOPED FLAGS",
    "\\texttt{a--b} ",
    "\\footnote [x] [y]{z} ",
    "\\begin{enumerate}\\setcounter{enumi}{3}\\item x\\end{enumerate}\n",
    "\\begin{itemize}\n\\end{itemize}\n",
    "{{x}} ",
    "{\\def\\x{a}}\\x ",
    "\\'{\\emph{e}} ",
    "a\\newline b ",
    "\\section{x",
    "\\foo[unclosed ",
    "\\mintinline{c}|unclosed ",
    "\\MakeUppercase{\\MakeLowercase{Two words}} ",
    "\\begin{alltt}a b\\end{alltt}",
    "MISSING DELIMITER",
    "LONG OPTIONS",
    "OPEN OPTIONS OF A MACRO",
    "OPEN OPTIONS AND GROUPS OF A MACRO",
    "{$$a} ",
    "\\cites(a{b)c}d){e} ",
    "\\iftrue \\cite[a]\\else ]\\fi {k} ",
    "OPEN OPTIONS IN A BRANCH",
    "OPEN MATH BEFORE A MACRO",
    "OPEN OPTIONS AFTER A MACRO",
    "GROUPS WITHOUT THEIR DELIMITER",
    "ABSENT DELIMITERS AFTER A CONDITIONAL",
    "\\foo[a \\iffalse ]\\fi b ",
    "FLAGS IN OPEN OPTIONS",
    "NEW FLAGS",
    "NEW FLAGS OF A MACRO",
    "OPTIONS WITH AN OPEN CONDITIONAL",
    "OPEN OPTIONS WITH AN OPEN CONDITIONAL",
    "OPTIONS BEFORE ONE FI",
    "OPTIONS BEFORE A VERB COMMAND",
    "CONDITIONALS BEFORE A VERB COMMAND",
    "CONDITIONALS OF TWO MACROS BEFORE ONE FI",
    "CONDITIONALS OF A MACRO WITHOUT FI",
    "CHANGES OF A CONDITIONAL MACRO",
    "NESTED CONDITIONALS IN AN OPTION",
];

fn new_flags(n: usize) -> String {
    (0..n)
        .map(|i| {
            let name: String = format!("{i:04}")
                .bytes()
                .map(|digit| char::from(digit - b'0' + b'a'))
                .collect();
            format!("\\newif\\if{name}\\if{name} a\\else b\\fi ")
        })
        .collect()
}

fn wrap_unit(unit: &str, n: usize) -> String {
    match unit {
        "\\item x\n" => format!("\\begin{{itemize}}{}\\end{{itemize}}", unit.repeat(n)),
        "a & b \\\\\n" | "\\begin{zz} & x \\\\\n" => {
            format!("\\begin{{tabular}}{{ll}}{}\\end{{tabular}}", unit.repeat(n))
        }
        "MISSING ARGUMENTS" => format!("\\newcommand{{\\x}}[100000]{{a}}{}", "\\x ".repeat(n)),
        "MISSING DELIMITER" => format!("\\def\\x#1:::::!{{#1}}{}", "\\x :::::".repeat(n)),
        "LETTER ARGUMENTS" => format!("\\newcommand{{\\x}}[{n}]{{#1}}\\x {}", "a".repeat(n)),
        "VERB DELIMITERS" => (0..n)
            .filter_map(|i| char::from_u32(0xe000 + u32::try_from(i).unwrap_or(0)))
            .map(|delimiter| format!("\\verb{delimiter}x "))
            .collect(),
        "IF WITHOUT FI" => format!("\\def\\a{{{}}}\\a", "\\iftrue ".repeat(n)),
        "SCOPED FLAGS" => format!("\\newif\\iffoo{}", "{\\footrue}".repeat(n)),
        "LONG OPTIONS" => {
            let option = format!("[{}]", "a~".repeat(140));
            format!("\\cite{}{{k}}", option.repeat(n / 20))
        }
        "OPEN OPTIONS IN A BRANCH" => {
            let conditional = "\\iftrue \\foo[a \\else ]\\fi ";
            format!("\\iftrue {}\\else ]\\fi", conditional.repeat(n))
        }
        "OPEN MATH BEFORE A MACRO" => format!("\\def\\x{{y}}{}", "{$$\\x a} ".repeat(n)),
        "OPEN OPTIONS AFTER A MACRO" => {
            format!("\\newcommand{{\\x}}[1][o]{{#1}}{}", "\\x[a ".repeat(n))
        }
        "GROUPS WITHOUT THEIR DELIMITER" => {
            format!("\\def\\x#1.{{#1}}{}", "\\x{r} ".repeat(n))
        }
        "ABSENT DELIMITERS AFTER A CONDITIONAL" => {
            format!("\\def\\x#1.{{#1}}\\iftrue a\\fi {}", "\\x r ".repeat(n))
        }
        "FLAGS IN OPEN OPTIONS" => {
            let toggles = "\\qtrue\\foo[a \\ifq b\\fi \\qfalse ".repeat(n);
            format!("\\newif\\ifq {toggles}")
        }
        "NEW FLAGS" => new_flags(n),
        "NEW FLAGS OF A MACRO" => format!("\\def\\m{{{}}}\\m", new_flags(n)),
        "OPTIONS WITH AN OPEN CONDITIONAL" => {
            let option = "\\foo[\\t \\iffalse ]\\fi a]b ";
            format!("\\def\\t{{\\iffalse}}{}", option.repeat(n))
        }
        "OPEN OPTIONS WITH AN OPEN CONDITIONAL" => {
            format!("\\def\\t{{\\iffalse}}{}", "\\foo[\\t a ".repeat(n))
        }
        "OPTIONS BEFORE ONE FI" => {
            format!("\\def\\t{{\\iftrue}}{}\\fi", "\\foo[\\t a]b ".repeat(n))
        }
        "OPTIONS BEFORE A VERB COMMAND" => {
            let options = "\\foo[\\t a] ".repeat(n);
            format!("\\def\\t{{\\iftrue}}{options}\\verb|x| \\fi")
        }
        "CONDITIONALS BEFORE A VERB COMMAND" => {
            format!("\\def\\t{{\\iftrue}}{}\\verb|x| \\fi", "\\t ".repeat(n))
        }
        "CONDITIONALS OF TWO MACROS BEFORE ONE FI" => {
            let words = "\\t \\u ".repeat(n);
            format!("\\def\\t{{\\iffalse}}\\def\\u{{x\\iffalse}}{words}\\fi")
        }
        "CONDITIONALS OF A MACRO WITHOUT FI" => {
            let words = "\\t a ".repeat(n);
            format!("\\def\\t{{\\iffalse}}\\def\\m{{{words}}}\\m \\fi")
        }
        "CHANGES OF A CONDITIONAL MACRO" => {
            let changes = "{\\let\\t\\iffalse \\iffalse \\t a\\fi}\\t ".repeat(n);
            format!("\\def\\t{{x}}{changes}")
        }
        "NESTED CONDITIONALS IN AN OPTION" => {
            let (words, ends) = ("\\iftrue ".repeat(n), "\\fi ".repeat(n));
            format!("\\def\\m{{\\cite[{words}a{ends}]{{k}}}}\\m")
        }
        "OPEN OPTIONS OF A MACRO" => {
            format!("\\def\\m{{{}}}\\m", "\\textfrench[a ".repeat(n))
        }
        "OPEN OPTIONS AND GROUPS OF A MACRO" => {
            format!("\\def\\m{{{}}}\\m", "\\textfrench[{a}[ ".repeat(n))
        }
        _ => unit.repeat(n),
    }
}

/// Nested whole groups in an argument: four times the depth takes at
/// most five times the steps (the group ends are found once).
#[test]
fn nested_whole_groups_take_linear_steps() {
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(|| {
            let steps = |n: usize| {
                let mut context = Context::pure();
                context.limits.max_nesting_depth = 100_000;
                let input = format!("\\emph{{{}x{}}}", "{".repeat(n), "}".repeat(n));
                let mut parser =
                    new_parser(&input, options("latex").extensions, &mut context).expect("parser");
                let _ = Cold(&mut parser).document();
                Cold(&mut parser).steps()
            };
            let (small, large) = (steps(500).max(1), steps(2_000));
            assert!(large <= small * 5, "{small} steps, then {large}");
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

/// Boxes in boxes: four times the depth takes at most five times the steps,
/// also when each box holds a macro, a blank line, or a block.
#[test]
fn nested_boxes_take_linear_steps() {
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(|| {
            for (open, content, close) in [
                (r"\scalebox{2}{", "x", "}"),
                (r"\scalebox{2}{\textbf{x} ", "x", "}"),
                (r"\resizebox{1}{1}{", "a\n\nb", "}"),
                (r"\scalebox{2}{", r"\begin{tabular}{l}x\end{tabular}", "}"),
                (r"\scalebox{2}{\x ", "x", "}"),
                ("\\scalebox{2}{a\n\nb ", "x", "}"),
                (r"\scalebox{2}{\begin{tabular}{l}x\end{tabular}", "x", "}"),
                (r"\scalebox{2}{", "x", r"\begin{tabular}{l}x\end{tabular}}"),
                ("\\scalebox{2}{a\n\nb ", "x", "\\par }"),
            ] {
                let steps = |n: usize| {
                    let mut context = Context::pure();
                    context.limits.max_nesting_depth = 100_000;
                    let input = format!(
                        "\\newcommand{{\\x}}{{y}}{}{content}{}",
                        open.repeat(n),
                        close.repeat(n)
                    );
                    let mut parser = new_parser(&input, options("latex").extensions, &mut context)
                        .expect("parser");
                    let blocks = Cold(&mut parser).document();
                    assert!(blocks.is_ok(), "{open}{content}{close}: {blocks:?}");
                    Cold(&mut parser).steps()
                };
                let (small, large) = (steps(500).max(1), steps(2_000));
                assert!(
                    large <= small * 5,
                    "{open}{content}{close}: {small} steps, then {large}"
                );
            }
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

/// Commands in commands that each hold a table before or after the inner one:
/// the blocks are those of the tables and the text in a row. Four times the
/// depth gives at most five times the summed lengths of the returned block
/// vectors, and at most five times the bytes copied to error messages.
#[test]
fn blocks_in_nested_commands_take_linear_work() {
    fn read(input: &str) -> (Vec<Block>, [usize; 2]) {
        let mut context = Context::pure();
        context.limits.max_nesting_depth = 100_000;
        let mut parser =
            new_parser(input, options("latex").extensions, &mut context).expect("parser");
        let work = || [RETURNED_BLOCKS.get(), COPIED_LINE_BYTES.get()];
        let before = work();
        let blocks = Cold(&mut parser).document().expect("document");
        let after = work();
        (blocks, [after[0] - before[0], after[1] - before[1]])
    }
    let table = |i: usize| format!("\\begin{{tabular}}{{l}}{i}\\end{{tabular}}");
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(move || {
            for (open, close) in [
                (r"\scalebox{2}{", "}"),
                (r"\resizebox{1}{1}{", "}"),
                (r"\rotatebox{1}{", "}"),
                (r"\parbox{1cm}{", "}"),
                (r"\mbox{", "}"),
                ("{", "}"),
                (r"\begin{sloppypar}", r"\end{sloppypar}"),
                (r"\begin{otherlanguage}{zz}", r"\end{otherlanguage}"),
            ] {
                for tables_first in [true, false] {
                    let work = |n: usize| {
                        let tables: Vec<String> = (0..n).map(table).collect();
                        let (nested, flat) = if tables_first {
                            let opened: String = tables
                                .iter()
                                .map(|table| format!("{open}{table}"))
                                .collect();
                            (
                                format!("{opened}é🙂{}", close.repeat(n)),
                                format!("{}\n\né🙂", tables.concat()),
                            )
                        } else {
                            let closed: String = tables
                                .iter()
                                .map(|table| format!("{table}{close}"))
                                .collect();
                            (
                                format!("{}é🙂{closed}", open.repeat(n)),
                                format!("é🙂\n\n{}", tables.concat()),
                            )
                        };
                        let (blocks, work) = read(&nested);
                        assert_eq!(blocks.len(), n + 1, "{open}");
                        assert!(blocks == read(&flat).0, "{open} at depth {n}");
                        work
                    };
                    let (small, large) = (work(500), work(2_000));
                    assert!(
                        large[0] <= small[0] * 5 && large[1] <= small[1] * 5,
                        "{open} with tables_first={tables_first}: \
                         {small:?} blocks and bytes, then {large:?}"
                    );
                }
            }
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

#[test]
fn open_math_in_nested_groups_takes_linear_steps() {
    std::thread::Builder::new()
        .stack_size(512 * 1024 * 1024)
        .spawn(|| {
            for (macros, start) in [
                ("", "{$$"),
                ("\\def\\x{y}", "{$$\\x"),
                ("\\def\\x#1.{y}", "{$$\\x$."),
            ] {
                let steps = |n: usize| {
                    let mut context = Context::pure();
                    context.limits.max_nesting_depth = 100_000;
                    let input = format!(
                        "{macros}{}{}{}",
                        start.repeat(n),
                        "~".repeat(4 * n),
                        "}".repeat(n)
                    );
                    let mut parser = new_parser(&input, options("latex").extensions, &mut context)
                        .expect("parser");
                    let blocks = Cold(&mut parser).document();
                    assert!(blocks.is_ok(), "{start}: {blocks:?}");
                    Cold(&mut parser).steps()
                };
                let (small, large) = (steps(500).max(1), steps(2_000));
                assert!(large <= small * 5, "{start}: {small} steps, then {large}");
            }
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

/// A paragraph of links whose macro opens a group that an inner macro
/// closes: each link gives its text, and four times the links takes at
/// most five times the steps.
#[test]
fn links_with_macro_closed_groups_take_linear_steps() {
    const MACROS: &str = "\\providecommand\\href[0]{\\begingroup \\hrefa}\\providecommand\\hrefa[1]{\\hrefb}\\providecommand\\hrefb[1]{\\endgroup#1}\n";
    for native in [false, true] {
        let steps = |n: usize| {
            let links: Vec<String> = (0..n)
                .map(|i| format!("a \\href{{u{i}}}{{t{i}}} b"))
                .collect();
            let input = format!("{MACROS}{}\n", links.join(" "));
            let mut context = Context::pure();
            let mut parser =
                new_parser(&input, options("latex").extensions, &mut context).expect("parser");
            parser.native_features = native;
            let blocks = Cold(&mut parser).document().expect("document");
            let mut text = Vec::new();
            for i in 0..n {
                if i > 0 {
                    text.push(Inline::Space);
                }
                text.extend([
                    Inline::Str("a".into()),
                    Inline::Space,
                    Inline::Str(format!("t{i}").into()),
                    Inline::Space,
                    Inline::Str("b".into()),
                ]);
            }
            assert_eq!(blocks, vec![Block::Para(text)], "native={native} n={n}");
            Cold(&mut parser).steps()
        };
        let (small, large) = (steps(1_000).max(1), steps(4_000));
        assert!(
            large <= small * 5,
            "native={native}: {small} steps, then {large}"
        );
    }
}

#[test]
fn unclosed_verbatim_reports_exact_line_without_building_line_offsets() {
    let input = format!("\\begin{{lstlisting}}\n{}", "a b\n".repeat(4_000));
    let mut context = Context::pure();
    let mut parser =
        new_parser(&input, weavon_core::Extensions::default(), &mut context).expect("parser");
    let err = Cold(&mut parser).document().expect_err("unclosed");
    assert_eq!(
        err,
        crate::parse::Stop::Unexpected(
            "Error at (line 4002, column 2):\nunexpected end of input\nexpecting \\end{lstlisting}\n\n ^"
                .into()
        )
    );
    assert!(parser.line_offsets.get().is_none());
}

#[test]
fn cancelled_error_formatting_returns_late_without_caching_partial_offsets() {
    let input = "a b\n".repeat(10_000);
    let token = weavon_core::CancelToken::new();
    let mut context = Context::pure();
    context.set_cancel_token(Some(token.clone()));
    let parser =
        new_parser(&input, weavon_core::Extensions::default(), &mut context).expect("parser");
    token.cancel();
    assert_eq!(
        parser.ends_inside("unexpected end of input"),
        Err(crate::parse::Stop::Late)
    );
    assert_eq!(
        parser.error_at_position(1, 1, "boom"),
        crate::parse::Stop::Late
    );
    assert!(parser.line_offsets.get().is_none());
}

#[test]
fn sources_without_trailing_newline_stop_when_cancelled() {
    let input = format!("\\foo{}[a]", "%\n".repeat(20_000));
    let token = weavon_core::CancelToken::new();
    token.cancel();
    let mut context = Context::pure();
    context.set_cancel_token(Some(token));
    let err = crate::read(
        &weavon_core::Sources::from_text(input),
        &weavon_core::ReaderOptions::default(),
        &mut context,
    )
    .expect_err("cancelled");
    assert_eq!(err, weavon_core::Error::Cancelled);

    let mut ok_context = Context::pure();
    let doc = crate::read(
        &weavon_core::Sources::from_text(format!("\\foo{}[a]", "%\n".repeat(100))),
        &options("latex"),
        &mut ok_context,
    )
    .expect("ok");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![Inline::Str("[a]".into())])]
    );
}

#[test]
fn cancelled_tabular_and_open_conditional_option_stop_without_returning_ok() {
    let tabular = format!(
        "\\begin{{tabular}}{{l}}{}\\end{{tabular}}",
        "a ".repeat(16_384)
    );
    let token = weavon_core::CancelToken::new();
    token.cancel();
    let mut context = Context::pure();
    context.set_cancel_token(Some(token));
    let err = crate::read(
        &weavon_core::Sources::from_text(&tabular),
        &options("latex"),
        &mut context,
    )
    .expect_err("cancelled tabular");
    assert_eq!(err, weavon_core::Error::Cancelled);

    let mut expired = Context::pure();
    expired.set_deadline(Some(std::time::Instant::now()));
    let err = crate::read(
        &weavon_core::Sources::from_text(&tabular),
        &options("latex"),
        &mut expired,
    )
    .expect_err("expired tabular");
    assert_eq!(err, weavon_core::Error::Timeout);

    let mut ok_ctx = Context::pure();
    let doc = crate::read(
        &weavon_core::Sources::from_text(format!(
            "\\begin{{tabular}}{{l}}{}\\end{{tabular}}",
            "a ".repeat(64)
        )),
        &options("latex"),
        &mut ok_ctx,
    )
    .expect("tabular ok");
    assert_eq!(doc.blocks.len(), 1);

    let open_opt = format!("\\foo[{}]\\fi", "\\iftrue ".repeat(2_048));
    let token = weavon_core::CancelToken::new();
    token.cancel();
    let mut opt_ctx = Context::pure();
    opt_ctx.set_cancel_token(Some(token));
    let err = crate::read(
        &weavon_core::Sources::from_text(&open_opt),
        &options("latex"),
        &mut opt_ctx,
    )
    .expect_err("cancelled open option");
    assert_eq!(err, weavon_core::Error::Cancelled);

    let mut ok_opt_ctx = Context::pure();
    let doc = crate::read(
        &weavon_core::Sources::from_text(&open_opt),
        &options("latex"),
        &mut ok_opt_ctx,
    )
    .expect("open option ok");
    assert!(doc.blocks.is_empty());
}

#[test]
fn unclosed_option_closes_table_avoids_doubling_over_allocation_and_stops_when_cancelled() {
    use weavon_latex_reader_core::parse::{Conditionals, DEADLINE_STEPS, PLAIN_SCANS};

    let input = format!("\\foo[{}", "a.".repeat(2 * DEADLINE_STEPS));
    let mut context = Context::pure();
    let parser = new_parser(&input, options("latex").extensions, &mut context).expect("parser");
    assert_eq!(parser.option_end_ahead(1), None);
    assert!(
        parser.closes.input_capacity(Conditionals::Evaluated) <= parser.tokens.len() + 1,
        "closes table over-allocated {} for {} tokens",
        parser.closes.input_capacity(Conditionals::Evaluated),
        parser.tokens.len()
    );

    let token = weavon_core::CancelToken::new();
    let mut cancel_ctx = Context::pure();
    cancel_ctx.set_cancel_token(Some(token.clone()));
    let parser = new_parser(&input, options("latex").extensions, &mut cancel_ctx).expect("parser");
    token.cancel();
    assert_eq!(parser.option_end_ahead(1), None);
    assert!(parser.late.get());
    assert_eq!(parser.closes.input_capacity(Conditionals::Evaluated), 0);

    let err = crate::read(
        &weavon_core::Sources::from_text(&input),
        &options("latex"),
        &mut cancel_ctx,
    )
    .expect_err("cancelled unclosed option");
    assert_eq!(err, weavon_core::Error::Cancelled);

    let mut expired = Context::pure();
    expired.set_deadline(Some(std::time::Instant::now()));
    let err = crate::read(
        &weavon_core::Sources::from_text(&input),
        &options("latex"),
        &mut expired,
    )
    .expect_err("expired unclosed option");
    assert_eq!(err, weavon_core::Error::Timeout);

    let mixed = format!(
        "\\foo[{}{{a]b}}\\iffalse ]\\fi {}]tail",
        "a.".repeat(DEADLINE_STEPS),
        "a.".repeat(DEADLINE_STEPS)
    );
    let mut fast_ctx = Context::pure();
    let fast_doc = crate::read(
        &weavon_core::Sources::from_text(&mixed),
        &options("latex"),
        &mut fast_ctx,
    )
    .expect("fast scan");
    PLAIN_SCANS.set(true);
    let mut plain_ctx = Context::pure();
    let plain_doc = crate::read(
        &weavon_core::Sources::from_text(&mixed),
        &options("latex"),
        &mut plain_ctx,
    )
    .expect("plain scan");
    PLAIN_SCANS.set(false);
    assert_eq!(fast_doc.blocks, plain_doc.blocks);
    assert_eq!(
        fast_doc.blocks,
        vec![Block::Para(vec![Inline::Str("tail".into())])]
    );
}
