//! Checks the limits of the engine and the range of its clock.

use std::io;
use std::time::{Duration, Instant};

use weavon_core::{CancelToken, Host, Timestamp};
use weavon_tex::{Config, Drawing, Engine, Halt, Item, Limit, Limits, Segment};

const CATEGORIES: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 ";

#[derive(Default)]
struct EmptyHost {
    time: Timestamp,
    reads: u64,
}

impl Host for EmptyHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        self.reads += 1;
        match path {
            "ex.tfm" => Ok(include_bytes!("cases/wvextend.tfm").into()),
            path if path.ends_with(".tfm") => Ok(include_bytes!("cases/wvtext.tfm").into()),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn current_time(&mut self) -> Timestamp {
        self.time
    }
}

fn engine(host: &mut EmptyHost, limits: Limits) -> Result<Engine<'_>, Halt> {
    let config = Config {
        limits,
        ..Config::default()
    };
    Engine::new(host, config)
}

fn run(engine: &mut Engine, program: &str) -> Result<String, Halt> {
    engine.push_text("test", format!("{CATEGORIES}{program}"))?;
    engine.run_text()
}

fn result(program: &str, limits: Limits) -> Result<String, Halt> {
    run(&mut engine(&mut EmptyHost::default(), limits)?, program)
}

fn steps(program: &str) -> Result<u64, Halt> {
    let mut host = EmptyHost::default();
    let mut engine = engine(&mut host, Limits::default())?;
    run(&mut engine, program)?;
    Ok(engine.steps())
}

#[test]
fn the_values_of_a_program_count_as_live_bytes() {
    let limits = Limits {
        live_bytes: 1 << 17,
        ..Limits::default()
    };
    let loop_over = |body: &str| format!(r"\def\a{{{body}\a}}\a");
    let register = r"\advance\count255 256 \ifnum\count255>32767 \end\fi";
    for program in [
        loop_over(r"\catcode\count255=11 \advance\count255 256 \ifnum\count255>1114111 \end\fi"),
        loop_over(r"\lccode\count255=11 \advance\count255 256 \ifnum\count255>1114111 \end\fi"),
        loop_over(&format!(r"\count\count255=\count255 {register}")),
        loop_over(&format!(r"\skip\count255=1pt {register}")),
        loop_over(&format!(r"\toks\count255={{}}{register}")),
        loop_over(&format!(r"\setbox\count255\hbox{{}}{register}")),
        r"\lccode1114111=1 \uccode1114111=1 \sfcode1114111=1 \mathcode1114111=1 \delcode1114111=1 "
            .to_owned(),
        format!(
            "{{{}",
            loop_over(r"\advance\count255 1 \dimen\count255=1pt \ifnum\count255>9999 \end\fi")
        ),
        loop_over(
            r"\advance\count255 1 \font\x=f\number\count255 \relax\ifnum\count255>2000 \end\fi",
        ),
    ] {
        assert_eq!(result(&program, Limits::default()).err(), None, "{program}");
        assert_eq!(
            result(&program, limits).err(),
            Some(Halt::Limit(Limit::LiveBytes)),
            "{program}"
        );
    }
}

#[test]
fn a_problem_pays_for_its_detail_and_keeps_only_that_text() {
    let program = |length: usize| format!(r"\def\r{{\{}\r}}\r", "a".repeat(length));
    let steps_of = |length| {
        let mut host = EmptyHost::default();
        let limits = Limits {
            problems: 110,
            ..Limits::default()
        };
        let mut engine = engine(&mut host, limits).expect("the primitives fit");
        assert_eq!(
            run(&mut engine, &program(length)),
            Err(Halt::Limit(Limit::Problems))
        );
        assert_eq!(engine.diagnostics().len(), 110);
        for diagnostic in engine.diagnostics() {
            assert!(diagnostic.detail.starts_with(r"\aaa"));
            assert_eq!(diagnostic.detail.len(), 1_000.min(length + 2));
            let kept = diagnostic.detail.capacity();
            assert!(kept <= 4_000, "{kept} bytes for the detail of one problem");
        }
        engine.steps() - length as u64
    };
    let short = steps_of(3);
    let clipped = steps_of(2_000);
    assert!(clipped - short >= 110 * 990, "{short} {clipped}");
    assert!(steps_of(200_000) - clipped < 1_000, "{clipped}");
}

