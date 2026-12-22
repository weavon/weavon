//! Checks the limits of the engine and the range of its clock.

use std::io;
use std::time::{Duration, Instant};

use weavon_core::{Host, Timestamp};
use weavon_tex::{Config, Engine, Halt, Limit, Limits};

const CATEGORIES: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 ";

#[derive(Default)]
struct EmptyHost {
    time: Timestamp,
    reads: u64,
}

impl Host for EmptyHost {
    fn read_regular_file(&mut self, _: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        self.reads += 1;
        Err(io::ErrorKind::NotFound.into())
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
        (format!("{{{boxes}}}"), 400),
        (format!("{{{}}}", copies(r"\copy")), 400),
        (format!("{{{}}}", copies(r"\box")), 400),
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

#[test]
fn the_creation_date_has_the_offset_of_a_real_time_zone() {
    for (utc_offset_minutes, date) in [
        (0, "D:19700102000000Z"),
        (330, "D:19700102053000+05'30'"),
        (-150, "D:19700101213000-02'30'"),
        (1_439, "D:19700102235900+23'59'"),
        (i32::MIN, "D:19700101000100-23'59'"),
        (i32::MAX, "D:19700102235900+23'59'"),
    ] {
        let mut host = EmptyHost {
            time: Timestamp {
                unix_seconds: 86_400,
                utc_offset_minutes,
                ..Timestamp::default()
            },
            reads: 0,
        };
        let mut engine = engine(&mut host, Limits::default()).expect("the primitives fit");
        let text = run(&mut engine, r"\pdfcreationdate\par\number\day").expect("the run ends");
        assert_eq!(text, format!("{date}{}", &date[9..10]));
    }
    for unix_seconds in [i64::MIN, i64::MAX] {
        for utc_offset_minutes in [i32::MIN, i32::MAX] {
            let mut host = EmptyHost {
                time: Timestamp {
                    unix_seconds,
                    utc_offset_minutes,
                    ..Timestamp::default()
                },
                reads: 0,
            };
            engine(&mut host, Limits::default()).expect("the primitives fit");
        }
    }
}
