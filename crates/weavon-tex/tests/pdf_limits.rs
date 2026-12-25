//! Runs hostile programs and picture files in the PDF mode. Each run ends with
//! a result, a reported problem or a limit.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use weavon_core::{Host, Timestamp};
use weavon_tex::{
    Config, DisplayItem, DisplayPage, Engine, Graphic, Halt, Limit, Limits, Problem, Segment,
};

const SETUP: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \pdfoutput=1 \font\f=wvtext \f ";

#[derive(Default)]
struct FileHost(BTreeMap<String, Vec<u8>>);

impl FileHost {
    fn with(name: &str, bytes: impl Into<Vec<u8>>) -> Self {
        FileHost(BTreeMap::from([(name.to_owned(), bytes.into())]))
    }
}

impl Host for FileHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        if path == "wvtext.tfm" {
            return Ok(include_bytes!("cases/wvtext.tfm").into());
        }
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn current_time(&mut self) -> Timestamp {
        Timestamp::default()
    }
}

struct Outcome {
    end: Result<Vec<DisplayPage>, Halt>,
    problems: Vec<Problem>,
    steps: u64,
}

fn run_with(mut host: FileHost, program: &str, limits: Limits) -> Result<Outcome, Halt> {
    let config = Config {
        limits,
        ..Config::default()
    };
    let mut engine = Engine::new(&mut host, config)?;
    engine.push_text("test", format!("{SETUP}{program}\\end"))?;
    let end = engine.display_pages().collect();
    Ok(Outcome {
        end,
        problems: engine.diagnostics().iter().map(|one| one.problem).collect(),
        steps: engine.steps(),
    })
}

fn run(program: &str) -> Result<Outcome, Halt> {
    run_with(FileHost::default(), program, Limits::default())
}

fn small() -> Limits {
    Limits {
        live_bytes: 1 << 22,
        output_bytes: 1 << 22,
        steps: 50_000_000,
        ..Limits::default()
    }
}

#[test]
fn an_error_of_a_pdf_command_is_a_problem_and_the_run_continues() -> Result<(), Halt> {
    let page = r"\shipout\hbox{\pdfliteral{q Q}}";
    for (program, problems) in [
        (
            format!(r"{page}\pdfoutput=0 {page}"),
            vec![Problem::LatePdfOutput],
        ),
        (
            r"\setbox1\hbox{\pdfrefximage99 \pdfrefxform99 \pdfrefobj99 }".into(),
            vec![Problem::MissingObject; 3],
        ),
        (r"\pdfximage{no.png}".into(), vec![Problem::FileNotFound]),
        (r"\pdfximage{bad.png}".into(), vec![Problem::BadImage]),
        (
            r"\setbox1\hbox{\pdfcolorstack9 push{0 g}}".into(),
            vec![Problem::BadColorStack],
        ),
        (
            r"\shipout\hbox{\pdfcolorstack0 pop}".into(),
            vec![Problem::EmptyColorStack],
        ),
        (
            r"\shipout\hbox{\pdfendlink}".into(),
            vec![Problem::UnbalancedLink],
        ),
        (
            r"\shipout\hbox{\pdfrestore}".into(),
            vec![Problem::UnbalancedSave],
        ),
        (
            r"\shipout\hbox{\pdfsave}".into(),
            vec![Problem::UnbalancedSave],
        ),
        (
            r"\shipout\hbox{\pdfsetmatrix{1 2}\pdfsetmatrix{1 0 0 1e999}}".into(),
            vec![Problem::BadPdfOperand; 2],
        ),
        (
            r"\setbox1\hbox{\pdfstartlink goto name{x}\pdfendlink}\immediate\pdfxform1 ".into(),
            vec![Problem::MarkInForm; 2],
        ),
        (r"\pdfxform1 ".into(), vec![Problem::MissingBox]),
    ] {
        let host = FileHost::with("bad.png", &b"\x89PNG\r\n\x1a\nxxxx"[..]);
        let found = run_with(host, &program, Limits::default())?;
        assert_eq!(found.problems, problems, "{program}");
        assert!(found.end.is_ok(), "{program}");
    }
    Ok(())
}