#[test]
fn a_long_error_message_keeps_only_the_text_of_its_detail() {
    let mut host = EmptyHost::default();
    let mut engine = engine(&mut host, Limits::default()).expect("the primitives fit");
    run(
        &mut engine,
        &format!(r"\errmessage{{{}}}", "é".repeat(100_000)),
    )
    .expect("the run ends");
    let detail = &engine.diagnostics()[0].detail;
    assert_eq!(detail.chars().count(), 1_000);
    assert!(detail.capacity() <= 4_000, "{}", detail.capacity());
}

#[test]
fn the_text_of_a_macro_pays_for_each_byte() {
    let steps_with = |length: usize| {
        let name = "a".repeat(length);
        let shows = r"\show\x".repeat(100);
        steps(&format!(r"\def\x{{\{name}}}{shows}")).expect("the run ends") - length as u64
    };
    assert!(steps_with(5_000) - steps_with(5) >= 100 * 4_990);
    let shows_name = |length: usize| {
        let name = "a".repeat(length);
        steps(&format!(r"\def\y{{\show\{name}}}{}", r"\y".repeat(100))).expect("the run ends")
            - length as u64
    };
    assert!(shows_name(5_000) - shows_name(5) >= 100 * 4_990);
}

#[test]
fn an_error_message_pays_only_for_the_text_of_its_detail() {
    let name = "a".repeat(5_000);
    let steps_with = |count: usize| {
        let names = format!(r"\{name}").repeat(count);
        steps(&format!(r"\let\{name}\relax\errmessage{{{names}}}")).expect("the run ends")
            - (name.len() * count) as u64
    };
    let extra = steps_with(510) - steps_with(10);
    assert!(extra < 500 * 10, "{extra} steps for 500 more names");
}

#[test]
fn a_control_character_pays_for_its_three_bytes() {
    let steps_with = |ch: &str| {
        let text = ch.repeat(10_000);
        steps(&format!(r"\catcode1=12 \message{{{text}}}")).expect("the run ends")
    };
    let (letters, controls) = (steps_with("a"), steps_with("\u{1}"));
    assert!(controls - letters >= 2 * 10_000, "{letters} {controls}");
}

#[test]
fn the_name_of_a_font_pays_for_each_byte() {
    let shows_font = |length: usize| {
        let name = "f".repeat(length);
        let shows = r"\y".repeat(100);
        steps(&format!(r"\font\f={name} \def\y{{\show\f}}{shows}")).expect("the run ends")
            - length as u64
    };
    let extra = shows_font(5_000) - shows_font(5);
    assert!(extra >= 100 * 4_990, "{extra} steps for 499,500 more bytes");
}

#[test]
fn a_search_for_a_font_pays_for_the_names_that_it_compares() {
    let name = "f".repeat(6_400);
    let searches = |fonts: usize| {
        let steps_with = |count: usize| {
            let known: String = (0..fonts)
                .map(|font| format!(r"\font\x=\p{font} "))
                .collect();
            let again = r"\font\x=\p0 ".repeat(count);
            steps(&format!(r"\def\p{{{name}}}{known}{again}")).expect("the run ends")
        };
        steps_with(20) - steps_with(10)
    };
    let extra = searches(100) - searches(1);
    assert!(extra >= 10 * 99 * 100, "{extra} steps for 990 more names");
}

#[test]
fn the_name_of_an_output_file_pays_for_each_write() {
    let name = "f".repeat(64_000);
    let steps_with = |count: usize| {
        let writes = r"\immediate\write1{}".repeat(count);
        steps(&format!(r"\immediate\openout1={name} {writes}")).expect("the run ends")
    };
    let extra = steps_with(200) - steps_with(100);
    assert!(extra >= 100 * 1_000, "{extra} steps for 100 more writes");
}

