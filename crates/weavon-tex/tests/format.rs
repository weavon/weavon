//! Saves formats and loads formats that are not correct.
//! `tools/bench_format.py` measures the time that a format of LaTeX saves.

use std::io;
use std::path::Path;

use weavon_core::shared::sha256;
use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{Config, Engine, FormatError, Halt, Item, Limit, Limits, Problem, Scaled};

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

fn seal(format: &mut [u8]) {
    let digest = sha256(&format[CONTENTS..]);
    format[CONTENTS - digest.len()..CONTENTS].copy_from_slice(&digest);
}

fn text_after_change(
    mut format: Vec<u8>,
    place: usize,
    value: &[u8],
) -> Result<String, FormatError> {
    format[place..place + value.len()].copy_from_slice(value);
    seal(&mut format);
    text_after(&format, Limits::default(), "")
}

fn places_of(format: &[u8], part: &[u8]) -> Vec<usize> {
    let places = CONTENTS..format.len();
    places
        .filter(|place| format[*place..].starts_with(part))
        .collect()
}

fn saved_with<const N: usize>(
    program: &str,
    changes: &[([u8; N], [u8; N])],
) -> Result<Vec<u8>, FormatError> {
    let mut format = saved(program)?;
    for (from, to) in changes {
        let places = places_of(&format, from);
        assert!(!places.is_empty(), "the format has {from:?}");
        for place in places {
            format[place..place + N].copy_from_slice(to);
        }
    }
    seal(&mut format);
    Ok(format)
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
        (
            r"\catcode42=13 \catcode43=13 \let*\relax\let+\relax",
            r"\catcode42=13 \catcode45=13 \let*\relax\let-\relax",
            b"*",
        ),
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

fn empty_metrics() -> Vec<u8> {
    let lengths = [12_u16, 2, 1, 0, 1, 1, 1, 1, 0, 0, 0, 0];
    let mut file: Vec<u8> = lengths.into_iter().flat_map(u16::to_be_bytes).collect();
    file.extend([0, 0, 0, 0, 0, 0xa0, 0, 0]);
    file.resize(48, 0);
    file
}

#[test]
fn a_format_cannot_have_more_fonts_than_a_run() {
    const MOST_FONTS: u32 = 10_000;
    const INACCESSIBLE: [u8; 4] = [1, 0, 0, 0x80];
    let mut host = PureHost::default();
    for name in ["a.tfm", "b.tfm"] {
        host.files.insert(name.into(), empty_metrics());
    }
    let mut saved = |font: &str| {
        let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
        let program = format!(r"\font\a=a \font\b=b \{font}\dump");
        engine.push_text("format", program).expect("one level");
        engine.run_text().expect("the program is short");
        engine.save_format().expect("the run is complete")
    };
    let (format, second) = (saved("a"), saved("b"));
    let current_font = (CONTENTS..format.len())
        .find(|place| format[*place] != second[*place])
        .expect("the current font is different");
    let count = places_of(&format, b"\x03\0\0\0\x08\0\0\0nullfont")[0];
    let record_of = |name: &[u8]| {
        let mut places = places_of(&format, &[b"\x01\0\0\0", name].concat());
        places.retain(|place| *place > count);
        places[0]
    };
    let (first, second) = (record_of(b"a"), record_of(b"b"));
    let mut record = format[first..second].to_vec();
    record[5..9].copy_from_slice(&INACCESSIBLE);
    let last_font_of = |fonts: u32| {
        let mut file = [
            &format[..count],
            &fonts.to_le_bytes(),
            &format[count + 4..first],
            &record.repeat(fonts as usize - 1),
            &format[second + record.len()..current_font],
            &(fonts - 1).to_le_bytes(),
            &format[current_font + 4..],
        ]
        .concat();
        seal(&mut file);
        text_after(&file, Limits::default(), r"\fontname\font")
    };
    assert_eq!(last_font_of(MOST_FONTS).as_deref(), Ok("a"));
    for fonts in [65_537, MOST_FONTS + 1] {
        assert_eq!(last_font_of(fonts), Err(FormatError::Damaged), "{fonts}");
    }
}

#[test]
fn a_font_has_its_own_name_in_a_format() {
    const PAR: [u8; 4] = [2, 0, 0, 0x80];
    let program = r"\font\f=wvtext \font\g=wvtext scaled 2000 \dump";
    let format = saved(program).expect("the run is complete");
    let names = places_of(&format, b"\x06\0\0\0wvtext").into_iter();
    let names: Vec<_> = names.map(|place| place + 10).collect();
    let name_at = |place: usize| -> [u8; 4] { std::array::from_fn(|at| format[place + at]) };
    let (first, second) = (name_at(names[0]), name_at(names[1]));
    let load = |name: [u8; 4]| text_after_change(format.clone(), names[1], &name);
    assert_eq!(load(second), Ok(String::new()));
    for name in [PAR, first] {
        assert_eq!(load(name), Err(FormatError::Damaged), "{name:?}");
    }
}

/// The changed value is the number of the name that ends a paragraph. It is
/// before the first name, `\relax`.
#[test]
fn the_name_of_a_font_cannot_end_a_paragraph() {
    const PAR: &[u8] = b"\x02\0\0\0\0\x05\0\0\0relax";
    let format = saved(r"\font\f=wvtext \dump").expect("the run is complete");
    let par = places_of(&format, PAR)[0];
    let font = places_of(&format, b"\x06\0\0\0wvtext")[0] + 10;
    let font: [u8; 4] = [format[font], format[font + 1], format[font + 2], 0];
    let load = |name: [u8; 4]| text_after_change(format.clone(), par, &name);
    assert_eq!(load([0; 4]), Ok(String::new()));
    assert_eq!(load(font), Err(FormatError::Damaged));

    let program = r"\font\f=wvtext \f \expandafter\partokenname\the\font \dump";
    let format = saved(program).expect("the run is complete");
    assert_eq!(places_of(&format, PAR).len(), 1);
    assert_eq!(
        text_after(&format, Limits::default(), ""),
        Ok(String::new())
    );
}

#[test]
fn a_word_of_a_format_has_as_many_letters_as_a_word_of_a_run() {
    let format = saved(r"\catcode`\{=1 \catcode`\}=2 \hyphenation{abc}\dump");
    let format = format.expect("the run is complete");
    let word = b"\x04\0\0\0\0abc";
    let place = places_of(&format, word)[0];
    let load = |letters: usize| {
        let mut file = [
            &format[..place],
            &(1 + letters as u32).to_le_bytes(),
            &[0],
            &vec![b'a'; letters],
            &format[place + word.len()..],
        ]
        .concat();
        seal(&mut file);
        text_after(&file, Limits::default(), "")
    };
    for letters in [2, 63] {
        assert_eq!(load(letters), Ok(String::new()), "{letters} letters");
    }
    for letters in [1, 64, 100_000] {
        assert_eq!(
            load(letters),
            Err(FormatError::Damaged),
            "{letters} letters"
        );
    }
}

type Shipped = (Vec<Vec<Item>>, Vec<Problem>);

fn pages_after(format: &[u8], program: &str) -> Result<Shipped, FormatError> {
    let mut host = PureHost::default();
    let mut engine = Engine::load_format(&mut host, Config::default(), format)?;
    engine.push_text("document", program)?;
    let mut pages = Vec::new();
    while let Some(page) = engine.next_page()? {
        pages.push(page.items().to_vec());
    }
    let problems = engine.diagnostics().iter();
    Ok((pages, problems.map(|found| found.problem).collect()))
}

#[test]
fn a_box_of_a_format_with_a_size_that_is_not_in_the_range_is_not_a_page() {
    const FAR: i32 = 1_073_741_823;
    let program = r"\catcode`\{=1 \catcode`\}=2 \setbox1\hbox{}
        \ht1=123456789sp \dp1=234567891sp \voffset=345678912sp \dump";
    let shipped = |sizes: [i32; 3]| {
        let from = [123_456_789_i32, 234_567_891, 345_678_912].map(i32::to_le_bytes);
        let to = sizes.map(i32::to_le_bytes);
        let changes = [0, 1, 2].map(|index| (from[index], to[index]));
        let format = saved_with(program, &changes).expect("the run is complete");
        pages_after(&format, r"\shipout\box1")
    };
    let page = shipped([FAR, -FAR, 0]).expect("the program is short");
    assert_eq!((page.0.len(), page.1), (1, vec![]));
    for sizes in [
        [i32::MIN, i32::MIN, 0],
        [FAR, FAR, -FAR],
        [-FAR, -FAR, FAR],
        [-FAR, FAR, -FAR],
        [i32::MIN, 0, i32::MIN],
    ] {
        let huge = Ok((vec![], vec![Problem::HugePage]));
        assert_eq!(shipped(sizes), huge, "{sizes:?}");
    }
}

#[test]
fn leaders_of_a_format_fill_the_largest_space() {
    let program = r"\catcode`\{=1 \catcode`\}=2 \setbox1\hbox{%
        \xleaders\hbox{\vrule height 1sp width 123456789sp}\hskip 987654321sp}\wd1=1sp \dump";
    let changes = [(123_456_789, 1_500_000_000), (987_654_321, i32::MAX - 5)];
    let changes = changes.map(|(from, to): (i32, i32)| (from.to_le_bytes(), to.to_le_bytes()));
    let format = saved_with(program, &changes).expect("the run is complete");
    let shipped = pages_after(&format, r"\shipout\box1");
    let (pages, problems) = shipped.expect("the program is short");
    assert_eq!(problems, []);
    let widths = pages[0].iter().filter_map(|item| match item {
        Item::Rule { width, .. } => Some(*width),
        _ => None,
    });
    assert_eq!(widths.collect::<Vec<_>>(), [Scaled(1_500_000_000)]);
}