fn forms(count: usize, uses: &str) -> String {
    let start = r"\setbox1\hbox to0pt{a\hskip0pt minus1fil}\pdfxform1 \count1=\pdflastxform ";
    let next = format!(r"\setbox1\hbox{{{uses}}}\pdfxform1 \count1=\pdflastxform ");
    format!(
        r"{start}{}\shipout\hbox{{\pdfrefxform\count1 }}",
        next.repeat(count)
    )
}

fn painted(items: &[DisplayItem]) -> u64 {
    let count = |item: &DisplayItem| match item {
        DisplayItem::Form { form, .. } => painted(&form.items),
        _ => 1,
    };
    items.iter().map(count).sum()
}

#[test]
fn a_form_that_many_forms_use_has_its_items_one_time() -> Result<(), Halt> {
    let twice = r"\pdfrefxform\count1 \pdfrefxform\count1 ";
    let found = run(&forms(12, twice))?;
    let pages = found.end.expect("the page has forms");
    assert_eq!(painted(&pages[0].items), 1 << 12);

    let (few, many) = (run(&forms(20, twice))?, run(&forms(40, twice))?);
    assert!(many.end.is_ok());
    assert!(many.steps < 3 * few.steps, "{} {}", few.steps, many.steps);
    Ok(())
}

#[test]
fn forms_in_forms_obey_the_nesting_of_boxes() -> Result<(), Halt> {
    const BOXES_PER_FORM: usize = 2;
    let deepest = Limits::default().box_nesting / BOXES_PER_FORM;
    let once = r"\pdfrefxform\count1 ";
    assert!(run(&forms(deepest - 2, once))?.end.is_ok());
    let found = run(&forms(deepest + 1, once))?;
    assert_eq!(found.end.err(), Some(Halt::Limit(Limit::BoxNesting)));
    Ok(())
}

