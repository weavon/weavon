//! Saves formats and loads formats that are not correct.
//! `tools/bench_format.py` measures the time that a format of LaTeX saves.

use std::io;
use std::path::Path;

use weavon_core::shared::sha256;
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
fn a_format_keeps_the_names_of_the_fonts() {
    let program = r"\catcode`\{=1 \catcode`\}=2 {\font\f=wvtext \global\textfont1=\f}
        \font\none=absent \dump";
    let format = saved(program).expect("the run is complete");
    let names = r"\expandafter\string\the\textfont1\expandafter\string\the\nullfont
        \the\textfont1:\fontname\font";
    let text = text_after(&format, Limits::default(), names);
    assert_eq!(text.as_deref(), Ok(r"\f\none:wvtext"));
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

/// The start of the contents, after the magic number and two digests.
const CONTENTS: usize = 72;

fn text_after_change(
    mut format: Vec<u8>,
    place: usize,
    value: &[u8],
) -> Result<String, FormatError> {
    format[place..place + value.len()].copy_from_slice(value);
    let digest = sha256(&format[CONTENTS..]);
    format[CONTENTS - digest.len()..CONTENTS].copy_from_slice(&digest);
    text_after(&format, Limits::default(), "")
}

/// The formats of the programs of a case differ first in one place. The changed
/// value at this place is one that no run can save.
#[test]
fn a_value_that_no_run_saves_is_an_error() {
    const SETUP: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \catcode`\$=3
        \font\f=wvtext \font\g=wvtext scaled 2000 \savinghyphcodes=1 ";
    let with =
        |program: &str| saved(&format!(r"{SETUP}{program}\dump")).expect("the run is complete");
    for (first, second, changed) in [
        (r"\def\x#1#2{#2}", r"\def\x#1#2{#1}", &[2][..]),
        (
            r"\let\xa\relax\let\xb\relax\partokenname\xb",
            r"\let\xa\relax\let\xb\relax\partokenname\xa",
            &[0, 9],
        ),
        (r"\xa\xc", r"\xa\xb", b"a"),
        (r"\hyphenation{aa ac}", r"\hyphenation{aa ab}", b"a"),
        (
            r"\patterns{}\language=3 \patterns{}\language=0 ",
            r"\patterns{}\language=2 \patterns{}\language=0 ",
            &[0],
        ),
        (r"\patterns{a1c}", r"\patterns{a1b}", &[b'c', 99]),
        (r"\patterns{a1c}", r"\patterns{a1b}", &[b'c', 0, 0, 0, 0, 1]),
        (r"\batchmode", r"\nonstopmode", &[4]),
        (r"\textfont1=\f", r"\textfont1=\g", &[3]),
        (r"\let\x=\f", r"\let\x=\g", &[3]),
        (r"\setbox1\hbox{\f x\g x}", r"\setbox1\hbox{\g x\f x}", &[3]),
        (r"\mathchardef\x=0", r"\mathchardef\x=1", &[0, 0, 1]),
    ] {
        let (format, second) = (with(first), with(second));
        let place = (CONTENTS..format.len())
            .find(|index| format[*index] != second[*index])
            .expect("the formats are different");
        let same = [format[place]];
        assert_eq!(
            text_after_change(format.clone(), place, &same),
            Ok(String::new())
        );
        let damaged = Err(FormatError::Damaged);
        assert_eq!(
            text_after_change(format, place, changed),
            damaged,
            "{first}"
        );
    }
}

/// The test takes the record of `\nullfont` away. It does not know the length.
/// The name that `\the` gives for the font then has no meaning.
#[test]
fn a_format_without_a_font_is_an_error() {
    const RECORD: &[u8] = b"\x01\0\0\0\x08\0\0\0nullfont";
    const MEANING: &[u8] = b"\0\x07\0\0\0\0";
    let mut format = saved(r"\let\nullfont\relax \dump").expect("the run is complete");
    let only_place = |part: &[u8]| {
        let mut places = (0..format.len()).filter(|place| format[*place..].starts_with(part));
        let place = places.next().expect("the format has the bytes");
        assert_eq!(places.next(), None);
        place
    };
    let (count, meaning) = (only_place(RECORD), only_place(MEANING));
    format.splice(meaning..meaning + MEANING.len(), [0, 0]);
    for end in count + RECORD.len()..count + 200 {
        let file = [&format[..count + 4], &format[end..]].concat();
        let loaded = text_after_change(file, count, &[0]);
        assert_eq!(loaded, Err(FormatError::Damaged), "bytes {count} to {end}");
    }
}

#[test]
fn a_format_has_the_names_of_the_primitives() {
    let format = saved(r"\dump").expect("the run is complete");
    let place = format.windows(5).position(|text| text == b"relax");
    let place = place.expect("the format has the name");
    let damaged = Err(FormatError::Damaged);
    assert_eq!(text_after_change(format, place, b"relay"), damaged);
}

#[test]
fn a_format_pays_for_each_four_bytes_when_it_is_saved_and_when_it_is_loaded() {
    let mut host = CaseHost(Timestamp::default());
    let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
    engine.push_text("format", TINY).expect("the text is short");
    engine.run_text().expect("the program is correct");
    let before = engine.steps();
    let format = engine.save_format().expect("the run is complete");
    let words = format.len() as u64 / 4;
    assert!(engine.steps() - before >= words);
    let new = Engine::new(&mut PureHost::default(), Config::default()).map(|engine| engine.steps());
    let loaded = Engine::load_format(&mut PureHost::default(), Config::default(), &format)
        .map(|engine| engine.steps());
    let (new, loaded) = (new.expect("it fits"), loaded.expect("it fits"));
    assert!(loaded - new >= words - 20, "{} steps", loaded - new);
}
