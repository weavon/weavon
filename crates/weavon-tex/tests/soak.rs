//! Runs programs and formats with random changes. No input may stop the
//! process, and each run obeys its limits.
//!
//! The variable `WEAVON_TEX_SOAK` sets the number of inputs of each test, and
//! `WEAVON_TEX_SEED` sets the number of the first one.

use std::io;
use std::path::{Path, PathBuf};

use weavon_core::shared::sha256;
use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{Config, Encoding, Engine, FormatError, Halt, Limits};

const LIVE_BYTES: usize = 4 << 20;
const STEPS: u64 = 1_000_000;

struct CaseHost;

fn cases() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases")
}

fn read(name: &str) -> io::Result<Vec<u8>> {
    std::fs::read(cases().join(name))
}

impl Host for CaseHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        let is_case = path.ends_with(".inc") || path.ends_with(".tfm");
        if !is_case || path.contains('/') {
            return Err(io::ErrorKind::NotFound.into());
        }
        read(path)
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

/// The generator `splitmix64`.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut word = self.0;
        word = (word ^ word >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        word = (word ^ word >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        word ^ word >> 31
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit.max(1) as u64) as usize
    }

    fn one_of<'a, T: ?Sized>(&mut self, items: &[&'a T]) -> &'a T {
        items[self.below(items.len())]
    }
}

/// Names the input of a run that panics.
struct Input(u64);

impl Drop for Input {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("the input {} panics", self.0);
        }
    }
}

fn each_input(mut run: impl FnMut(&mut Random)) {
    let number = |name| std::env::var(name).ok()?.parse().ok();
    let first = number("WEAVON_TEX_SEED").unwrap_or(0);
    for input in first..first + number("WEAVON_TEX_SOAK").unwrap_or(200) {
        let _input = Input(input);
        run(&mut Random(input));
    }
}

fn config() -> Config {
    Config {
        encoding: Encoding::Bytes,
        limits: Limits {
            steps: STEPS,
            live_bytes: LIVE_BYTES,
            ..Limits::default()
        },
        ..Config::default()
    }
}

type Tested<T> = Result<T, Box<dyn std::error::Error>>;

fn saved(name: &str) -> Tested<Vec<u8>> {
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.start_job("format", read(name)?)?;
    engine.run_text()?;
    Ok(engine.save_format()?)
}

fn run(engine: &mut Engine, program: &[u8]) -> Result<(), Halt> {
    engine.start_job("job", program)?;
    while engine.next_page()?.is_some() {}
    engine.finish()
}

/// Runs a program after a format. Returns `None` for a format that is not
/// correct.
fn run_after(format: &[u8], program: &[u8]) -> Option<Result<(), Halt>> {
    let mut host = CaseHost;
    let mut engine = match Engine::load_format(&mut host, config(), format) {
        Ok(engine) => engine,
        Err(FormatError::Halt(halt)) => return Some(Err(halt)),
        Err(_) => return None,
    };
    let result = run(&mut engine, program);
    assert!(engine.steps() <= STEPS);
    assert!(engine.live_bytes() <= LIVE_BYTES);
    Some(result)
}

/// The start of the contents, after the magic number and two digests.
const CONTENTS: usize = 72;

#[test]
fn a_format_with_random_changes_does_not_stop_the_process() -> Tested<()> {
    const EDGES: [u32; 8] = [0, 1, 2, 255, 1 << 29, 1 << 30, 1 << 31, u32::MAX];
    let format = saved("reload.ini")?;
    let program = read("reload.tex")?;
    let (mut loaded, mut complete) = (0, 0);
    each_input(|random| {
        let mut file = format.clone();
        for _ in 0..=random.below(3) {
            // The first half has the names of the primitives.
            let start = [CONTENTS, file.len() / 2][random.below(2)];
            let at = start + random.below(file.len() - start - 4);
            match random.below(6) {
                0 => file[at] = random.next() as u8,
                1 => file[at] ^= 1 << random.below(8),
                2 => file[at] = file[at].wrapping_add(1),
                3 => {
                    let edge = EDGES[random.below(EDGES.len())];
                    file[at..at + 4].copy_from_slice(&edge.to_le_bytes());
                }
                4 => {
                    let end = file.len().min(at + 1 + random.below(40));
                    file.drain(at..end);
                }
                _ => {
                    let end = file.len().min(at + 1 + random.below(40));
                    let part = file[at..end].to_vec();
                    file.splice(at..at, part);
                }
            }
        }
        let digest = sha256(&file[CONTENTS..]);
        file[CONTENTS - 32..CONTENTS].copy_from_slice(&digest);
        if let Some(result) = run_after(&file, &program) {
            loaded += 1;
            complete += u32::from(result.is_ok());
        }
    });
    println!("{loaded} formats loaded, {complete} runs complete");
    assert!(complete > 0, "some changes keep the format correct");
    Ok(())
}

/// Divides a program into control sequences, numbers and characters.
fn tokens(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let run = |start: usize, is_part: fn(&char) -> bool| {
            let count = rest[start..].chars().take_while(is_part).count();
            start + count
        };
        let len = match first {
            '\\' => match run(1, |ch| ch.is_ascii_alphabetic() || *ch == '@') {
                1 => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
                len => len,
            },
            '0'..='9' => run(0, |ch| ch.is_ascii_digit()),
            _ => first.len_utf8(),
        };
        let (token, after) = rest.split_at(len);
        tokens.push(token);
        rest = after;
    }
    tokens
}

#[test]
fn a_program_with_random_changes_does_not_stop_the_process() -> Tested<()> {
    const EDGES: [&str; 14] = [
        "2147483647",
        "-2147483648",
        "0",
        "-1",
        "255",
        "256",
        "32767",
        "16383.99999pt",
        "-16383pt",
        "plus 9999filll",
        "{",
        "}",
        "$",
        "&",
    ];
    const NAMES: [&str; 12] = [
        "boxes",
        "tables",
        "math",
        "formulas",
        "paragraphs",
        "pages",
        "hyphens",
        "lists",
        "groups",
        "conditionals",
        "modes",
        "recovery",
    ];
    let format = saved("fonts.inc")?;
    let texts = NAMES
        .iter()
        .map(|name| std::fs::read_to_string(cases().join(format!("{name}.tex"))))
        .collect::<io::Result<Vec<String>>>()?;
    let programs: Vec<Vec<&str>> = texts.iter().map(|text| tokens(text)).collect();
    let mut complete = 0;
    each_input(|random| {
        let mut program = programs[random.below(NAMES.len())].clone();
        // A part of a case makes a run short, so more inputs are possible.
        let start = random.below(program.len());
        program.truncate(start + 400);
        program.drain(..start);
        for _ in 0..=random.below(8) {
            let at = random.below(program.len());
            let other = &programs[random.below(NAMES.len())];
            let from = random.below(other.len());
            match random.below(6) {
                0 => drop(program.drain(at..program.len().min(at + 1 + random.below(3)))),
                1 => program.insert(at, program[at]),
                2 => program[at] = other[from],
                3 => program.insert(at, random.one_of(&EDGES)),
                4 => program[at] = random.one_of(&EDGES),
                _ => {
                    let part = other[from..other.len().min(from + 12)].to_vec();
                    drop(program.splice(at..at, part));
                }
            }
            if program.is_empty() {
                return;
            }
        }
        let program = program.concat();
        let result = run_after(&format, program.as_bytes());
        complete += u32::from(result == Some(Ok(())));
    });
    println!("{complete} runs complete");
    assert!(complete > 0, "some programs are correct");
    Ok(())
}
