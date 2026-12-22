//! Runs the packages of `packs/latex/shims`. `tests/shims/kernel.inc` replaces
//! LaTeX, and `tools/latex.py` compares the documents in `tests/shims` with the
//! original packages.

use std::collections::BTreeMap;
use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{
    Config, Diagnostic, Encoding, Engine, Item, Limits, Point, Problem, Scaled, Segment,
};

type Tested<T> = Result<T, Box<dyn Error>>;

/// Has the test fonts, the packages and one more font with the name `script`.
struct PackHost {
    script: &'static str,
}

impl Host for PackHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        let (folder, name) = match path {
            "kernel.inc" => ("tests/shims", path),
            _ if path.ends_with(".sty") => ("../../packs/latex/shims", path),
            _ if path == self.script => ("tests/cases", "wvsymbol.tfm"),
            _ => ("tests/cases", path),
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::read(root.join(folder).join(name))
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

/// A character with its place in points. `y` is larger further up.
#[derive(Clone, Debug, PartialEq)]
struct Letter {
    character: char,
    x: f64,
    y: f64,
    font: String,
    size: f64,
}

#[derive(Debug, Default)]
struct Shown {
    letters: Vec<Letter>,
    items: Vec<Item>,
    messages: Vec<String>,
    problems: Vec<Diagnostic>,
}

impl Shown {
    fn text(&self) -> String {
        self.letters.iter().map(|letter| letter.character).collect()
    }