#[test]
fn a_text_stops_at_the_limit_of_the_output() {
    let name = "a".repeat(5_000);
    let names = format!(r"\{name}").repeat(100);
    for (setup, show) in [
        ("", format!(r"\message{{{names}}}")),
        ("", format!(r"\immediate\write16{{{names}}}")),
        (
            r"\immediate\openout1=x ",
            format!(r"\immediate\write1{{{names}}}"),
        ),
        ("", format!(r"\showtokens{{{names}}}")),
        (&format!(r"\def\x{{{names}}}"), r"\show\x".to_owned()),
        ("", format!(r"\show\{name}")),
        (&format!(r"\font\f={name} "), r"\show\f".to_owned()),
    ] {
        let mut host = EmptyHost::default();
        let limits = Limits {
            output_bytes: 100,
            ..Limits::default()
        };
        let mut engine = engine(&mut host, limits).expect("the primitives fit");
        run(&mut engine, &format!(r"\let\{name}\relax{setup}")).expect("the setup ends");
        let before = engine.steps() + show.len() as u64;
        let result = engine
            .start_job("test", &show)
            .and_then(|()| engine.run_text());
        assert_eq!(
            result,
            Err(Halt::Limit(Limit::OutputBytes)),
            "{setup:.9}{show:.20}"
        );
        let extra = engine.steps() - before;
        assert!(extra < 1_000, "{show:.20}: {extra} steps after the input");
    }
}

#[test]
fn each_kind_of_output_counts_for_the_limit() {
    let limits = Limits {
        output_bytes: 1_000,
        ..Limits::default()
    };
    for kind in [r"\message{}", r"\immediate\openout1=x ", "x"] {
        assert_eq!(result(kind, limits).err(), None, "{kind}");
        assert_eq!(
            result(&kind.repeat(1_001), limits),
            Err(Halt::Limit(Limit::OutputBytes)),
            "{kind}"
        );
    }
}

#[test]
fn each_command_that_saves_a_value_obeys_the_limit() {
    let with_saved = |saved_values| Limits {
        saved_values,
        ..Limits::default()
    };
    let boxes: String = (1..=100)
        .map(|register| format!(r"\setbox{register}\hbox{{}}"))
        .collect();
    let copies = |command: &str| -> String {
        (1..=100)
            .map(|register| format!(r"\setbox{register}{command}0 "))
            .collect()
    };
    let paragraph = r"\hangindent=1pt \looseness=1 \hangafter=2 \parshape 1 0pt 1pt ";
    for (program, saved) in [
        (format!("{{{boxes}}}"), 100),
        (format!("{{{}}}", copies(r"\copy")), 100),
        (format!("{{{}}}", copies(r"\box")), 100),
        (format!(r"{paragraph}{{\par}}"), 4),
        (r"\def\a{\csname\number\count1\endcsname}{\a}".to_owned(), 1),
        (r"{\chardef\x=1 }".to_owned(), 1),
        (r"\font\f=a {\f}".to_owned(), 1),
    ] {
        assert_eq!(
            result(&program, with_saved(saved)).err(),
            None,
            "{program:.60}"
        );
        assert_eq!(
            result(&program, with_saved(saved - 1)).err(),
            Some(Halt::Limit(Limit::SavedValues)),
            "{program:.60}"
        );
    }
}

#[test]
fn each_file_that_the_engine_asks_for_costs_a_step() {
    const FOLDERS: usize = 500;
    for (steps, ends) in [(u64::MAX, true), (300, false)] {
        let mut host = EmptyHost::default();
        let config = Config {
            search_path: (0..FOLDERS).map(|folder| format!("d{folder}")).collect(),
            limits: Limits {
                steps,
                ..Limits::default()
            },
            ..Config::default()
        };
        let mut engine = Engine::new(&mut host, config).expect("the primitives fit");
        engine
            .push_text("test", r"\openin1=missing ")
            .expect("the input has one level");
        let result = engine.run_text();
        let taken = engine.steps();
        assert_eq!(result.is_ok(), ends);
        assert!(host.reads <= taken, "{} reads in {taken} steps", host.reads);
        if ends {
            assert_eq!(host.reads, 2 * (FOLDERS as u64 + 1));
        }
    }
}

