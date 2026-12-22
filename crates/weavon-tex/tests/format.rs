//! Saves formats and loads formats that are not correct.
//! `tools/bench_format.py` measures the time that a format of LaTeX saves.

use std::io;
use std::path::Path;

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{Config, Engine, FormatError, Halt, Limit, Limits};

const TINY: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \font\f=wvtext \f
    \def\pair#1#2{(#1|#2)} \toks0={a\pair} \patterns{a1b} \hyphenation{ta-ble}
    \parshape 1 0pt 40pt \setbox1\hbox{\hbox{\hbox{a}}}\scrollmode \dump";

struct CaseHost(Timestamp);

impl Host for CaseHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
        std::fs::read(folder.join(path))
    }

    fn current_time(&mut self) -> Timestamp {
        self.0
    }
}

fn saved(program: &str) -> Result<Vec<u8>, FormatError> {
    let mut host = CaseHost(Timestamp::default());
    let mut engine = Engine::new(&mut host, Config::default())?;
    engine.push_text("format", program)?;
    let _ = engine.run_text();
    engine.save_format()
}

fn text_after(format: &[u8], limits: Limits, program: &str) -> Result<String, FormatError> {
    let mut host = PureHost::default();
    let config = Config {
        limits,
        ..Config::default()
    };
    let mut engine = Engine::load_format(&mut host, config, format)?;
    engine.push_text("document", program)?;
    Ok(engine.run_text()?)
}

#[test]
fn a_format_of_a_loaded_format_is_the_same() {
    let format = saved(TINY).expect("the run is complete");
    let mut host = PureHost::default();
    let mut engine =
        Engine::load_format(&mut host, Config::default(), &format).expect("the format is correct");
    assert_eq!(engine.save_format(), Err(FormatError::NotComplete));
    engine
        .push_text("empty", r"\end")
        .expect("the text is short");
    engine.run_text().expect("the program is correct");
    assert_eq!(engine.save_format(), Ok(format));
}

#[test]
fn a_format_keeps_the_codes_of_the_characters_of_a_font() {
    let program = r"\catcode`\{=1 \catcode`\}=2 \font\f=wvtext \lpcode\f`a=70 \rpcode\f`a=-7
        \efcode\f`b=5 \knaccode\f`c=6 \dump";
    let format = saved(program).expect("the run is complete");
    let codes =
        r"\the\lpcode\f`a,\the\rpcode\f`a,\the\efcode\f`b,\the\efcode\f`c,\the\knaccode\f`c";
    let text = text_after(&format, Limits::default(), codes);
    assert_eq!(text.as_deref(), Ok("70,-7,5,1000,6"));
}

#[test]
fn a_run_that_is_not_complete_has_no_format() {
    for program in [r"\begingroup \end", r"\catcode`\{=1 \setbox1\hbox{"] {
        assert_eq!(saved(program), Err(FormatError::NotComplete), "{program}");
    }
}

#[test]
fn a_format_has_the_mode_of_the_run_and_the_date_of_the_load() {
    let format = saved(TINY).expect("the run is complete");
    let mut host = CaseHost(Timestamp {
        unix_seconds: 86_400 * 365,
        ..Timestamp::default()
    });
    let mut engine =
        Engine::load_format(&mut host, Config::default(), &format).expect("the format is correct");
    engine
        .push_text("document", r"\the\year:\number\interactionmode")
        .expect("the text is short");
    assert_eq!(engine.run_text(), Ok("1971:2".to_owned()));
}

#[test]
fn a_format_obeys_each_limit_of_the_load() {
    let format = saved(TINY).expect("the run is complete");
    let load = |limits| text_after(&format, limits, "").err();
    let default = Limits::default();
    let mut host = PureHost::default();
    let engine = Engine::load_format(&mut host, Config::default(), &format);
    let live_bytes = engine.expect("the format is correct").live_bytes() - 1;
    let cases = [
        (
            Limits {
                steps: 1_000,
                ..default
            },
            Limit::Steps,
        ),
        (
            Limits {
                names: 10,
                ..default
            },
            Limit::Names,
        ),
        (
            Limits {
                live_bytes,
                ..default
            },
            Limit::LiveBytes,
        ),
        (
            Limits {
                box_nesting: 2,
                ..default
            },
            Limit::BoxNesting,
        ),
    ];
    for (limits, limit) in cases {
        assert_eq!(load(limits), Some(FormatError::Halt(Halt::Limit(limit))));
    }
    let box_nesting = 3;
    assert_eq!(
        load(Limits {
            box_nesting,
            ..default
        }),
        None
    );
}

#[test]
fn a_changed_format_is_an_error() {
    let format = saved(TINY).expect("the run is complete");
    let load = |file: &[u8]| text_after(file, Limits::default(), "");
    assert_eq!(load(&format), Ok(String::new()));
    // The header and some of the contents.
    let places = || (0..80).chain((80..format.len()).step_by(61));
    for len in places() {
        let expected = match len {
            0..8 => FormatError::WrongVersion,
            _ => FormatError::Damaged,
        };
        assert_eq!(load(&format[..len]), Err(expected), "{len} bytes");
    }
    for index in places() {
        let expected = match index {
            0..40 => FormatError::WrongVersion,
            _ => FormatError::Damaged,
        };
        let mut file = format.clone();
        file[index] ^= 1;
        assert_eq!(load(&file), Err(expected), "byte {index}");
    }
}