#[test]
fn a_ratio_of_glue_that_no_run_saves_is_an_error() {
    const LARGEST: f64 = 4_294_967_295.0;
    let program = r"\catcode`\{=1 \catcode`\}=2 \setbox1\hbox to 3sp{\hskip 0pt plus 1sp}\dump";
    let load = |ratio: f64| {
        let change = (3_f64.to_le_bytes(), ratio.to_le_bytes());
        let format = saved_with(program, &[change]).expect("the run is complete");
        text_after(&format, Limits::default(), "")
    };
    for ratio in [LARGEST, -LARGEST] {
        assert_eq!(load(ratio), Ok(String::new()), "{ratio:e}");
    }
    for ratio in [-1e308, 1e308, LARGEST.next_up(), f64::NAN, f64::INFINITY] {
        assert_eq!(load(ratio), Err(FormatError::Damaged), "{ratio:e}");
    }
}

/// The line of the paragraph has the width 2,147,483,647 sp, and its contents
/// have the width -2,147,483,648 sp.
#[test]
fn a_format_can_have_the_largest_ratio_of_glue() {
    let program = r"\catcode`\{=1 \catcode`\}=2 \hsize=1073741823sp
        \advance\hsize by 1073741823sp \advance\hsize by 1sp
        \setbox1\vbox{\noindent\hskip0pt plus 1sp
        \kern-1073741823sp\kern-1073741823sp\kern-2sp}\dump";
    let format = saved(program).expect("the run is complete");
    let ratio = 4_294_967_295_f64;
    assert_eq!(places_of(&format, &ratio.to_le_bytes()).len(), 1);
    assert_eq!(
        text_after(&format, Limits::default(), ""),
        Ok(String::new())
    );
}

#[test]
fn a_load_pays_for_the_memory_of_a_list_before_it_reads_the_list() {
    let program = format!(
        r"\catcode`\{{=1 \catcode`\}}=2 \toks0={{{}}}\dump",
        "a".repeat(100_000)
    );
    let format = saved(&program).expect("the run is complete");
    let load = |live_bytes| {
        let limits = Limits {
            live_bytes,
            ..Limits::default()
        };
        text_after(&format, limits, "")
    };
    let halt = Err(FormatError::Halt(Halt::Limit(Limit::LiveBytes)));
    assert_eq!(load(500_000), halt);
    assert_eq!(load(1_000_000), Ok(String::new()));
}
