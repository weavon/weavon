//! Runs programs and formats with random changes. No input may stop the
//! process, and each run obeys its limits.
//!
//! The variable `WEAVON_TEX_SOAK` sets the number of inputs of each test, and
//! `WEAVON_TEX_SEED` sets the number of the first one.

use std::io;
use std::path::{Path, PathBuf};

use weavon_core::shared::sha256;
use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{
    Config, DisplayItem, Encoding, Engine, FormatError, Graphic, Halt, Limits, Paint, Segment,
};

const LIVE_BYTES: usize = 4 << 20;
const STEPS: u64 = 1_000_000;

struct CaseHost;

fn cases() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases")
}

fn pdf_cases() -> PathBuf {
    cases().with_file_name("pdf")
}

fn read(name: &str) -> io::Result<Vec<u8>> {
    std::fs::read(cases().join(name))
}

impl Host for CaseHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        let extension = path.rsplit_once('.').map(|(_, extension)| extension);
        match extension {
            _ if path.contains('/') => Err(io::ErrorKind::NotFound.into()),
            Some("inc" | "tfm") => read(path),
            Some("pdf" | "png" | "jpg") => std::fs::read(pdf_cases().join(path)),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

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
    format_of(&read(name)?)
}

fn format_of(program: &[u8]) -> Tested<Vec<u8>> {
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.start_job("format", program)?;
    engine.run_text()?;
    Ok(engine.save_format()?)
}

fn run(engine: &mut Engine, program: &[u8]) -> Result<(), Halt> {
    engine.start_job("job", program)?;
    for page in engine.display_pages() {
        let page = page?;
        check_items(&page.items);
        for area in page.links.iter().flat_map(|link| &link.areas) {
            assert!(area.width.0 >= 0 && area.height.0 >= 0);
        }
    }
    engine.finish()
}

fn check_items(items: &[DisplayItem]) {
    check_graphics(items.iter().filter_map(|item| match item {
        DisplayItem::Graphic(graphic) => Some(graphic),
        _ => None,
    }));
    for item in items {
        if let DisplayItem::Form { form, .. } = item {
            check_items(&form.items);
        }
    }
}

fn check_graphics<'a>(graphics: impl Iterator<Item = &'a Graphic>) {
    let check_path = |path: &[Segment]| {
        assert!(matches!(path.first(), Some(Segment::Move(_))));
    };
    let mut open = 0_usize;
    for graphic in graphics {
        match graphic {
            Graphic::Save => open += 1,
            Graphic::Restore => {
                assert!(open > 0);
                open -= 1;
            }
            Graphic::Transform(matrix) => {
                assert!(matrix.values.iter().all(|value| value.is_finite()));
            }
            Graphic::Clip { path, .. } => check_path(path),
            Graphic::Drawing(drawing) => {
                check_path(&drawing.path);
                assert!(drawing.fill.is_some() || drawing.stroke.is_some());
                let stroke = drawing.stroke.iter();
                for lengths in stroke.map(|stroke| &stroke.dash.lengths) {
                    let is_positive = lengths.iter().any(|length| length.0 > 0);
                    assert!(lengths.len().is_multiple_of(2) && is_positive != lengths.is_empty());
                }
                if let Some(Paint::Tiles { tiles, .. }) =
                    drawing.fill.as_ref().map(|fill| &fill.paint)
                {
                    assert!(tiles.step.x.0 > 0 && tiles.step.y.0 > 0);
                    check_graphics(&mut tiles.items.iter());
                }
            }
            Graphic::Shading(shading) => {
                let places: Vec<f32> = shading.stops.iter().map(|stop| stop.0).collect();
                assert!(places.len() > 1 && places.is_sorted());
                assert_eq!(places.last(), Some(&1.0));
            }
            Graphic::Character { .. } | Graphic::Rule { .. } | Graphic::Ink(_) => {}
        }
    }
    assert_eq!(open, 0);
}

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
    let texts = NAMES.map(|name| std::fs::read_to_string(cases().join(format!("{name}.tex"))));
    run_changed_programs(&saved("fonts.inc")?, texts)
}

