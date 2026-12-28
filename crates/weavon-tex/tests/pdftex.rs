//! Runs commands of pdfTeX that no case of `etex` can show.

use std::io;

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{Config, Engine, FontInfo, Halt, Item, Limit, Limits, Problem, Scaled};

const SETUP: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\/=0 /catcode`\\=12 ";

fn run(program: &str, limits: Limits) -> Result<(String, Vec<Problem>), Halt> {
    let mut host = PureHost::default();
    let config = Config {
        limits,
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config)?;
    engine.push_text("test", format!("{SETUP}{program}"))?;
    let text = engine.run_text()?;
    let problems = engine.diagnostics().iter();
    Ok((text, problems.map(|found| found.problem).collect()))
}

#[test]
fn an_incorrect_pattern_is_a_problem_and_keeps_the_last_match() {
    for pattern in [
        "(a",
        "a)(",
        "[a",
        "[]a",
        "[b-a]",
        "[[:letter:]]",
        "[[:alpha:",
        "[[.ab.]]",
        "*a",
        "(*a)",
        "a|+",
        "a{3,2}",
        "a{256}",
        "a{1x}",
        r"a\",
    ] {
        let program = format!(r"/pdfmatch{{b}}{{abc}}/pdfmatch{{{pattern}}}{{a}}/pdflastmatch0 ");
        let (text, problems) = run(&program, Limits::default()).expect("the program ends");
        assert_eq!(text, "1-11->b", "{pattern}");
        assert_eq!(problems, [Problem::BadMatchPattern], "{pattern}");
    }
}

#[test]
fn a_pattern_obeys_the_limits() {
    let nested = |depth: usize| {
        let [open, close] = ["(", ")"].map(|text| text.repeat(depth));
        format!(r"/pdfmatch{{{open}a{close}}}{{a}}")
    };
    let default = Limits::default();
    let found = run(&nested(default.nesting - 1), default);
    assert_eq!(found.map(|found| found.0), Ok("1 ".to_owned()));
    let found = run(&nested(default.nesting + 1), default);
    assert_eq!(found, Err(Halt::Limit(Limit::Nesting)));

    let large = r"/pdfmatch{((a{255}){255}){255}}{a}";
    let small = Limits {
        live_bytes: 1 << 22,
        ..default
    };
    assert_eq!(run(large, small), Err(Halt::Limit(Limit::LiveBytes)));
    let slow = format!(
        r"/pdfmatch{{(a*)*(a|b)*c{{255}}}}{{{}}}",
        "ab".repeat(50_000)
    );
    let short = Limits {
        steps: 5_000_000,
        ..default
    };
    assert_eq!(run(&slow, short), Err(Halt::Limit(Limit::Steps)));
}

#[test]
fn a_command_that_writes_a_pdf_file_stops_the_run() {
    for command in ["pdfliteral", "pdfobj", "pdfximage", "pdfinfo", "pdfmapfile"] {
        let mut host = PureHost::default();
        let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
        let program = format!(r"{SETUP}/ifdefined/{command} a/fi/setbox0/hbox{{/{command}{{}}}}");
        engine.push_text("test", program).expect("one level");
        assert_eq!(engine.run_text(), Err(Halt::PdfMode), "{command}");
        let found = engine.diagnostics();
        assert_eq!(found.len(), 1, "{command}");
        assert_eq!(found[0].problem, Problem::NeedsPdfMode);
        assert_eq!(found[0].detail, format!(r"\{command} "));
    }
}

struct FontHost;

impl Host for FontHost {
    fn read_regular_file(&mut self, _: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        Ok(include_bytes!("cases/wvtext.tfm").into())
    }

    fn current_time(&mut self) -> Timestamp {
        Timestamp::default()
    }
}

/// pdfTeX paints each character with a half of the space at its left.
#[test]
fn a_font_with_letter_space_has_a_half_of_the_space_before_each_character() {
    let program = r"/font/f=wvtext /letterspacefont/g/f 200 /shipout/hbox{/f a/g aa/f a}/end";
    let mut host = FontHost;
    let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
    let text = format!("{SETUP}{program}");
    engine.push_text("test", text).expect("one level");
    let page = engine.next_page().expect("the run ends");
    let page = page.expect("the program ships a page");
    let mut places = Vec::new();
    for item in page.items() {
        if let Item::Glyph { font, at, .. } = item {
            let name = engine.font_info(*font).map(|FontInfo { name, .. }| name);
            assert_eq!(name.as_deref(), Some("wvtext"));
            places.push(at.x);
        }
    }
    let letter = 436_928;
    let (space, half) = (131_075, 65_538);
    let places_of_pdftex = [
        0,
        letter + half,
        2 * letter + space + half,
        3 * letter + 2 * space,
    ];
    assert_eq!(places, places_of_pdftex.map(Scaled));
}