#[test]
fn each_flood_of_pdf_commands_reaches_a_limit() -> Result<(), Halt> {
    let loop_over = |body: &str| format!(r"\def\a{{{body}\a}}\a");
    let in_box = |body: &str| format!(r"\setbox1\hbox{{{}}}", loop_over(body));
    let many = |body: &str| {
        let small = format!(r"\hbox to1sp{{{body}\hskip0pt minus1fil}}");
        format!(r"\shipout\hbox{{\leaders{small}\hskip16000pt}}")
    };
    let pages_with = |special: &str| {
        let page = loop_over(&format!(r"\shipout\hbox{{\special{{{special}}}}}"));
        format!(r"\pdfoutput=0 {page}")
    };
    for program in [
        in_box(r"\pdfcolorstack0 push{0 g}"),
        in_box(r"\pdfliteral{q}"),
        in_box(r"\pdfsave"),
        in_box(r"\pdfstartlink goto name{x}"),
        in_box(r"\pdfdest name{x} fit"),
        loop_over(r"\count1=\pdfcolorstackinit page{0 g}"),
        loop_over(r"\pdfobj{x}"),
        loop_over(r"\pdfobj reserveobjnum"),
        loop_over(r"\immediate\pdfobj{x}"),
        loop_over(r"\pdfximage{a.png}"),
        loop_over(r"\setbox1\hbox{}\pdfxform1 "),
        loop_over(r"\setbox1\hbox{}\immediate\pdfxform1 "),
        loop_over(r"\pdfoutline goto name{x}{x}"),
        loop_over(r"\pdfinfo{x}"),
        loop_over(r"\pdfcatalog{x}"),
        loop_over(r"\pdfmapline{x}"),
        loop_over(r"\count1=\pdfpageref\count2 \advance\count2 1 "),
        many(r"\pdfcolorstack0 push{0 g 1 1 m}"),
        many(r"\pdfliteral{q 0 0 m 1 1 l}"),
        many(r"\pdfsave\pdfsetmatrix{2 0 0 2}"),
        many(r"\pdfstartlink goto name{x}"),
        many(r"\pdfannot{x}"),
        many(r"\pdfliteral{0 0 m 1 1 l 2 2 l S /x gs}"),
        many(r"\pdfliteral direct{}\pdfrefximage\count9 "),
        pages_with("ps:SDict begin [/Dest (a) cvn/Title (b) /OUT pdfmark end"),
        pages_with("ps:SDict begin [/Title (b) /DOCINFO pdfmark end"),
        pages_with("psfile=a.png llx=0 lly=0 urx=1 ury=1"),
        pages_with(r#"html:<a name="b">"#),
    ] {
        let image = [
            &b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0"[..],
            &[0; 4],
            b"\0\0\0\0IDAT\0\0\0\0",
        ];
        let host = FileHost::with("a.png", image.concat());
        let program = format!(r"\pdfximage{{a.png}}\count9=\pdflastximage {program}");
        let found = run_with(host, &program, small())?;
        let name = &program[39..program.len().min(139)];
        assert!(
            matches!(
                found.end,
                Err(Halt::Limit(
                    Limit::LiveBytes | Limit::OutputBytes | Limit::Steps
                ))
            ),
            "{name}: {:?} {:?}",
            found.end.map(|pages| pages.len()),
            &found.problems[..found.problems.len().min(3)],
        );
    }
    Ok(())
}

#[test]
fn the_colors_of_a_stack_are_live_bytes() -> Result<(), Halt> {
    let push = r"\hbox to1sp{\pdfcolorstack0 push{0 g}\hskip0pt minus1fil}";
    let program = format!(r"\shipout\hbox{{\leaders{push}\hskip100pt}}");
    let found = run_with(FileHost::default(), &program, small())?;
    assert_eq!(found.end.err(), Some(Halt::Limit(Limit::LiveBytes)));
    Ok(())
}

#[test]
fn each_copy_of_a_literal_is_output() -> Result<(), Halt> {
    let run_with_copies = |copies: usize| {
        let longer = r"\edef\b{\b\b}".repeat(16);
        let literal = r"\hbox to1pt{\pdfliteral{\b}\hskip0pt minus1fil}";
        let program =
            format!(r"\def\b{{x}}{longer}\shipout\hbox{{\leaders{literal}\hskip{copies}pt}}");
        run_with(FileHost::default(), &program, small()).map(|found| found.end.err())
    };
    assert_eq!(run_with_copies(4)?, None);
    let limit = Some(Halt::Limit(Limit::OutputBytes));
    assert_eq!(run_with_copies(80)?, limit);
    Ok(())
}

#[test]
fn open_links_pay_for_each_box() -> Result<(), Halt> {
    let steps = |links: usize| {
        let open = r"\pdfstartlink goto name{x}".repeat(links);
        let boxes = r"\hbox{\kern0pt}".repeat(1_000);
        let found = run(&format!(r"\shipout\hbox{{{open}\hbox{{{boxes}}}}}"))?;
        found.end.map(|_| found.steps)
    };
    let (none, many) = (steps(0)?, steps(1_000)?);
    // Each box reads the open links at its start and at its end.
    assert!(many - none > 2_000_000, "{none} {many}");
    Ok(())
}

#[test]
fn a_closed_path_has_its_current_point_at_once() -> Result<(), Halt> {
    let time_of = |operator: &str| -> Result<Duration, Halt> {
        let line = format!("{operator} 1 1 1 1 v ").repeat(1 << 12);
        let longer = r"\edef\b{\b\b}".repeat(5);
        let program =
            format!(r"\def\b{{{line}}}{longer}\shipout\hbox{{\pdfliteral{{0 0 m \b n}}}}");
        let start = Instant::now();
        assert!(run(&program)?.end.is_ok());
        Ok(start.elapsed())
    };
    let (open, closed) = (time_of("0 0 l")?, time_of("h")?);
    assert!(closed < 20 * open, "{open:?} {closed:?}");
    Ok(())
}

#[test]
fn a_curve_after_a_closed_part_starts_where_the_part_starts() -> Result<(), Halt> {
    let part = |x: u32| format!("{x} 0 m 5 5 l h 6 6 7 7 v h 8 8 9 9 v ");
    let found = run(&format!(
        r"\shipout\hbox{{\pdfliteral{{{}{}S}}}}",
        part(1),
        part(2)
    ))?;
    let pages = found.end.expect("the path fits on a page");
    let [DisplayItem::Graphic(Graphic::Drawing(drawing))] = &pages[0].items[..] else {
        panic!("{:?} is not one path", pages[0].items);
    };
    let mut start = None;
    let mut curves = 0;
    for segment in drawing.path.iter() {
        match segment {
            Segment::Move(at) => start = Some(*at),
            Segment::Curve(first, ..) => {
                assert_eq!(Some(*first), start);
                curves += 1;
            }
            _ => {}
        }
    }
    assert_eq!(curves, 4);
    Ok(())
}

#[test]
fn each_test_for_a_primitive_pays_for_the_search() -> Result<(), Halt> {
    let steps = |tests: usize| {
        let found = run(&r"\ifpdfprimitive\relax\fi".repeat(tests))?;
        found.end.map(|_| found.steps)
    };
    let extra = steps(1_000)? - steps(0)?;
    assert!(extra > 64_000, "{extra}");
    Ok(())
}

#[test]
fn a_normal_deviate_pays_for_each_try() -> Result<(), Halt> {
    let mut steps_of_length = BTreeMap::<usize, BTreeSet<u64>>::new();
    for seed in 10..60 {
        let mut host = FileHost::default();
        let mut engine = Engine::new(&mut host, Config::default())?;
        let number = r"\edef\x{\pdfnormaldeviate}\immediate\write16{\x}";
        engine.push_text(
            "test",
            format!(r"{SETUP}\pdfsetrandomseed{seed} {number}\end"),
        )?;
        engine.run_text()?;
        let digits = engine.messages().concat().len();
        let steps = engine.steps();
        steps_of_length.entry(digits).or_default().insert(steps);
    }
    let most = steps_of_length.values().map(BTreeSet::len).max();
    assert!(most > Some(1), "{steps_of_length:?}");
    Ok(())
}

#[test]
fn the_numbers_of_a_literal_stay_in_their_range() -> Result<(), Halt> {
    let huge = "1".repeat(400);
    let program = format!(
        r"\shipout\hbox{{\pdfliteral{{q {huge} 0 0 {huge} {huge} -{huge} cm 0 0 m {huge} -{huge} l
          {huge} w S {huge} {huge} {huge} rg 0 0 {huge} {huge} re f [{huge} 1] {huge} d Q}}a}}
        \shipout\hbox{{\pdfliteral{{1e999 nan inf - . + 1 2 3 m ( [ << >> ] )}}a\pdfliteral{{(((}}}}"
    );
    let found = run(&program)?;
    let pages = found.end.expect("the numbers are not a limit");
    assert_eq!(pages.len(), 2);
    Ok(())
}

#[test]
fn a_length_out_of_range_keeps_its_direction() -> Result<(), Halt> {
    let found = run(r"\shipout\hbox{\pdfliteral{0 0 m 99999 0 l S}}")?;
    let pages = found.end.expect("the line fits on a page");
    let [DisplayItem::Graphic(Graphic::Drawing(line))] = &pages[0].items[..] else {
        panic!("{:?} is not one line", pages[0].items);
    };
    let [Segment::Move(start), Segment::Line(end)] = line.path[..] else {
        panic!("{:?} is not one line", line.path);
    };
    assert!(start.x < end.x, "{start:?} {end:?}");
    Ok(())
}

#[test]
fn the_values_of_a_long_text_have_a_limit() -> Result<(), Halt> {
    let run_with_values = |doublings: usize| {
        let longer = r"\edef\b{\b\b}".repeat(doublings);
        let link = r"\pdfstartlink attr{\b}goto name{x}\pdfendlink";
        let program = format!(r"\def\b{{[] }}{longer}\shipout\hbox{{{link}}}");
        run_with(FileHost::default(), &program, small()).map(|found| found.end.err())
    };
    assert_eq!(run_with_values(14)?, None);
    let limit = Some(Halt::Limit(Limit::LiveBytes));
    assert_eq!(run_with_values(16)?, limit);
    Ok(())
}

fn pdf(objects: &[(u32, &str)], root: u32) -> Vec<u8> {
    let mut text = "%PDF-1.4\n".to_owned();
    for (number, value) in objects {
        text += &format!("{number} 0 obj\n{value}\nendobj\n");
    }
    (text + &format!("trailer\n<</Root {root} 0 R>>\nstartxref\n0\n%%EOF")).into()
}

fn page_count(file: Vec<u8>) -> Result<(String, Vec<Problem>), Halt> {
    let mut host = FileHost::with("a.pdf", file);
    let mut engine = Engine::new(&mut host, Config::default())?;
    let program = r"\pdfximage{a.pdf}\number\pdflastximagepages\end";
    engine.push_text("test", format!("{SETUP}{program}"))?;
    let text = engine.run_text()?.trim().to_owned();
    let problems = engine.diagnostics().iter().map(|one| one.problem);
    Ok((text, problems.collect()))
}

#[test]
fn a_page_tree_with_a_loop_has_an_end() {
    let page = "<</Type/Page/MediaBox[0 0 9 9]>>";
    let catalog = (1, "<</Pages 2 0 R>>");
    let kids = |kids: &'static str| (2, kids);
    for (objects, pages) in [
        (vec![catalog, kids("<</Kids[2 0 R 3 0 R]>>"), (3, page)], 1),
        (
            vec![catalog, kids("<</Kids[3 0 R 3 0 R 3 0 R]>>"), (3, page)],
            1,
        ),
        (
            vec![
                catalog,
                kids("<</Kids[4 0 R 3 0 R]>>"),
                (3, page),
                (4, "<</Kids 5 0 R>>"),
                (5, "[2 0 R 4 0 R 6 0 R]"),
                (6, page),
            ],
            2,
        ),
        (
            vec![
                catalog,
                kids("<</Kids[3 0 R]/MediaBox 4 0 R/Rotate 4 0 R>>"),
                (3, "<</Type/Page>>"),
                (4, "4 0 R"),
            ],
            1,
        ),
    ] {
        let expected = Ok((pages.to_string(), vec![]));
        assert_eq!(page_count(pdf(&objects, 1)), expected, "{objects:?}");
    }
    for (objects, root) in [
        (vec![], 1),
        (vec![(1, "<</Pages 1 0 R/Kids[1 0 R]>>")], 1),
        (vec![(1, "1 0 R")], 1),
        (vec![catalog, kids("<</Kids 2 0 R>>")], 1),
        (vec![catalog], 9),
        (vec![catalog, kids("<</MediaBox[0 0 0 0]/Type/Page>>")], 1),
    ] {
        let found = page_count(pdf(&objects, root)).map(|(_, problems)| problems);
        assert_eq!(found, Ok(vec![Problem::BadImage]), "{objects:?}");
    }
}

#[test]
fn a_cut_or_changed_pdf_file_has_an_end() {
    let file = include_bytes!("pdf/packed.pdf");
    assert_eq!(page_count(file.to_vec()), Ok(("1".to_owned(), vec![])));
    for end in 0..file.len() {
        assert!(page_count(file[..end].to_vec()).is_ok(), "{end}");
    }
    for at in 0..file.len() {
        for byte in [0, b'9', b'[', 0xff] {
            let mut changed = file.to_vec();
            changed[at] = byte;
            assert!(page_count(changed).is_ok(), "{at} {byte}");
        }
    }
}

fn blank_object_stream(size: usize, header: usize) -> io::Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(&vec![b' '; size])?;
    let data = encoder.finish()?;
    let keys = "/Type/ObjStm/N 1/Filter/FlateDecode";
    let length = data.len();
    let start = format!("%PDF-1.5\n5 0 obj\n<<{keys}/First {header}/Length {length}>>stream\n");
    let end = "\nendstream\nendobj\ntrailer\n<</Root 1 0 R>>";
    Ok([start.as_bytes(), &data, end.as_bytes()].concat())
}

