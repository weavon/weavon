//! Checks the display pages. The glyphs, rules and specials have the positions
//! that `etex` gives, and the links and destinations come from the specials of
//! hyperref and dvipdfmx.

use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{
    Area, Border, BorderLine, Color, Config, Destination, DisplayItem, DisplayPage, Encoding,
    Engine, Graphic, Halt, Limit, Limits, Link, Paper, Point, Scaled, Target, View,
};

#[path = "../examples/support/display.rs"]
mod display;

use display::display_text;

type Tested<T> = Result<T, Box<dyn Error>>;

fn cases() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases")
}

struct CaseHost;

impl Host for CaseHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        std::fs::read(cases().join(path))
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

fn config() -> Config {
    Config {
        encoding: Encoding::Bytes,
        ..Config::default()
    }
}

fn case_text(name: &str) -> Tested<String> {
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.start_job(name, std::fs::read(cases().join(format!("{name}.tex")))?)?;
    let pages: Result<Vec<_>, _> = engine.display_pages().collect();
    Ok(pages?.iter().map(display_text).collect())
}

#[test]
fn each_part_of_a_display_page_is_where_etex_puts_it() -> Tested<()> {
    let mut compared = 0;
    for file in std::fs::read_dir(cases())? {
        let path = file?.path();
        let name = path.file_stem().and_then(|name| name.to_str());
        let name = name.ok_or("a case has a name")?;
        if path.extension() != Some("out".as_ref()) || cases().join(format!("{name}.ini")).exists()
        {
            continue;
        }
        let recorded = std::fs::read_to_string(&path)?;
        let Some(start) = recorded.find("page [") else {
            continue;
        };
        assert_eq!(case_text(name)?, recorded[start..], "{name}");
        compared += 1;
    }
    assert!(compared > 10, "{compared} cases have pages");
    Ok(())
}

#[test]
fn two_runs_of_a_document_give_the_same_pages() -> Tested<()> {
    let pages = || -> Tested<_> {
        let mut host = CaseHost;
        let mut engine = Engine::new(&mut host, config())?;
        engine.start_job("document", std::fs::read(cases().join("document.tex"))?)?;
        let pages: Result<Vec<_>, _> = engine.display_pages().collect();
        Ok(pages?)
    };
    let (first, second) = (pages()?, pages()?);
    assert!(first.len() > 2, "the document has {} pages", first.len());
    for (first, second) in first.iter().zip(&second) {
        assert_eq!(first.items, second.items);
        let has = |test: fn(&DisplayItem) -> bool| first.items.iter().any(test);
        assert!(has(
            |item| matches!(item, DisplayItem::Text(run) if run.glyphs.len() > 1)
        ));
        assert!(has(|item| matches!(
            item,
            DisplayItem::Graphic(Graphic::Rule { .. })
        )));
    }
    assert_eq!(first.len(), second.len());
    Ok(())
}

