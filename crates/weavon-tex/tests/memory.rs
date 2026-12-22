//! Measures the memory of the process while programs fill each table of the
//! engine. The file has one test, because a different test in the same process
//! changes the measurement.
#![cfg(unix)]
#![allow(
    clippy::disallowed_methods,
    reason = "the test asks `ps` for the memory of its own process"
)]

use std::process::Command;

use weavon_core::PureHost;
use weavon_tex::{Config, Engine, Halt, Limit, Limits};

const LIVE_BYTES: usize = 64 << 10;
const MARGIN: usize = 4 << 20;

fn resident_bytes() -> Option<usize> {
    let own = std::process::id().to_string();
    let output = Command::new("ps").args(["-o", "rss=", "-p", &own]).output();
    let text = String::from_utf8(output.ok()?.stdout).ok()?;
    Some(1024 * text.trim().parse::<usize>().ok()?)
}

#[test]
fn the_live_bytes_limit_the_memory_of_the_process() {
    let tables = r"\catcode\lccode\uccode\sfcode\mathcode\delcode";
    let codes: String = tables
        .split_inclusive("code")
        .map(|table| format!(r"{table}\count255=1 "))
        .collect();
    let registers: String = ["count", "dimen", "skip", "muskip", "wd", "toks"]
        .iter()
        .map(|kind| format!(r"\{kind}\count255=\{kind}0 "))
        .collect();
    let programs = [
        ("code tables", codes, 256, 1_113_856),
        ("registers", registers, 256, 32_512),
        (
            "fonts",
            r"\font\x=folder/file\number\count255 \relax".to_owned(),
            1,
            9_998,
        ),
        (
            "names",
            r"\expandafter\let\csname\number\count255\endcsname\relax".to_owned(),
            1,
            500_000,
        ),
        (
            "saved values",
            r"\begingroup\count1=1 \count2=1 \count3=1 \count4=1 \count5=1 ".to_owned(),
            1,
            9_000,
        ),
    ];
    let mut host = PureHost::default();
    for (table, body, step, last) in programs {
        let program = format!(
            r"\catcode`\{{=1 \catcode`\}}=2 \count255=0
              \def\a{{{body}\ifnum\count255<{last} \global\advance\count255 {step} \expandafter\a\fi}}\a"
        );
        let config = Config {
            limits: Limits {
                live_bytes: LIVE_BYTES,
                steps: 20_000_000,
                ..Limits::default()
            },
            ..Config::default()
        };
        let before = resident_bytes().expect("`ps` gives the memory of a process");
        let mut engine = Engine::new(&mut host, config).expect("the primitives fit in the limits");
        let result = engine
            .push_text("test", &program)
            .and_then(|()| engine.run_text());
        let after = resident_bytes().expect("`ps` gives the memory of a process");
        let grown = after.saturating_sub(before);
        let reported = engine.live_bytes();
        println!("{table}: {grown} bytes more, {reported} live bytes, {result:?}");
        assert!(grown < MARGIN, "{table}: {grown} bytes more");
        assert!(reported <= LIVE_BYTES, "{table}: {reported} live bytes");
        assert_eq!(result.err(), Some(Halt::Limit(Limit::LiveBytes)), "{table}");
    }
}
