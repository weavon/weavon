use std::io;

use weavon_core::{Host, Timestamp};

use crate::primitives::Primitive;
use crate::{Config, Engine, Halt, Limit, Limits};

const CATEGORIES: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \catcode`\$=3 ";

struct OneFile<'a>(&'a str);

impl Host for OneFile<'_> {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        match path {
            "self.tex" => Ok(self.0.into()),
            "wvtext.tfm" => Ok(include_bytes!("../tests/cases/wvtext.tfm").into()),
            "wvsymbol.tfm" => Ok(include_bytes!("../tests/cases/wvsymbol.tfm").into()),
            "wvextend.tfm" => Ok(include_bytes!("../tests/cases/wvextend.tfm").into()),
            "fonts.inc" => Ok(include_bytes!("../tests/cases/fonts.inc").into()),
            "setup.inc" => Ok(include_bytes!("../tests/cases/setup.inc").into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn current_time(&mut self) -> Timestamp {
        Timestamp::default()
    }
}

fn run(program: &str, limits: Limits) -> (u64, Option<Limit>) {
    let text = format!("{CATEGORIES}{program}");
    let mut host = OneFile(&text);
    let config = Config {
        limits,
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config).expect("the primitives fit in the limits");
    let mut pages = 0;
    let result = engine.push_text("self", &text).and_then(|()| {
        while engine.next_page()?.is_some() {
            pages += 1;
        }
        engine.finish()
    });
    let steps = engine.steps();
    assert!(steps <= limits.steps, "{program}: too many steps");
    assert!(pages <= steps, "{program}: pages that cost no step");
    let limit = match result {
        Err(Halt::Limit(limit)) => Some(limit),
        _ => None,
    };
    if limit == Some(Limit::Steps) {
        assert_eq!(steps, limits.steps, "{program}: an early stop");
    }
    (steps, limit)
}

/// Runs a test on a stack that is smaller than the stack of a thread, because
/// a different target can have larger frames.
fn on_a_small_stack(test: fn()) {
    let thread = std::thread::Builder::new()
        .stack_size(7 << 18)
        .spawn(test)
        .expect("the system starts a thread");
    if let Err(failure) = thread.join() {
        std::panic::resume_unwind(failure);
    }
}

fn with_steps(steps: u64) -> Limits {
    Limits {
        steps,
        ..Limits::default()
    }
}

fn small() -> Limits {
    Limits {
        steps: 1_000_000,
        input_depth: 1_000,
        pending_tokens: 40_000,
        saved_values: 1_000,
        open_blocks: 1_000,
        names: 2_000,
        live_bytes: 1 << 20,
        output_bytes: 100_000,
        problems: 100,
        ..Limits::default()
    }
}

fn programs(words: &[&str], length: u32) -> impl Iterator<Item = String> {
    let base = words.len();
    (0..=length).flat_map(move |length| {
        (0..base.pow(length)).map(move |mut number| {
            (0..length)
                .map(|_| {
                    let word = words[number % base];
                    number /= base;
                    word
                })
                .collect()
        })
    })
}

#[test]
fn each_short_program_ends_at_its_last_step() {
    const CORE: usize = 8;
    const WORDS: [&str; 15] = [
        r"\a ",
        r"\def\a{",
        r"\edef\a{",
        "}",
        r"\expandafter ",
        r"\iftrue ",
        r"\fi ",
        r"\csname ",
        "{",
        r"\input self ",
        r"\ifx\a",
        r"\else ",
        r"\scantokens{",
        r"\aftergroup ",
        r"\toks0=",
    ];
    const STEPS: u64 = 300;
    let (mut complete, mut stopped) = (0, 0);
    for program in programs(&WORDS[..CORE], 4).chain(programs(&WORDS, 3)) {
        let (steps, limit) = run(&program, with_steps(STEPS));
        match limit {
            None => {
                complete += 1;
                assert_eq!(run(&program, with_steps(steps)), (steps, None), "{program}");
                let (_, limit) = run(&program, with_steps(steps - 1));
                assert_eq!(limit, Some(Limit::Steps), "{program}");
            }
            Some(limit) => {
                stopped += 1;
                assert_eq!(limit, Limit::Steps, "{program}");
            }
        }
    }
    assert!(complete > 500 && stopped > 500, "{complete} {stopped}");
}

#[test]
fn an_endless_loop_of_each_primitive_ends() {
    on_a_small_stack(|| {
        const STARTS: [&str; 8] = [
            "",
            r"\count0=",
            r"\skip0=",
            r"\toks0=",
            r"\the",
            r"\font\x=",
            r"\edef\x{",
            r"\shipout\hbox{",
        ];
        const OPERANDS: [&str; 4] = ["", "0", "{", "=1pt "];
        let mut runs = 0;
        Primitive::try_each(|name, primitive| {
            let mode = i32::from(matches!(primitive, Primitive::PdfMode(_)));
            for (start, operand) in STARTS
                .iter()
                .flat_map(|start| OPERANDS.iter().map(move |operand| (start, operand)))
            {
                let program = format!(r"\pdfoutput={mode} \def\q{{\{name}{operand}\q}}{start}\q");
                run(&program, with_steps(5_000));
                runs += 1;
            }
            Ok::<(), Halt>(())
        })
        .expect("each run ends");
        assert!(runs > 10_000, "{runs}");
    });
}

#[test]
fn each_endless_program_stops_at_its_limit() {
    const PROGRAMS: [(&str, Limit); 26] = [
        (r"\def\a{\a}\a", Limit::Steps),
        (r"\def\a{\expandafter\a}\a", Limit::Steps),
        (r"\def\a{\afterassignment\a\count0=1 }\a", Limit::Steps),
        (r"\def\a{\uppercase{\a}}\a", Limit::Steps),
        (r"\def\a#1{\a{#1}}\a x", Limit::Steps),
        (r"\def\a{\pdfprimitive\a}\a", Limit::Steps),
        (r"\def\a{\iftrue\expandafter\a\fi}\a", Limit::Steps),
        (r"\def\a{\a\a}\a", Limit::InputDepth),
        (r"\input self ", Limit::InputDepth),
        (r"\def\a{\scantokens{\a x}}\a", Limit::InputDepth),
        (r"\def\a{x\a}\edef\b{\a}", Limit::PendingTokens),
        (r"\def\a{x\a}\csname\a", Limit::PendingTokens),
        (r"\def\a{x\a}\input \a", Limit::PendingTokens),
        (r"\def\a{\aftergroup x\a}{\a", Limit::PendingTokens),
        (r"\pdfoutput=1 \def\a{\pdfliteral{\a}}\a", Limit::InputDepth),
        (
            r"\def\a{1pt \a}\parshape 2000000000 \a",
            Limit::PendingTokens,
        ),
        (r"\def\a{\iftrue\a}\a", Limit::OpenBlocks),
        (r"\def\a{\begingroup\a}\a", Limit::OpenBlocks),
        (r"\def\a{\csname\a}\a", Limit::Nesting),
        (r"\def\a{\count\a}\a", Limit::Nesting),
        (r"\def\a{(\a}\count0=\numexpr\a", Limit::Nesting),
        (r"\def\a{\ifnum\a}\a", Limit::Nesting),
        (r"\def\a{\undefined\a}\a", Limit::Problems),
        (r"\def\a{\message{x}\a}\a", Limit::OutputBytes),
        (
            r"\pdfoutput=1 \def\a{\immediate\pdfobj{x}\a}\a",
            Limit::OutputBytes,
        ),
        (
            r"\pdfoutput=1 \def\a{\setbox0\hbox{}\pdfxform0 \a}\a",
            Limit::LiveBytes,
        ),
    ];
    for (program, limit) in PROGRAMS {
        assert_eq!(run(program, small()).1, Some(limit), "{program}");
    }
    let next_name = r"\advance\count1 1 \expandafter\edef\csname\the\count1\endcsname";
    let doubled = r"\def\b{xxxxxxxx}\edef\b{\b\b\b\b}\edef\b{\b\b\b\b}\edef\b{\b\b\b\b}";
    let long = "x".repeat(20_000);
    for (program, limit) in [
        (format!(r"\def\a{{{next_name}{{}}\a}}\a"), Limit::Names),
        (
            format!(r"{{\def\a{{{next_name}{{}}\a}}\a"),
            Limit::SavedValues,
        ),
        (
            format!(r"{doubled}\def\a{{{next_name}{{\b}}\a}}\a"),
            Limit::LiveBytes,
        ),
        (
            format!("\\input self\n%{}", "x".repeat(100_000)),
            Limit::LiveBytes,
        ),
        (
            format!(r"\let\{long}\relax\message{{\{long}\{long}}}"),
            Limit::PendingTokens,
        ),
        (
            format!(r"\def\a{{\{long}\{long}}}\show\a"),
            Limit::PendingTokens,
        ),
    ] {
        assert_eq!(run(&program, small()).1, Some(limit), "{program:.80}");
    }
    let limits = Limits {
        deadline: Some(std::time::Instant::now()),
        ..small()
    };
    assert_eq!(run(r"\def\a{\a}\a", limits).1, Some(Limit::Deadline));
}

#[test]
fn the_default_nesting_is_safe_on_the_stack_of_a_thread() {
    on_a_small_stack(|| {
        for program in [
            r"\def\a{\csname\a}\a",
            r"\def\a{\count\a}\a",
            r"\def\a{(\a}\count0=\numexpr\a",
            r"\def\a{1pt plus\glueexpr\a}\skip0=\a",
            r"\def\a{\ifnum\a}\a",
            r"\def\a{\expanded{\a}}\edef\b{\a}",
            r"\def\a{\pdfstrcmp{\a}}\a",
            r"\def\a{\pdfmatch{\a}}\a",
            r"\def\a{\pdfmatch{a}{\a}}\a",
            r"\def\a{\pdflastmatch\a}\a",
            r"\def\a{\pdfmdfivesum{\a}}\a",
            r"\def\a{\leftmarginkern\a}\a",
            r"\def\a{\fontdimen\a}\dimen0=\a",
            r"\def\a{\pdfcolorstackinit{\a}}\a",
            r"\def\a{\pdfximagebbox\a}\a",
            r"\def\a{\pdfuniformdeviate\a}\a",
            r"\def\a{\pdfpageref\a}\a",
            r"\def\a{\pdffiledump{\a}}\a",
        ] {
            let (_, limit) = run(program, Limits::default());
            assert_eq!(limit, Some(Limit::Nesting), "{program}");
        }
    });
}

fn nested_boxes(body: &str, levels: usize) -> String {
    format!(
        r"\pdfoutput=1 \input fonts.inc \def\x{{#}}\def\a{{\setbox0{body}\advance\count1 1
          \ifnum\count1<{levels} \expandafter\a\fi}}\a\showbox0 \shipout\box0 "
    )
}

#[test]
fn the_default_nesting_of_boxes_is_safe_on_the_stack_of_a_thread() {
    on_a_small_stack(|| {
        let most = Limits::default().box_nesting;
        for (body, lists) in [
            (r"\hbox{\box0}", 1),
            (r"\vbox{\box0}", 1),
            (r"\vbox{\moveright1pt\box0}", 1),
            (r"\hbox{\cleaders\box0\hskip3pt}", 1),
            (r"\vbox{\insert3{\box0}}", 2),
            (r"\hbox{\vadjust{\box0}}", 2),
            (r"\hbox{$\box0$}", 2),
            (r"\hbox{$\left(\box0\right)^{\box0}$}", 4),
            (r"\vbox{\halign{#\cr\box0\cr}}", 4),
            (r"\hbox{\pdfxform0 \pdfrefxform\pdflastxform}", 2),
        ] {
            let levels = most / lists - 1;
            let program = nested_boxes(body, levels);
            assert_eq!(run(&program, Limits::default()).1, None, "{body}");
            let (_, limit) = run(&nested_boxes(body, 5 * most), Limits::default());
            assert_eq!(limit, Some(Limit::BoxNesting), "{body}");
        }
        let formula = |body: &str, levels: usize| {
            format!(
                r"\input fonts.inc \def\b{{\ifnum\count1<{levels} \global\advance\count1 1 \a\fi x}}\def\a{{{body}}}
              \setbox0\hbox{{$\b$}}\global\count1=0 \setbox0\hbox{{$\displaystyle\b$}}\global\count1=0 $$\b\eqno\global\count1=0 \b$$"
            )
        };
        for body in [
            r"{\b}",
            r"x^{\b}",
            r"x_{\b}",
            r"\left(\b\right)",
            r"\sqrt{\b}",
            r"\hat{\b}",
            r"\overline{\b}",
            r"\mathop{\b}\limits",
            r"{\b\over\b}",
            r"\mathchoice{\b}{\b}{\b}{\b}",
            r"\vcenter{\hbox{$\b$}}",
            r"\hbox{$\b$}",
            r"\vcenter{\halign{##\cr$\b$\cr}}",
            r"\discretionary{\hbox{$\b$}}{}{}",
        ] {
            let too_deep = Some(Limit::BoxNesting);
            let limit = |levels| run(&formula(body, levels), Limits::default()).1;
            assert_eq!(limit(5 * most), too_deep, "{body}");
            for lists in 1..8 {
                let found = limit(most / lists - 1);
                assert!(found.is_none() || found == too_deep, "{body}: {found:?}");
            }
            assert_eq!(limit(most / 8 - 1), None, "{body}");
        }
    });
}

#[test]
fn a_long_expandafter_chain_runs_with_no_nesting() {
    let chain = r"\expandafter".repeat(100_000);
    let program = format!(r"\def\a{{\b}}\def\b{{x}}{chain}\a\a");
    let limits = Limits {
        nesting: 1,
        ..Limits::default()
    };
    assert_eq!(run(&program, limits).1, None);
}

#[test]
fn a_program_that_does_not_close_its_blocks_ends() {
    for program in [
        r"\iftrue x",
        r"\iffalse x",
        "{x",
        r"\def\a{x",
        r"\edef\a{x",
        "$x",
    ] {
        assert_eq!(run(program, small()).1, None, "{program}");
    }
}

#[test]
fn a_walk_over_the_input_pays_for_each_level() {
    let steps_at = |depth: u32| {
        let walks = r"\endinput".repeat(100);
        let program = format!(
            r"\def\b{{{walks}\end}}\def\a{{\advance\count1 1
              \ifnum\count1<{depth} \else\expandafter\b\fi\a\relax}}\a"
        );
        let (steps, limit) = run(&program, small());
        assert_eq!(limit, None);
        steps
    };
    assert!(steps_at(900) - steps_at(1) > 100 * 890);
}

#[test]
fn the_text_of_a_token_pays_for_each_character() {
    let steps_with = |length: usize| {
        let name = "x".repeat(length);
        let texts = r"\setbox0\hbox{\pdfstrcmp{\a}{\a}}".repeat(100);
        let (steps, limit) = run(
            &format!(r"\let\{name}\relax\def\a{{\{name}}}{texts}"),
            Limits::default(),
        );
        assert_eq!(limit, None);
        steps
    };
    assert!(steps_with(1_000) - steps_with(1) > 200 * 990);
}