#[test]
fn a_short_run_reads_the_deadline() {
    let limits = Limits {
        deadline: Some(Instant::now()),
        ..Limits::default()
    };
    let expired = Err(Halt::Limit(Limit::Deadline));
    for program in ["", "x"] {
        assert_eq!(result(program, limits), expired);
    }
    let limits = Limits {
        deadline: Some(Instant::now() + Duration::from_secs(2)),
        ..Limits::default()
    };
    let mut host = EmptyHost::default();
    let mut engine = engine(&mut host, limits).expect("the primitives fit");
    assert_eq!(run(&mut engine, "x"), Ok("x ".to_owned()));
    std::thread::sleep(Duration::from_secs(2));
    let next_job = engine.start_job("next", "x");
    assert_eq!(next_job.and_then(|()| engine.run_text()), expired);
}

/// Defines `\work`, which compares two macros and takes 2,000,000 steps in a
/// short time.
fn work() -> String {
    let text = "x".repeat(2_000_000);
    format!(r"\def\b{{{text}}}\def\c{{{text}}}\def\work{{\ifx\b\c\else x\fi}}")
}

#[test]
fn the_default_steps_are_sufficient_for_the_largest_paper() -> Result<(), Halt> {
    const LARGEST_PAPER: u64 = 732_565_317;
    let program = format!(
        r"{}\def\a{{\advance\count1 1 \work\ifnum\count1<375 \expandafter\a\fi}}\a",
        work()
    );
    assert!(steps(&program)? > LARGEST_PAPER);
    Ok(())
}

#[test]
fn a_loop_with_no_end_reaches_the_default_steps() {
    let first = r"\work".repeat(495);
    let program = format!(r"{}{first}\def\a{{\a}}\a", work());
    let ended = result(&program, Limits::default());
    assert_eq!(ended, Err(Halt::Limit(Limit::Steps)));
}

#[test]
fn a_deadline_or_a_cancel_stops_a_loop_with_no_end() {
    const LOOP: &str = r"\def\a{\a}\a";
    let limits = Limits {
        deadline: Some(Instant::now() + Duration::from_millis(20)),
        ..Limits::default()
    };
    assert_eq!(result(LOOP, limits), Err(Halt::Limit(Limit::Deadline)));
    let cancel = CancelToken::new();
    let config = Config {
        cancel: Some(cancel.clone()),
        ..Config::default()
    };
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        cancel.cancel();
    });
    let mut host = EmptyHost::default();
    let mut engine = Engine::new(&mut host, config).expect("the primitives fit");
    assert_eq!(run(&mut engine, LOOP), Err(Halt::Cancelled));
    other.join().expect("the other thread ends");
}

fn creation_date(unix_seconds: i64, utc_offset_minutes: i32) -> Result<String, Halt> {
    let mut host = EmptyHost {
        time: Timestamp {
            unix_seconds,
            utc_offset_minutes,
            ..Timestamp::default()
        },
        reads: 0,
    };
    run(
        &mut engine(&mut host, Limits::default())?,
        r"\pdfcreationdate\par\number\year/\number\day/%",
    )
}

#[test]
fn the_creation_date_has_the_offset_of_a_real_time_zone() {
    for (utc_offset_minutes, date) in [
        (0, "D:19700102000000Z1970/2/"),
        (330, "D:19700102053000+05'30'1970/2/"),
        (-150, "D:19700101213000-02'30'1970/1/"),
        (1_439, "D:19700102235900+23'59'1970/2/"),
        (i32::MIN, "D:19700101000100-23'59'1970/1/"),
        (i32::MAX, "D:19700102235900+23'59'1970/2/"),
    ] {
        let found = creation_date(86_400, utc_offset_minutes);
        assert_eq!(found.as_deref(), Ok(date));
    }
}