    fn place(&self, character: char) -> Tested<(f64, f64)> {
        let found = self
            .letters
            .iter()
            .find(|letter| letter.character == character);
        let letter = found.ok_or_else(|| format!("no {character} in {:?}", self.text()))?;
        Ok((letter.x, letter.y))
    }
}

fn points(size: Scaled) -> f64 {
    f64::from(size.0) / 65_536.0
}

/// Runs the text of one page. The first line of the text has the place 0, 0.
fn show_with(script: &'static str, packages: &str, text: &str) -> Tested<Shown> {
    let mut host = PackHost { script };
    let config = Config {
        encoding: Encoding::Bytes,
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config)?;
    let program = format!(
        "\\input kernel.inc \\catcode`\\@=12 {packages}\n\
         \\setbox9\\vtop{{\\hsize=200pt \\parindent=0pt {text}}}\n\
         \\setbox8\\hbox{{\\box9}}\\ht8=0pt \\shipout\\box8 \\csname end@\\endcsname\n"
    );
    engine.push_text("document", program)?;
    let mut shown = Shown::default();
    while let Some(page) = engine.next_page()? {
        shown.items.extend_from_slice(page.items());
    }
    for item in &shown.items {
        let (character, at, font, size) = match item {
            Item::Glyph { font, code, at } => {
                let info = engine.font_info(*font).ok_or("the font is known")?;
                (char::from(*code), at, info.name, info.size)
            }
            Item::Character {
                character,
                size,
                at,
            } => (*character, at, "", *size),
            _ => continue,
        };
        shown.letters.push(Letter {
            character,
            x: points(at.x),
            y: -points(at.y),
            font: font.to_owned(),
            size: points(size),
        });
    }
    shown.messages = engine.messages().to_vec();
    shown.problems = engine.diagnostics().to_vec();
    Ok(shown)
}

fn show(packages: &str, text: &str) -> Tested<Shown> {
    let shown = show_with("", packages, text)?;
    assert_eq!(shown.problems, [], "{text}");
    Ok(shown)
}

fn assert_near(found: &[f64], expected: &[f64]) {
    let near = found.len() == expected.len()
        && found
            .iter()
            .zip(expected)
            .all(|(found, expected)| (found - expected).abs() < 0.01);
    assert!(near, "{found:?} and not {expected:?}");
}

#[test]
fn a_unit_has_its_space_and_its_font() -> Tested<()> {
    // The width of the 3 is 6.945pt, and the kernel has 2pt for a thin space.
    let shown = show(r"\usepackage{units}", r"\unit[3]{M}")?;
    assert_eq!(shown.text(), "3M");
    assert_near(&[shown.place('M')?.0], &[8.945]);
    let shown = show(r"\usepackage[loose]{units}", r"\unit[3]{M}")?;
    assert_near(&[shown.place('M')?.0], &[6.945 + 3.333]);
    let shown = show(r"\usepackage{units}", r"$\unit{M}$")?;
    // The letter has the font of the text and not the font of the formula.
    assert_near(&[shown.letters[0].size], &[10.0]);
    Ok(())
}

#[test]
fn a_fraction_has_a_high_numerator_or_the_size_of_the_text() -> Tested<()> {
    let sizes = |shown: &Shown| -> Vec<_> { shown.letters.iter().map(|one| one.size).collect() };
    let heights = |shown: &Shown| -> Vec<_> { shown.letters.iter().map(|one| one.y).collect() };
    for package in [r"\usepackage{nicefrac}", r"\usepackage{units}"] {
        let shown = show(package, r"\nicefrac{1}{2}")?;
        assert_eq!(shown.text(), "1/2");
        assert_near(&sizes(&shown), &[7.0, 10.0, 7.0]);
        // The top of a letter of 7pt is at the top of a letter of 10pt.
        assert_near(&heights(&shown), &[6.944 - 4.861, 0.0, 0.0]);
    }
    let shown = show(r"\usepackage[ugly]{units}", r"\unitfrac[4]{1}{2}")?;
    assert_eq!(shown.text(), "41/2");
    assert_near(&sizes(&shown), &[10.0; 4]);
    assert_near(&heights(&shown), &[0.0; 4]);
    let warning = "nicefrac warning, A fraction in text has the option `ugly'";
    assert!(shown.messages[0].starts_with(warning));
    Ok(())
}

#[test]
fn a_comment_has_no_effect_and_an_included_comment_runs() -> Tested<()> {
    let shown = show(
        r"\usepackage{comment}\includecomment{shown}\excludecomment{hidden}%
          \specialcomment{answer}{(}{)}",
        "A\\begin{comment} \\undefined\n\\undefined { \\end{shown} %\n\\end{comment}\n\
         E\\begin{shown}\nG\n\\end{shown}\n\\begin{hidden}\nH\n\\end{hidden}\n\
         \\begin{answer}\nI\n\\end{answer}\nJ\\excludecomment{shown}\n\
         \\begin{shown}\nK\n\\end{shown}\nL",
    )?;
    assert_eq!(shown.text(), "AEG(I)JL");
    Ok(())
}

#[test]
fn a_script_letter_has_the_script_font_of_the_installation() -> Tested<()> {
    for (file, name) in [("rsfs10.tfm", "rsfs10"), ("eusm10.tfm", "eusm10")] {
        let shown = show_with(file, r"\usepackage{mathrsfs}", r"$\mathscr{L}M$")?;
        assert_eq!(shown.problems, []);
        assert_eq!(shown.text(), "LM");
        assert_eq!(shown.letters[0].font, name);
        assert_eq!(shown.letters[1].font, "wvtext");
    }
    Ok(())
}

/// Returns the start of each character in a line.
fn starts(shown: &Shown) -> Vec<f64> {
    shown.letters.iter().map(|letter| letter.x).collect()
}

#[test]
fn a_chinese_character_has_a_square_and_a_latin_character_has_its_font() -> Tested<()> {
    // The mark after the Q is not Chinese, and the document defines it.
    let quote = r"\def”{)}";
    for package in ["CJK", "CJKutf8"] {
        let shown = show(
            &format!(r"\usepackage{{{package}}}{quote}"),
            r"\begin{CJK}{UTF8}{gbsn}A中 文，Q”𠀀\end{CJK}",
        )?;
        assert_eq!(shown.text(), "A中文，Q)𠀀");
        assert_eq!(shown.letters[1].size, 10.0);
        // The space of the source is a space of 3.333pt.
        assert_near(&starts(&shown)[..4], &[0.0, 7.778, 21.111, 31.111]);
    }
    let shown = show(
        r"\usepackage{CJKutf8}",
        r"\begin{CJK*}{UTF8}{gbsn}A中 文\bfseries 中\end{CJK*}",
    )?;
    // The starred form ignores the space, and three copies make the bold form.
    assert_eq!(shown.text(), "A中文中中中");
    assert_near(
        &starts(&shown),
        &[0.0, 7.778, 17.778, 27.778, 27.928, 28.078],
    );
    Ok(())
}

#[test]
fn a_line_does_not_start_or_end_with_a_wrong_sign() -> Tested<()> {
    let shown = show(
        r"\usepackage{CJKutf8}",
        r"\hsize=42pt \emergencystretch=30pt \begin{CJK}{UTF8}{gbsn}中中中中，中中（中文\par\end{CJK}",
    )?;
    let mut lines: Vec<(f64, String)> = Vec::new();
    for letter in &shown.letters {
        match lines.last_mut() {
            Some((y, line)) if *y == letter.y => line.push(letter.character),
            _ => lines.push((letter.y, letter.character.into())),
        }
    }
    let lines: Vec<_> = lines.into_iter().map(|(_, line)| line).collect();
    assert_eq!(lines, ["中中中", "中，中中", "（中文"]);
    Ok(())
}

#[test]
fn an_encoding_that_is_not_utf_8_is_a_problem() -> Tested<()> {
    let shown = show_with(
        "",
        r"\usepackage{CJK}",
        r"\begin{CJK}{GBK}{song}中\end{CJK}",
    )?;
    assert_eq!(shown.text(), "中");
    let problems: Vec<_> = shown.problems.iter().map(|one| one.problem).collect();
    assert_eq!(problems, [Problem::ErrorMessage]);
    assert!(
        shown.problems[0]
            .detail
            .contains("The encoding `GBK' is not available")
    );
    Ok(())
}

/// A straight line of a diagram with its ends in points.
#[derive(Debug)]
struct Line {
    ends: [f64; 4],
    dashes: usize,
}

fn end(point: Point) -> [f64; 2] {
    [points(point.x), -points(point.y)]
}

/// Returns the straight lines and the first points of the curves.
fn lines(shown: &Shown) -> (Vec<Line>, Vec<[f64; 2]>) {
    let (mut lines, mut curves) = (Vec::new(), Vec::new());
    for item in &shown.items {
        let Item::Drawing(drawing) = item else {
            continue;
        };
        let dashes = drawing
            .stroke
            .as_ref()
            .map_or(0, |line| line.dash.lengths.len());
        match drawing.path[..] {
            [Segment::Move(from), Segment::Line(to)] => {
                let ([x, y], [u, v]) = (end(from), end(to));
                let ends = [x, y, u, v];
                lines.push(Line { ends, dashes });
            }
            [Segment::Move(from), Segment::Curve(..), ..] => curves.push(end(from)),
            _ => {}
        }
    }
    (lines, curves)
}

/// Returns the lines of a diagram of the package xy.
fn diagram(text: &str) -> Tested<(Shown, Vec<Line>, Vec<[f64; 2]>)> {
    let shown = show(r"\usepackage[all]{xy}", text)?;
    let (lines, curves) = lines(&shown);
    Ok((shown, lines, curves))
}

// The sizes of the letters in a formula with the test fonts.
const A: f64 = 8.556;
const B: f64 = 4.889;
const C: f64 = 7.028;
const HEIGHT: f64 = 7.639;
/// The height of the axis of a formula.
const AXIS: f64 = 2.5;

#[test]
fn the_entries_of_a_matrix_have_equal_distances() -> Tested<()> {
    let (shown, ..) = diagram(r"$\xymatrix{A & B\\ C}$")?;
    let (a, b, c) = (shown.place('A')?, shown.place('B')?, shown.place('C')?);
    // Each entry has a margin of 3pt, and the columns and rows have 24pt
    // between them.
    let column = 3.0 + A + 3.0 + 24.0 + 3.0;
    assert_near(&[a.0, a.1, b.0, b.1], &[3.0, 0.0, column, 0.0]);
    let row = 3.0 + 24.0 + 3.0 + HEIGHT;
    assert_near(&[c.0, c.1], &[3.0 + (A - C) / 2.0, -row]);

    let (shown, ..) = diagram(r"\jot=5pt $\xymatrix{A & B}$")?;
    let (a, b) = (shown.place('A')?, shown.place('B')?);
    assert_near(&[a.0, b.0], &[5.0, 5.0 + A + 5.0 + 24.0 + 5.0]);

    let (shown, ..) = diagram(r"$\xymatrix@R=5pt@C=30pt@M=0pt{A & B\\ C}$")?;
    let (b, c) = (shown.place('B')?, shown.place('C')?);
    assert_near(&[b.0, c.1], &[A + 30.0, -HEIGHT - 5.0]);
    Ok(())
}

#[test]
fn a_blank_text_after_the_last_row_of_a_matrix_is_not_a_row() -> Tested<()> {
    let height = |matrix: &str| -> Tested<f64> {
        let text = format!(
            r"\setbox0\hbox{{$\xymatrix{{{matrix}}}$}}\vrule height\ht0 depth\dp0 width1pt"
        );
        let (shown, ..) = diagram(&text)?;
        match &shown.items[..] {
            [Item::Rule { height, .. }] => Ok(points(*height)),
            items => Err(format!("not one rule: {items:?}").into()),
        }
    };
    let (two, three) = (height(r"A\\ B")?, height(r"A\\ B\\ {}")?);
    assert!(three > two + 24.0, "{two} {three}");
    assert_near(
        &[
            height(r"A\\ B\\")?,
            height("A\\\\ B\\\\\n")?,
            height(r"A\\ B\\ \\ ")?,
        ],
        &[two, two, three],
    );
    Ok(())
}

#[test]
fn an_arrow_goes_from_edge_to_edge() -> Tested<()> {
    let (_, lines, tips) = diagram(r"$\xymatrix{A \ar[r] & B}$")?;
    let (left, right) = (3.0 + A + 3.0, 3.0 + A + 3.0 + 24.0);
    let [line] = &lines[..] else {
        return Err(format!("not one line: {lines:?}").into());
    };
    assert_near(&line.ends, &[left, AXIS, right, AXIS]);
    assert_eq!(line.dashes, 0);
    // The tip has two curves from the end of the line.
    assert_near(tips.as_flattened(), &[right, AXIS, right, AXIS]);

    let (_, lines, tips) = diagram(r"$\xymatrix{A \ar@<4pt>[r] & B}$")?;
    assert_near(&lines[0].ends, &[left, AXIS + 4.0, right, AXIS + 4.0]);
    assert_eq!(tips.len(), 2);
    Ok(())
}

#[test]
fn a_label_has_its_distance_to_the_arrow() -> Tested<()> {
    let (shown, lines, _) = diagram(r"$\xymatrix{A \ar[r]^X_Y|{I} & B}$")?;
    let (x, y) = (shown.place('X')?, shown.place('Y')?);
    assert_near(&[x.1, y.1], &[AXIS + 3.0, AXIS - 3.0 - 4.861]);
    // The label I is on the arrow, so the arrow has two parts.
    let i = shown.place('I')?.0;
    let [first, second] = &lines[..] else {
        return Err(format!("not two lines: {lines:?}").into());
    };
    assert!(first.ends[2] <= i && i < second.ends[0], "{i} {lines:?}");
    Ok(())
}

#[test]
fn the_style_of_an_arrow_selects_its_lines() -> Tested<()> {
    for (style, count, dashes, tips) in [
        ("{-}", 1, 0, 0),
        ("{-->}", 1, 2, 2),
        ("{.>}", 1, 2, 2),
        ("{=}", 2, 0, 0),
        ("{=>}", 2, 0, 1),
        // The tip of a triple line has one more line in its middle.
        ("3{->}", 4, 0, 1),
        ("{}", 0, 0, 0),
        // The bar of the tail is a line.
        ("{|->}", 2, 0, 2),
        ("{->>}", 1, 0, 4),
        ("{^{(}->}", 1, 0, 3),
    ] {
        let (_, lines, curves) = diagram(&format!(r"$\xymatrix{{A \ar@{style}[r] & B}}$"))?;
        assert_eq!((lines.len(), curves.len()), (count, tips), "{style}");
        assert!(lines.iter().all(|line| line.dashes == dashes), "{style}");
    }
    let (_, lines, curves) = diagram(r"$\xymatrix{A \ar@{~}[r] & B}$")?;
    assert!(lines.is_empty() && curves.len() > 3, "{curves:?}");
    Ok(())
}

#[test]
fn a_picture_has_objects_at_its_places() -> Tested<()> {
    let (shown, lines, _) = diagram(
        r#"\xy 0;<1pt,0pt>:(0,0)*{A}="a"; (60,20)*+[F]{B} **\dir{-};
           "a"+(0,40)*{C}; (30,40)**{}?(.5)*{X}\endxy"#,
    )?;
    let (a, b, c) = (shown.place('A')?, shown.place('B')?, shown.place('C')?);
    // An object has its center at its place.
    let [across, up] = [b.0 + B / 2.0 - a.0 - A / 2.0, b.1 - a.1];
    assert_near(&[across, up], &[60.0, 20.0]);
    assert_near(&[c.0 + C / 2.0 - a.0 - A / 2.0, c.1 - a.1], &[0.0, 40.0]);
    // The X is in the middle between the C and the place 30, 40.
    let x = shown.place('X')?;
    assert_near(&[x.1 - c.1], &[0.0]);
    assert!(x.0 > c.0 + 10.0 && x.0 < c.0 + 20.0);
    // The line ends at the frame of the B.
    let [line] = &lines[..] else {
        return Err(format!("not one line: {lines:?}").into());
    };
    assert_near(&[line.ends[2]], &[b.0 - 3.0]);
    let frames = shown.items.iter().filter(|item| {
        matches!(item, Item::Drawing(drawing) if drawing.path.last() == Some(&Segment::Close))
    });
    assert_eq!(frames.count(), 1);
    Ok(())
}

#[test]
fn the_rows_of_a_text_have_one_center() -> Tested<()> {
    let (shown, ..) = diagram(r"\xy *\txt{A\\BCA}\endxy")?;
    let (a, b) = (shown.place('A')?, shown.place('B')?);
    assert_eq!(shown.text(), "ABCA");
    let (small, wide) = (7.778, 4.445 + 6.389 + 7.778);
    assert_near(&[a.0 - b.0, a.1 - b.1], &[(wide - small) / 2.0, 11.0]);
    Ok(())
}

#[test]
fn an_arrow_without_a_target_is_a_problem() -> Tested<()> {
    let text = r"$\xymatrix{A \ar[r] \\ B}$";
    let shown = show_with("", r"\usepackage{xy}\xyoption{all}", text)?;
    assert_eq!(shown.text(), "AB");
    let [problem] = &shown.problems[..] else {
        return Err(format!("not one problem: {:?}", shown.problems).into());
    };
    assert_eq!(problem.problem, Problem::ErrorMessage);
    assert!(problem.detail.contains("There is no entry 1,2"));
    Ok(())
}

#[test]
fn a_part_that_is_not_available_gives_a_warning() -> Tested<()> {
    let shown = show(r"\usepackage[all,knot]{xy}", "")?;
    assert_eq!(
        shown.messages,
        ["xy warning, The option `knot' is not available"]
    );
    let shown = show(r"\usepackage[all]{xy}", r"$\xymatrix{A \ar@{-?}[r] & B}$")?;
    assert_eq!(shown.messages, ["xy warning, The tip {?} is not available"]);
    assert_eq!(shown.text(), "AB");
    Ok(())
}

/// Has the files of a TeX installation after the packages of this repository.
#[derive(Default)]
struct TreeHost(BTreeMap<String, PathBuf>);

impl TreeHost {
    fn add(&mut self, folder: &Path) -> io::Result<()> {
        for entry in std::fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                self.add(&path)?;
            } else if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                self.0.entry(name.to_owned()).or_insert(path);
            }
        }
        Ok(())
    }
}