#[test]
fn a_program_of_the_pdf_mode_with_random_changes_does_not_stop_the_process() -> Tested<()> {
    const NAMES: [&str; 9] = [
        "colors",
        "document",
        "forms",
        "images",
        "links",
        "literals",
        "magnified",
        "matrices",
        "queries",
    ];
    let read = |name: &str| std::fs::read_to_string(pdf_cases().join(name));
    // A format has no lines of the font map.
    let setup = read("setup.inc")?;
    let setup = setup
        .lines()
        .filter(|line| !line.starts_with("\\pdfmapline"));
    let setup = setup.collect::<Vec<_>>().join("\n");
    let texts = NAMES.map(|name| read(&format!("{name}.tex")));
    run_changed_programs(&format_of(setup.as_bytes())?, texts)
}

fn run_changed_programs<const N: usize>(
    format: &[u8],
    texts: [io::Result<String>; N],
) -> Tested<()> {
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
    let texts = texts.into_iter().collect::<io::Result<Vec<String>>>()?;
    let programs: Vec<Vec<&str>> = texts.iter().map(|text| tokens(text)).collect();
    let mut complete = 0;
    each_input(|random| {
        let mut program = programs[random.below(N)].clone();
        // A part of a case makes a run short, so more inputs are possible.
        let start = random.below(program.len());
        program.truncate(start + 400);
        program.drain(..start);
        for _ in 0..=random.below(8) {
            let at = random.below(program.len());
            let other = &programs[random.below(N)];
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
        let result = run_after(format, program.as_bytes());
        complete += u32::from(result == Some(Ok(())));
    });
    println!("{complete} runs complete");
    assert!(complete > 0, "some programs are correct");
    Ok(())
}

#[test]
fn a_random_drawing_does_not_stop_the_process() -> Tested<()> {
    const OPERATIONS: [(&str, usize); 34] = [
        ("m", 2),
        ("l", 2),
        ("c", 6),
        ("re", 4),
        ("h", 0),
        ("W", 0),
        ("W*", 0),
        ("n", 0),
        ("S", 0),
        ("f", 0),
        ("f*", 0),
        ("B", 0),
        ("B*", 0),
        ("q", 0),
        ("Q", 0),
        ("cm", 6),
        ("w", 1),
        ("J", 1),
        ("j", 1),
        ("M", 1),
        ("d", 3),
        ("G", 1),
        ("g", 1),
        ("RG", 3),
        ("rg", 3),
        ("K", 4),
        ("k", 4),
        ("CA", 1),
        ("ca", 1),
        ("reset", 0),
        ("[", 12),
        ("]", 0),
        ("axial", 14),
        ("radial", 15),
    ];
    const NUMBERS: [&str; 12] = [
        "0",
        "1",
        "2",
        "0.5",
        "-1",
        "65536",
        "655360",
        "-40000",
        "2147483648",
        "1e308",
        "-1e308",
        "nan",
    ];
    let format = saved("fonts.inc")?;
    let mut complete = 0;
    each_input(|random| {
        let (mode, start) = [
            ("0", "\\special{weavon:pgf:"),
            ("1", "\\special{weavon:pgf:"),
            ("1", "\\pdfliteral{"),
            ("1", "\\pdfliteral page{"),
        ][random.below(4)];
        let mut text = format!("\\pdfoutput={mode} \\shipout\\hbox{{");
        for _ in 0..=random.below(4) {
            text += start;
            for _ in 0..random.below(40) {
                let (name, count) = OPERATIONS[random.below(OPERATIONS.len())];
                let wrong = usize::from(random.below(20) == 0);
                for _ in 0..count + wrong {
                    let end = [6, NUMBERS.len()][usize::from(random.below(10) == 0)];
                    text += random.one_of(&NUMBERS[..end]);
                    text += " ";
                }
                text += name;
                text += " ";
            }
            text += [
                "}x",
                "}\\vrule",
                "}\\special{color push rgb 1 0 0}",
                "}\\kern5pt",
            ][random.below(4)];
        }
        text += "}\\end";
        let result = run_after(&format, text.as_bytes());
        complete += u32::from(result == Some(Ok(())));
    });
    println!("{complete} runs complete");
    assert!(complete > 0, "some drawings are complete");
    Ok(())
}

#[test]
fn a_link_with_random_parts_does_not_stop_the_process() -> Tested<()> {
    const PARTS: [&str; 55] = [
        "pdf:bann ",
        "pdf:ann width 9pt height 5pt depth 2pt ",
        "pdf:eann",
        "pdf:dest (a) ",
        "ps:SDict begin ",
        " end",
        "H.S",
        "H.R",
        "12 H.L",
        "1e300 H.A",
        " H.B /ANN pdfmark",
        "/DEST pdfmark",
        "papersize=",
        "8.5in,11in",
        "-1e99pt,",
        "<</Subtype/Link",
        "/A<</S/URI/URI(a)>>",
        "/Dest(a)",
        "/Border[0 0 1]",
        "/C[1 0 0]",
        "<<",
        ">>",
        "[",
        "]",
        "(",
        ")",
        "<",
        ">",
        "/",
        "\\string\\",
        "\\string\\351",
        "\u{e9}",
        "61",
        " ",
        "weavon:pgf:q 0 1e300 -1 0 65536 0 cm",
        "weavon:pgf:Q",
        "ps:",
        "gsave ",
        "currentpoint currentpoint translate ",
        "30 neg rotate",
        "1 1e-300 div 1e300 scale",
        " neg exch neg exch translate",
        "currentpoint grestore moveto",
        "BU.SS",
        "BU.SE",
        "BU.E",
        "/BU.L (a) def",
        "/Title (a) /Count -7 /OUT pdfmark",
        "/PageMode /X /DOCVIEW pdfmark",
        "html:<a href=\"a\">",
        "html:<a name=\"a\">",
        "html:</a>",
        "psfile=bitmap.png ",
        "llx=0 lly=0 urx=1e300 ury=1 ",
        "rwi=1e300",
    ];
    const LINKS: [&str; 13] = [
        "\\special{pdf:bann <</Subtype/Link/Dest(a)>>}",
        "\\special{pdf:eann}",
        "\\special{ps:SDict begin H.S end}",
        "\\special{ps:SDict begin H.R end}",
        "\\special{ps:SDict begin [/Subtype /Link/Dest (a) cvn H.B /ANN pdfmark end}",
        "\\special{weavon:pgf:q 1e5 1 -1 1e5 0 0 cm}",
        "\\special{ps:SDict begin BU.SS end}",
        "\\special{ps:SDict begin BU.SE end}",
        "\\special{ps: gsave currentpoint currentpoint translate 1e300 rotate neg exch neg exch translate}",
        "\\special{ps: currentpoint grestore moveto}",
        "\\special{psfile=pages.pdf llx=0 lly=0 urx=1e9 ury=1 rwi=1e300 rhi=1}",
        "\\special{html:<a href=\"\\string#a\">}",
        "\\special{html:</a>}",
    ];
    let format = saved("fonts.inc")?;
    let mut complete = 0;
    each_input(|random| {
        let mut text = String::new();
        for _ in 0..=random.below(3) {
            text += "\\shipout\\hbox{";
            for _ in 0..random.below(12) {
                match random.below(4) {
                    0 => {
                        text += "\\special{";
                        for _ in 0..random.below(12) {
                            text += random.one_of(&PARTS);
                        }
                        text += "}";
                    }
                    1 => text += random.one_of(&LINKS),
                    _ => fill(random.one_of(&HORIZONTAL), 2, random, &mut text),
                }
            }
            text += "}";
        }
        text += "\\end";
        let result = run_after(&format, text.as_bytes());
        complete += u32::from(result == Some(Ok(())));
    });
    println!("{complete} runs complete");
    assert!(complete > 0, "some pages are complete");
    Ok(())
}

const HORIZONTAL: [&str; 18] = [
    "a",
    "office ",
    "\\kern S",
    "\\hskip S plus S minus S",
    "\\hskip S plus S minus Sfil",
    "\\vrule width S height S depth S",
    "\\hbox to S{H}",
    "\\hbox spread S{H}",
    "\\raise S\\hbox{H}",
    "\\vbox to S{V}",
    "\\vtop{V}",
    "\\leaders\\hbox{H}\\hskip S plus S",
    "\\cleaders\\hbox{H}\\hskip S plus S",
    "\\xleaders\\hbox{H}\\hskip S plus S",
    "\\setbox1\\hbox{H}\\wd1=S\\ht1=S\\dp1=S\\copy1",
    "$\\left(H\\over V\\right)^{\\mkern S}$",
    "\\discretionary{H}{}{H}",
    "\\accent94 a",
];
const VERTICAL: [&str; 17] = [
    "\\kern S",
    "\\vskip S plus S minus S",
    "\\hrule width S height S depth S",
    "\\hbox to S{H}",
    "\\moveright S\\vbox to S{V}",
    "\\vbox spread S{V}",
    "\\xleaders\\vbox{V}\\vskip S plus S",
    "\\cleaders\\vbox{V}\\vskip S plus S",
    "\\hsize=S \\parindent=S\\hangindent=S\\noindent H\\par",
    "\\parshape 1 S S\\rightskip=S plus S H\\par",
    "\\tabskip=S plus S\\halign to S{\\hbox{#}&#\\cr H&H\\cr\\multispan2 H\\cr}",
    "\\insert9{V}\\count9=N \\dimen9=S\\skip9=S plus S",
    "\\setbox1\\vbox{V}\\splitmaxdepth=S\\splittopskip=S\\vsplit1 to S\\box1",
    "\\penalty N ",
    "\\parskip=S\\baselineskip=S plus S\\lineskiplimit=S\\maxdepth=S",
    "\\hoffset=S\\voffset=S",
    "\\setbox1\\vbox{V}\\ht1=S\\dp1=S\\box1",
];
const SIZES: [&str; 14] = [
    "0sp",
    "1sp",
    "2sp",
    "-1sp",
    "10pt",
    "1073741823sp",
    "1073741823sp",
    "-1073741823sp",
    "-1073741823sp",
    "500000000sp",
    "-500000000sp",
    "147483642sp",
    "\\dimen1 ",
    "\\dimen2 ",
];

fn fill(text: &str, depth: usize, random: &mut Random, out: &mut String) {
    for ch in text.chars() {
        match ch {
            'S' => *out += random.one_of(&SIZES),
            'N' => *out += random.one_of(&["0", "1000", "-10000", "2147483647", "-1"]),
            'H' | 'V' => {
                let count = if depth == 0 { 0 } else { random.below(4) };
                for _ in 0..count {
                    let part = match ch {
                        'H' => random.one_of(&HORIZONTAL),
                        _ => random.one_of(&VERTICAL),
                    };
                    fill(part, depth - 1, random, out);
                }
            }
            ch => out.push(ch),
        }
    }
}

#[test]
fn a_page_with_random_large_sizes_does_not_stop_the_process() -> Tested<()> {
    let format = saved("fonts.inc")?;
    let mut complete = 0;
    each_input(|random| {
        let mut text = String::from(
            "\\dimen1=-1073741823sp \\advance\\dimen1 by\\dimen1 \\advance\\dimen1 by-2sp
            \\dimen2=1073741823sp \\advance\\dimen2 by\\dimen2 \\advance\\dimen2 by1sp ",
        );
        for _ in 0..=random.below(3) {
            let page = [
                "\\shipout\\vbox{V}",
                "\\shipout\\hbox{H}",
                "\\vsize=S V\\eject ",
            ];
            fill(random.one_of(&page), 4, random, &mut text);
        }
        text += "\\end";
        let result = run_after(&format, text.as_bytes());
        complete += u32::from(result == Some(Ok(())));
    });
    println!("{complete} runs complete");
    assert!(complete > 0, "some programs are complete");
    Ok(())
}