#[test]
fn the_creation_date_has_a_year_of_four_digits() {
    for (unix_seconds, utc_offset_minutes, date) in [
        (-62_167_219_200, 0, "D:00000101000000Z0/1/"),
        (-62_167_219_200, -150, "D:00001231213000-02'30'0/31/"),
        (253_402_300_799, 0, "D:99991231235959Z9999/31/"),
        (253_402_300_799, 330, "D:99990101052959+05'30'9999/1/"),
        (i64::MIN, 0, "D:00000127082952Z0/27/"),
        (i64::MIN, i32::MIN, "D:00000127082952-23'59'0/27/"),
        (i64::MAX, 0, "D:99991204153007Z9999/4/"),
        (i64::MAX, i32::MAX, "D:99991204153007+23'59'9999/4/"),
    ] {
        let found = creation_date(unix_seconds, utc_offset_minutes);
        assert_eq!(found.as_deref(), Ok(date));
    }
}

/// Returns the steps that `program` needs more after a setup of 1,200 items than
/// after a setup of 200 items.
fn steps_for_1_000_items(setup: impl Fn(usize) -> String, program: &str) -> Result<u64, Halt> {
    let cost = |items: usize| {
        let steps_of = |count: usize| steps(&format!("{}{}", setup(items), program.repeat(count)));
        Ok(steps_of(2)? - steps_of(1)?)
    };
    Ok(cost(1_200)? - cost(200)?)
}

/// Each program must cost at least `reads` steps for each more node.
#[test]
fn a_command_pays_for_each_node_that_it_reads() {
    let setup = |nodes: usize| {
        let list = r"\penalty10000".repeat(nodes);
        let [columns, spans, removals, marks, letters, words, moves] = [
            "&",
            r"\span",
            r"\unpenalty",
            r"\mark{}",
            "x",
            "x ",
            "0 0 m ",
        ]
        .map(|text| text.repeat(nodes));
        format!(
            r"\catcode`\&=4 \catcode`\$=3 \font\f=f \f \fontdimen22\f=0pt
            \def\sizes#1{{\textfont#1=\f \scriptfont#1=\f \scriptscriptfont#1=\f}}
            \sizes0\sizes1\sizes2\sizes3
            \hsize=100pt \vsize=100pt \parindent=0pt \parfillskip=0pt \tolerance=10000
            \showboxbreadth=9999 \showboxdepth=9 \deadcycles=-9999
            \output={{\setbox0\box255 }}
            \setbox1\hbox{{{list}}}\setbox2\vbox{{{list}}}
            \def\columns{{{columns}}}\def\spans{{{spans}}}\def\removals{{{removals}}}
            \def\marks{{{marks}}}\def\letters{{{letters}}}\def\words{{{words}}}
            \def\moves{{{moves}}}\def\thousands{{{nodes}000 }}\toks2={{{letters}}}"
        )
    };
    for (program, reads) in [
        (r"\setbox3\hbox{\unhcopy1}", 2),
        (r"\setbox3\hbox{x\unhcopy1}", 2),
        (r"\setbox3\vbox{\unvcopy2}", 2),
        (r"\setbox3\vtop{\unvcopy2}", 2),
        (r"\setbox4\copy2 \setbox3\vsplit4 to1pt", 3),
        (r"\setbox3\vbox{\unhcopy1\par}", 7),
        (r"\setbox3\vbox{\halign{#\cr\unhcopy1\cr}}", 3),
        (r"\setbox3\hbox{\valign{#\cr\unvcopy2\cr}}", 3),
        (r"\setbox3\vbox{\halign{#\cr\noalign{\unvcopy2}\cr}}", 4),
        (r"\setbox3\vbox{\halign{&#\cr\columns\cr}}", 20),
        (r"\setbox3\hbox{$\vcenter{\unvcopy2}$}", 2),
        (r"\setbox3\hbox{\insert3{\unvcopy2}}", 2),
        (r"\setbox3\hbox{\vadjust{\unvcopy2}}", 2),
        (r"\setbox3\hbox{\discretionary{\unhcopy1}{}{}}", 2),
        (r"\setbox3\hbox{\discretionary{\letters}{}{}}", 1),
        (r"\setbox3\vbox{\unhcopy1$$x$$}", 8),
        (r"\setbox3\vbox{$$\halign{#\cr\noalign{\unvcopy2}\cr}$$}", 4),
        (r"\setbox3\hbox{\letters}", 7),
        (r"\setbox3\hbox{$\letters$}", 6),
        (r"\setbox3\vbox{\letters\par}", 12),
        (r"\setbox3\vbox{\words\par}", 47),
        (r"\setbox3\vbox{\marks}", 4),
        (r"\marks\penalty-10000 ", 8),
        (r"\unvcopy2 \penalty-10000 ", 3),
        (r"\shipout\copy1 ", 1),
        (r"\shipout\copy2 ", 1),
        (r"\setbox3\hbox{\special{weavon:pgf:\moves}}", 6),
        (r"\shipout\hbox{\special{unknown:\moves}}", 12),
        (r"\shipout\hbox{\special{weavon:pgf:\moves}}", 15),
        (r"\showbox1 ", 16),
        (r"\leftmarginkern1 ", 1),
        (r"\pdfprotrudechars=1 \setbox3\vbox{\unhcopy1\par}", 9),
        (r"\pdfprotrudechars=2 \setbox3\vbox{\unhcopy1\par}", 13),
        (r"\immediate\write16{\pdfmatch{y}{\letters}}", 10),
        (r"\immediate\write16{\pdfmatch{\letters}{y}}", 5),
        (r"\immediate\write16{\pdfmatch{[\letters]}{y}}", 6),
        (r"\setbox3\vbox{\halign{&#\cr\spans\cr}}", 12),
        (r"\setbox3\hbox{\unhcopy1\unhcopy1\removals}", 260),
        (r"\setbox3\vbox{$$\letters$$}", 8),
        (r"{\output\expandafter{\letters}}", 2),
        (r"\edef\y{\expandafter\string\csname\letters\endcsname}", 3),
        (r"\edef\y{\romannumeral\thousands}", 2),
        (r"\edef\y{\pdfescapehex{\letters}}", 7),
        (r"\edef\y{\the\toks2}", 1),
        (r"\edef\y{\detokenize\expandafter{\letters}}", 3),
        (r"\setbox3\hbox{\scantokens\expandafter{\letters}}", 11),
    ] {
        let extra = steps_for_1_000_items(setup, program).expect("the run ends");
        assert!(
            extra >= 1_000 * reads,
            "{program}: {extra} steps for 1,000 more nodes"
        );
    }
}