#[test]
fn a_stream_that_grows_much_reaches_a_limit() -> Result<(), Halt> {
    let file = blank_object_stream(1 << 26, 4).expect("a vector grows");
    assert!(file.len() < 1 << 17);
    let host = FileHost::with("a.pdf", file);
    let found = run_with(host, r"\pdfximage{a.pdf}", small())?;
    assert_eq!(found.end.err(), Some(Halt::Limit(Limit::LiveBytes)));
    Ok(())
}

#[test]
fn a_picture_file_pays_for_its_parts() -> Result<(), Halt> {
    let steps = |file: Vec<u8>| {
        let host = FileHost::with("a.x", file);
        let found = run_with(host, r"\pdfximage{a.x}", Limits::default())?;
        found.end.map(|_| found.steps)
    };
    let junk = |start: &str| [start.as_bytes(), &[b'x'; 1 << 20]].concat();
    let blanks = |header| blank_object_stream(1 << 20, header).expect("a vector grows");
    let page = |blanks: usize| {
        let page = format!("<</Type/Page{}>>", " ".repeat(blanks));
        pdf(&[(1, "<</Pages 2 0 R>>"), (2, &page)], 1)
    };
    let none = steps(vec![])?;
    for (name, file, least) in [
        ("an unknown file", junk(""), 16_000),
        ("a PNG file", junk("\u{89}PNG\r\n\x1a\n"), 16_000),
        ("a PDF file", junk("%PDF-1.4\n"), 16_000),
        ("objects", b"%PDF- obj"[..].repeat(100_000), 100_000),
        ("a stream", blanks(4), 16_000),
        ("a header of a stream", blanks(1 << 20), 1 << 20),
        ("a page", page(500_000), 500_000),
    ] {
        let extra = steps(file)? - none;
        assert!(extra >= least, "{name}: {extra}");
    }
    Ok(())
}