const CATEGORIES: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \catcode`\/=12
    \font\f=wvtext \f ";

fn pages(bodies: &[&str]) -> Tested<Vec<DisplayPage>> {
    let ship = |body: &&str| format!(r"\setbox9\hbox{{{body}}}\ht9=0pt \dp9=0pt \shipout\box9 ");
    let bodies: String = bodies.iter().map(ship).collect();
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.push_text("test", format!("{CATEGORIES}{bodies}\\end"))?;
    let pages: Result<Vec<_>, _> = engine.display_pages().collect();
    assert_eq!(engine.diagnostics(), [], "{bodies}");
    Ok(pages?)
}

fn page(body: &str) -> Tested<DisplayPage> {
    pages(&[body])?
        .pop()
        .ok_or_else(|| "the page is present".into())
}

fn pt(size: f64) -> Scaled {
    Scaled((size * 65_536.0).round() as i32)
}

fn point(x: f64, y: f64) -> Point {
    Point { x: pt(x), y: pt(y) }
}

fn area(x: f64, y: f64, width: f64, height: f64) -> Area {
    Area {
        at: point(x, y),
        width: pt(width),
        height: pt(height),
    }
}

fn uri(address: &str) -> Target {
    Target::Uri(address.into())
}

const RULE: &str = r"\vrule width 20pt height 7pt depth 2pt ";
const HYPERREF: [&str; 3] = [
    r"\special{ps:SDict begin H.S end}",
    r"\special{ps:SDict begin H.R end}",
    r"\special{ps:SDict begin [/View [/XYZ H.V]/Dest (sec.1) cvn /DEST pdfmark end}",
];

#[test]
fn a_run_has_the_font_and_the_width_of_each_glyph() -> Tested<()> {
    let page = page(r"\font\g=wvtext at 9pt \g 12\kern3pt 3\raise2pt\hbox{4}\f 5")?;
    let runs: Vec<_> = page
        .items
        .iter()
        .map(|item| match item {
            DisplayItem::Text(run) => Ok(run),
            _ => Err("the page has only glyphs"),
        })
        .collect::<Result<_, _>>()?;
    let sizes = runs.iter().map(|run| {
        assert_eq!(
            (&*run.font.name, run.font.design_size),
            ("wvtext", pt(10.0))
        );
        (run.font.size, run.baseline, run.glyphs.len())
    });
    assert_eq!(
        sizes.collect::<Vec<_>>(),
        [
            (pt(9.0), pt(0.0), 3),
            (pt(9.0), pt(-2.0), 1),
            (pt(10.0), pt(0.0), 1)
        ]
    );
    let [one, two, three] = runs[0].glyphs[..] else {
        return Err("the run has three glyphs".into());
    };
    assert_eq!([one, two, three].map(|glyph| glyph.code), *b"123");
    assert_eq!(one.x.0 + one.width.0, two.x.0);
    assert_eq!(two.x.0 + two.width.0 + pt(3.0).0, three.x.0);
    Ok(())
}

#[test]
fn a_letter_space_is_not_a_part_of_the_width_of_a_glyph() -> Tested<()> {
    let page = page(r"a\letterspacefont\g\f 100 \g aa")?;
    let [DisplayItem::Text(natural), DisplayItem::Text(spaced)] = &page.items[..] else {
        return Err("the page has two runs".into());
    };
    assert_eq!(natural.font, spaced.font);
    let width = natural.glyphs[0].width;
    assert!(spaced.glyphs.iter().all(|glyph| glyph.width == width));
    assert!(spaced.glyphs[1].x - spaced.glyphs[0].x > width);
    Ok(())
}

#[test]
fn a_link_of_hyperref_has_a_margin_of_one_point() -> Tested<()> {
    let [start, end, _] = HYPERREF;
    let link = r"\special{ps:SDict begin [/H /I/Border [0 0 0]BorderArrayPatch/Color [0 1 1]
        /Action <</Subtype/URI/URI(https://example.org/a_\string\(b\string\))>>
        /Subtype /Link H.B /ANN pdfmark end}";
    let page = page(&format!(
        r"\kern5pt{start}{RULE}\raise7pt\hbox{{{end}}}{link}"
    ))?;
    let expected = Link {
        areas: vec![area(4.0, 1.0, 22.0, 9.0)],
        target: uri("https://example.org/a_(b)"),
        border: None,
    };
    assert_eq!(page.links, [expected]);
    assert!(matches!(
        page.items[..],
        [DisplayItem::Graphic(Graphic::Rule { .. })]
    ));
    Ok(())
}

#[test]
fn a_link_of_hyperref_in_the_text_has_the_height_of_the_line() -> Tested<()> {
    let [start, ..] = HYPERREF;
    let link = r"\special{ps:SDict begin [/Subtype /Link/Dest (cite.a) cvn/H /I
        /Border [0 0 1]BorderArrayPatch/Color [0 1 0] H.B /ANN pdfmark end}";
    let page = page(&format!(
        r"{start}{RULE}\special{{ps:SDict begin 12 H.L end}}{link}"
    ))?;
    let expected = Link {
        areas: vec![area(-1.0, 1.0, 21.0, 11.0)],
        target: Target::Destination("cite.a".into()),
        border: Some(Border {
            width: 1.0,
            color: Color::Rgb([0.0, 1.0, 0.0]),
            line: BorderLine::Solid,
        }),
    };
    assert_eq!(page.links, [expected]);
    Ok(())
}

#[test]
fn a_destination_of_hyperref_starts_at_the_first_corner() -> Tested<()> {
    let [start, end, destination] = HYPERREF;
    let end_of_line = r"\special{ps:SDict begin 14 H.A end}";
    for (end, y) in [(end, -3.0), (end_of_line, -15.0)] {
        let program = format!(r"\kern5pt{start}\kern9pt\raise3pt\hbox{{{end}}}{destination}");
        let page = page(&program)?;
        let expected = Destination {
            name: "sec.1".into(),
            at: point(5.0, y),
            view: View::Place { zoom: None },
        };
        assert_eq!(page.destinations, [expected]);
        assert_eq!(page.items, []);
    }
    Ok(())
}

const OPEN: &str = r"\special{pdf:bann <</Type/Annot/Subtype/Link/Border[0 0 0]
    /A<</S/URI/URI(https://example.org)>>>>}";
const CLOSE: &str = r"\special{pdf:eann}";

#[test]
fn an_open_link_has_one_area_for_each_line() -> Tested<()> {
    let line = |body: &str| format!(r"\hbox{{{RULE}{body}}}");
    let first = line(&format!(r"{OPEN}\kern5pt{RULE}\kern1pt{RULE}"));
    let second = line(&format!("{CLOSE}{RULE}"));
    let page = page(&format!(
        r"\vbox{{\boxmaxdepth=9pt \baselineskip=-1000pt \lineskiplimit=16000pt {first}\kern3pt {second}}}"
    ))?;
    let expected = Link {
        areas: vec![
            area(25.0, -12.0 + 2.0, 41.0, 9.0),
            area(0.0, 2.0, 20.0, 9.0),
        ],
        target: uri("https://example.org"),
        border: None,
    };
    assert_eq!(page.links, [expected]);
    Ok(())
}

#[test]
fn an_open_link_continues_on_the_next_page() -> Tested<()> {
    let pages = pages(&[
        &format!("{OPEN}{RULE}"),
        "",
        &format!("{RULE}{CLOSE}{RULE}"),
    ])?;
    let areas: Vec<_> = pages
        .iter()
        .map(|page| page.links.iter().map(|link| link.areas.clone()).collect())
        .collect::<Vec<Vec<_>>>();
    let line = vec![vec![area(0.0, 2.0, 20.0, 9.0)]];
    assert_eq!(areas, [line.clone(), vec![], line]);
    Ok(())
}

#[test]
fn a_transformation_moves_the_area_of_a_link() -> Tested<()> {
    let sized = r"\special{pdf:ann width 20pt height 7pt depth 2pt
        <</Subtype/Link/C[1 0 0]/Dest(a)>>}\special{pdf:dest (a) [@thispage /XYZ @xpos @ypos null]}";
    let page = page(&format!(
        r"\special{{weavon:pgf: q 0 1 -1 0 0 0 cm}}\kern30pt {sized}\special{{weavon:pgf: Q}}{sized}"
    ))?;
    let areas: Vec<_> = page.links.iter().map(|link| &link.areas[..]).collect();
    assert_eq!(
        areas,
        [[area(-7.0, -30.0, 9.0, 20.0)], [area(30.0, 2.0, 20.0, 9.0)]]
    );
    let places: Vec<_> = page.destinations.iter().map(|found| found.at).collect();
    assert_eq!(places, [point(0.0, -30.0), point(30.0, 0.0)]);
    let red = Border {
        width: 1.0,
        color: Color::Rgb([1.0, 0.0, 0.0]),
        line: BorderLine::Solid,
    };
    assert!(
        page.links
            .iter()
            .all(|link| link.border.as_ref() == Some(&red))
    );
    Ok(())
}

#[test]
fn the_paper_stays_until_the_next_special() -> Tested<()> {
    let paper = |size: &str| format!(r"\special{{papersize={size}}}");
    let pages = pages(&["a", &paper("8.5in,11in"), "a", &paper("100bp,72.27pt")])?;
    let letter = Some(Paper {
        width: pt(614.295),
        height: pt(794.97),
    });
    let small = Some(Paper {
        width: pt(100.375),
        height: pt(72.27),
    });
    let papers: Vec<_> = pages.iter().map(|page| page.paper).collect();
    assert_eq!(papers, [None, letter, letter, small]);
    Ok(())
}

#[test]
fn the_magnification_changes_the_map_and_not_the_positions() -> Tested<()> {
    let page = page(r"\global\mag=2000 \kern36.135pt a")?;
    let [DisplayItem::Text(run)] = &page.items[..] else {
        return Err("the page has one run".into());
    };
    assert_eq!(run.glyphs[0].x, pt(36.135));
    let [a, b, c, d, e, f] = page.to_points(pt(794.97));
    let map = |x: Scaled, y: Scaled| {
        let (x, y) = (f64::from(x.0), f64::from(y.0));
        [a * x + c * y + e, b * x + d * y + f]
    };
    for (found, expected) in [
        (map(pt(0.0), pt(0.0)), [72.0, 720.0]),
        (map(run.glyphs[0].x, pt(72.27)), [144.0, 576.0]),
    ] {
        let is_near = |(found, expected): (f64, f64)| (found - expected).abs() < 1e-3;
        assert!(found.into_iter().zip(expected).all(is_near), "{found:?}");
    }
    Ok(())
}

#[test]
fn a_special_with_no_known_meaning_stays_in_the_page() -> Tested<()> {
    let texts = [
        "ps:: 1 setlinecap",
        "pdf:eann",
        "ps:SDict begin H.R end",
        "ps:SDict begin [/Title (a) /DOCINFO pdfmark end",
        "papersize=1in,0in",
    ];
    let specials = texts.map(|text| format!(r"\kern1pt\special{{{text}}}"));
    let page = page(&specials.concat())?;
    let found: Vec<_> = page
        .items
        .iter()
        .map(|item| match item {
            DisplayItem::Special { at, text } => Ok((at.x, &**text)),
            _ => Err("the page has only specials"),
        })
        .collect::<Result<_, _>>()?;
    let places = [1.0, 2.0, 3.0, 4.0, 5.0].map(pt);
    assert_eq!(found, places.into_iter().zip(texts).collect::<Vec<_>>());
    Ok(())
}

#[test]
fn the_pages_end_after_the_first_error() -> Tested<()> {
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.push_text(
        "test",
        format!(r"{CATEGORIES}\shipout\hbox{{a}}\pdfximage{{a}}\shipout\hbox{{a}}\end"),
    )?;
    let mut pages = engine.display_pages();
    assert!(matches!(pages.next(), Some(Ok(_))));
    assert_eq!(pages.next().and_then(Result::err), Some(Halt::PdfMode));
    assert!(pages.next().is_none());
    Ok(())
}

#[test]
fn a_display_page_counts_as_live_bytes_until_it_goes_away() -> Tested<()> {
    let program = format!(
        r"{CATEGORIES}\setbox9\hbox{{{}}}\shipout\copy9 \shipout\copy9 \shipout\box9 \end",
        "a".repeat(1_000)
    );
    let mut host = CaseHost;
    let limits = Limits {
        live_bytes: 700_000,
        ..Limits::default()
    };
    let mut engine = Engine::new(&mut host, Config { limits, ..config() })?;
    engine.push_text("test", &program)?;
    assert_eq!(engine.display_pages().filter(Result::is_ok).count(), 3);
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, Config { limits, ..config() })?;
    engine.push_text("test", &program)?;
    let kept: Result<Vec<_>, _> = engine.display_pages().collect();
    assert_eq!(kept.err(), Some(Halt::Limit(Limit::LiveBytes)));
    Ok(())
}

#[test]
fn each_part_of_a_display_page_costs_a_step() -> Tested<()> {
    let glyphs = "a".repeat(1_000);
    let special = format!(r"\special{{{glyphs}}}");
    let program = format!(r"{CATEGORIES}\shipout\hbox{{{glyphs}{special}}}\end");
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.push_text("test", &program)?;
    while engine.next_page()?.is_some() {}
    let steps = engine.steps();
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.push_text("test", &program)?;
    assert_eq!(engine.display_pages().filter(Result::is_ok).count(), 1);
    assert!(engine.steps() >= steps + 2_000);
    Ok(())
}