/// Each program must cost at least `reads` steps for each more item.
#[test]
fn a_formula_a_word_and_a_pattern_pay_for_each_item_that_they_read() {
    let setup = |items: usize| {
        let [
            letters,
            words,
            exceptions,
            hyphens,
            accents,
            delimiters,
            choices,
        ] = [
            "x",
            "xxxxxx ",
            "yyyyyy ",
            r"\discretionary{}{}{xx}",
            r"\mathaccent768 y",
            r"\left\big y\right\big",
            "x|",
        ]
        .map(|text| text.repeat(items));
        let patterns: String = (0..items)
            .map(|item| [item / 676 % 26, item / 26 % 26, item % 26])
            .map(|letters| letters.map(|letter| char::from(b'a' + letter as u8)))
            .map(|[first, second, third]| format!("{first}1{second}{third} "))
            .collect();
        let classes: String = (1..items)
            .map(|class| format!(r"\marks{class}{{}}"))
            .collect();
        format!(
            r"\catcode`\$=3 \font\f=f \f \fontdimen22\f=0pt \font\e=ex
            \def\sizes#1#2{{\textfont#1=#2\scriptfont#1=#2\scriptscriptfont#1=#2}}
            \sizes0\f\sizes1\f\sizes2\f\sizes3\e
            \hsize=100pt \parindent=0pt \parfillskip=0pt plus1fil \tolerance=10000
            \pretolerance=-1 \hyphenchar\f=45 \skewchar\f=94 \delimiterfactor=1000
            \lefthyphenmin=1 \righthyphenmin=1 \output={{\setbox0\box255 }}
            \patterns{{x1x}}\hyphenation{{yy-yy-yy}}
            \def\big{{\delimiter768 }}
            \setbox1\hbox{{{}}}\setbox4\vbox{{{0}}}\setbox5\vbox{{\penalty-10000 {0}}}
            \setbox6\vbox{{{classes}}}\setbox6\vsplit6 to1pt \setbox7\copy4
            \count7=1000 \dimen7=999pt \count8=1000 \dimen8=999pt
            {{\pdfprotrudechars=1 \rpcode\f`x=100 \pretolerance=9999 \hsize=9999pt
            \setbox9\vbox{{{letters}\par \global\setbox9\lastbox}}}}
            \def\letters{{{letters}}}\def\others{{{letters}}}\def\words{{{words}}}
            \def\exceptions{{{exceptions}}}\def\accents{{{accents}}}
            \def\delimiters{{{delimiters}}}\def\choices{{{choices}}}
            \def\hyphens{{{hyphens}}}
            \dimen0={items}pt \dimen0=6\dimen0 \def\rule{{\vrule height\dimen0}}\def\ends#1{letters}!{{}}
            \toks1={{\patterns{{{patterns}}}}}",
            r"\penalty10000".repeat(items)
        )
    };
    for (program, reads) in [
        (r"\setbox3\hbox{$\hbox{\unhcopy1}\over x$}", 4),
        (r"\setbox3\hbox{$\left.\letters\right.$}", 6),
        (r"\setbox3\hbox{$\left.\letters\over x\right.$}", 7),
        (r"\setbox3\hbox{$\mathchoice{}{\letters}{}{}$}", 6),
        (r"\setbox3\hbox{$\accents$}", 22),
        (r"\setbox3\hbox{$\delimiters$}", 41),
        (r"\setbox3\hbox{$\left\big\rule\right.$}", 4),
        (r"\setbox3\vbox{\hbox{\unhcopy1\mark{}}}", 3),
        (r"\setbox3\vbox{\hbox{\vadjust{\unhcopy1}}}", 6),
        (r"\setbox3\vbox{\hbox{\vadjust{\unvcopy4}}}", 4),
        (r"\hbox{}\unvcopy5 ", 6),
        (r"\setbox6\copy4 \setbox3\vsplit6 to1pt", 4),
        (r"\setbox6\copy5 \setbox3\vsplit6 to1pt", 3),
        (r"\setbox3\vsplit3 to1pt", 1),
        (r"\insert7{}\hbox{}\penalty-10000 ", 2),
        (r"\insert8{\unvcopy4}\hbox{}\penalty-10000 ", 6),
        (r"\setbox3\hbox{\unhcopy9}", 3),
        (r"\setbox3\vbox{\letters\par}", 11),
        (r"\setbox3\vbox{\words\par}", 323),
        (r"\setbox3\vbox{\exceptions\par}", 151),
        (r"\setbox3\vbox{\hyphens\par}", 0),
        (
            r"\output={\global\output={\shipout\box255 }\setbox0\box255 \unvcopy4 }\hbox{}\penalty-10000 ",
            5,
        ),
        (r"\advance\language1 \the\toks1 ", 24),
        (r"\ifx\letters\others\fi", 1),
        (r"\shipout\hbox{\leaders\hbox to1pt{}\hskip\dimen0}", 6),
        (r"\expandafter\ends\letters!", 2),
        (r"\immediate\write16{\pdfmatch{(\letters)*}{y}}", 7),
        (r"\immediate\write16{\pdfmatch{(\letters)}{y}}", 5),
        (r"\immediate\write16{\pdfmatch{[[:\letters:]]}{y}}", 4),
        (r"\immediate\write16{\pdfmatch{\choices x}{y}}", 34),
    ] {
        let extra = steps_for_1_000_items(setup, program).expect("the run ends");
        assert!(
            extra >= 1_000 * reads,
            "{program}: {extra} steps for 1,000 more items"
        );
    }
}

#[test]
fn the_number_of_lines_pays_for_each_box_around_it() {
    let cost = |boxes: usize| {
        let steps_of = |count: usize| {
            let inside = r"\count1=\prevgraf".repeat(count);
            let (open, close) = (r"\hbox{".repeat(boxes), "}".repeat(boxes));
            steps(&format!("{open}{inside}{close}")).expect("the run ends")
        };
        steps_of(2) - steps_of(1)
    };
    assert!(cost(150) - cost(50) >= 100);
}

#[test]
fn the_width_of_a_column_pays_for_each_kind_of_span() {
    const COLUMNS: usize = 60;
    let rows: String = (1..COLUMNS)
        .map(|spans| format!(r"{}\cr", r"\span".repeat(spans)))
        .collect();
    let program = format!(r"\catcode`\&=4 \setbox1\vbox{{\halign{{&#\cr{rows}}}}}");
    let steps = steps(&program).expect("the run ends");
    let compared = COLUMNS.pow(3) / 6;
    assert!(steps >= compared as u64, "{steps} steps");
}

#[test]
fn the_kept_faults_of_boxes_obey_the_limit() {
    let limits = Limits {
        problems: 3,
        ..Limits::default()
    };
    let mut host = EmptyHost::default();
    let mut engine = engine(&mut host, limits).expect("the primitives fit");
    let program = r"\setbox0\hbox to1pt{\kern0pt}".repeat(5);
    assert_eq!(run(&mut engine, &program), Ok(String::new()));
    assert_eq!(engine.bad_boxes().len(), 3);
}

#[test]
fn the_items_of_a_pattern_count_for_the_output() {
    const LINE: &str = "0 0 m 9 9 l S ";
    let lines = 100;
    let path = 2 * size_of::<Segment>();
    let limits = Limits {
        output_bytes: lines * (LINE.len() + path + size_of::<Drawing>() + size_of::<Item>()),
        ..Limits::default()
    };
    let program = |lines: usize| {
        format!(
            r"\setbox1\hbox{{\special{{weavon:pgf: 0 0 9 9 9 9 1 0 0 1 0 0 [ {} ]}}}}\shipout\box1",
            LINE.repeat(lines)
        )
    };
    assert_eq!(result(&program(lines - 5), limits), Ok(String::new()));
    let stopped = Err(Halt::Limit(Limit::OutputBytes));
    assert_eq!(result(&program(lines), limits), stopped);
}

#[test]
fn a_command_pays_for_the_bytes_of_a_file() {
    const BLOCK: usize = 64;
    let setup = |blocks: usize| {
        let line = "x".repeat(BLOCK * blocks);
        format!(
            r"\def\line{{{line}}}\immediate\openout1=x \immediate\write1{{\line}}\immediate\closeout1
            \immediate\openout1=\jobname.xcp \immediate\write1{{\line}}
            \immediate\openin1=x "
        )
    };
    for (program, reads) in [
        (r"\immediate\openin2=x ", 1),
        (r"\edef\y{\pdffilesize{x}}", 1),
        (r"\edef\y{\pdfmdfivesum file{x}}", 2),
        (r"\shipout\hbox{\special{color Red}}", 1),
        (r"\readline1to\y \immediate\openin1=x ", 65),
    ] {
        let extra = steps_for_1_000_items(setup, program).expect("the run ends");
        assert!(
            extra >= 1_000 * reads,
            "{program}: {extra} steps for 1,000 more blocks"
        );
    }
}

#[test]
fn a_font_pays_for_its_parameters_and_for_the_file_of_a_copy() {
    let load = steps(r"\font\f=f ").expect("the font is correct");
    let file = include_bytes!("cases/wvtext.tfm").len() as u64;
    for (program, least) in [
        (r"\fontdimen5000\f=0pt", 4_900),
        (r"\pdfcopyfont\g\f", file / 4),
        (r"\font\g=g ", file / 4),
    ] {
        let all = steps(&format!(r"\font\f=f {program}")).expect("the run ends");
        assert!(all - load >= least, "{program}: {} steps", all - load);
    }
}