impl Host for TreeHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        std::fs::read(self.0.get(path).ok_or(io::ErrorKind::NotFound)?)
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

#[test]
#[ignore = "needs WEAVON_TEXLIVE, the root folder of a TeX Live installation"]
fn each_document_runs_with_latex() -> Tested<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let installation = std::env::var("WEAVON_TEXLIVE")?;
    let mut host = TreeHost::default();
    host.add(&root.join("../../packs/latex"))?;
    for folder in ["texmf-var/tex", "texmf-dist/tex", "texmf-dist/fonts/tfm"] {
        host.add(&Path::new(&installation).join(folder))?;
    }
    let config = Config {
        encoding: Encoding::Bytes,
        limits: Limits {
            steps: 2_000_000_000,
            ..Limits::default()
        },
        ..Config::default()
    };
    let format = {
        let mut engine = Engine::new(&mut host, config.clone())?;
        let kernel =
            std::fs::read(Path::new(&installation).join("texmf-dist/tex/latex/base/latex.ltx"))?;
        engine.start_job("latex", &kernel)?;
        while engine.next_page()?.is_some() {}
        engine.save_format()?
    };
    let mut documents = 0;
    for folder in ["tests/shims", "tests/drawings"] {
        for entry in std::fs::read_dir(root.join(folder))? {
            let path = entry?.path();
            if path.extension().is_none_or(|extension| extension != "tex") {
                continue;
            }
            let mut engine = Engine::load_format(&mut host, config.clone(), &format)?;
            engine.start_job("document", &std::fs::read(&path)?)?;
            let mut pages = 0;
            while engine.next_page()?.is_some() {
                pages += 1;
            }
            engine.finish()?;
            assert_eq!(engine.diagnostics(), [], "{}", path.display());
            assert!(pages > 0, "{}", path.display());
            documents += 1;
        }
    }
    assert_eq!(documents, 14);
    Ok(())
}