#[test]
fn a_picture_with_a_size_out_of_range_is_a_problem() -> Result<(), Halt> {
    let png = |width: u32, height: u32| {
        let head = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR";
        let mut file = head.to_vec();
        file.extend(width.to_be_bytes());
        file.extend(height.to_be_bytes());
        file.extend(b"\x08\x02\0\0\0\0\0\0\0\0\0\0\0IDAT\0\0\0\0");
        file
    };
    for (width, height, problems) in [
        (1, 1, vec![]),
        (16_000, 1, vec![]),
        (0, 5, vec![Problem::BadImage]),
        (20_000, 1, vec![Problem::HugePage]),
        (u32::MAX, u32::MAX, vec![Problem::HugePage]),
    ] {
        let host = FileHost::with("a.png", png(width, height));
        let program = r"\pdfximage{a.png}\setbox1\hbox{\pdfrefximage\pdflastximage}\pdfximage width 16383pt{a.png}\shipout\box1 ";
        let found = run_with(host, program, Limits::default())?;
        assert!(found.end.is_ok(), "{width} {height}");
        assert_eq!(found.problems.first(), problems.first(), "{width} {height}");
    }
    Ok(())
}

#[test]
fn a_dump_of_a_file_pays_for_its_bytes() -> Result<(), Halt> {
    let host = || FileHost::with("a.bin", vec![7; 1 << 20]);
    let dump = |range: &str| {
        let program = format!(r"\edef\x{{\pdffiledump {range}{{a.bin}}}}");
        run_with(host(), &program, Limits::default())
    };
    let whole = dump("offset 0 length 2147483647")?;
    assert!(whole.end.is_ok());
    assert!(whole.steps > 1 << 20);
    let none = dump("offset 2147483647 length 2147483647")?;
    assert!(none.end.is_ok() && none.steps < whole.steps / 4);
    Ok(())
}
