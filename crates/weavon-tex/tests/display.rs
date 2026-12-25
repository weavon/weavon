//! Checks the display pages. The glyphs, rules and specials have the positions
//! that `etex` gives, and the links and destinations come from the specials of
//! hyperref and dvipdfmx.

use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{
    Area, Border, BorderLine, Color, Config, Destination, DisplayItem, DisplayPage, Document,
    Encoding, Engine, Graphic, Halt, ImageKind, Limit, Limits, Link, Outline, Paper, Place, Point,
    Scaled, Target, View,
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
        let read = |folder: &str| std::fs::read(cases().with_file_name(folder).join(path));
        match path {
            "picture.eps" => Ok(b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 10 20 110 70\n".into()),
            _ => read("cases").or_else(|_| read("pdf")),
        }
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
    Ok(run(bodies)?.0)
}

fn run(bodies: &[&str]) -> Tested<(Vec<DisplayPage>, Document)> {
    let ship = |body: &&str| format!(r"\setbox9\hbox{{{body}}}\ht9=0pt \dp9=0pt \shipout\box9 ");
    let bodies: String = bodies.iter().map(ship).collect();
    let mut host = CaseHost;
    let mut engine = Engine::new(&mut host, config())?;
    engine.push_text("test", format!("{CATEGORIES}{bodies}\\end"))?;
    let pages: Result<Vec<_>, _> = engine.display_pages().collect();
    assert_eq!(engine.diagnostics(), [], "{bodies}");
    Ok((pages?, engine.document().clone()))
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
fn an_anchor_of_hypertex_is_a_link_or_a_destination() -> Tested<()> {
    let tag = |tag: &str| format!(r"\special{{html:<{tag}>}}");
    let [end, name] = [tag("/a"), tag(r#"a name="q""#)];
    let [web, local] = [r"https://example.org/a\string#b", r"\string#q"]
        .map(|to| tag(&format!(r#"a href="{to}""#)));
    let page = page(&format!(
        "{web}{RULE}{name}{RULE}{end}{RULE}{end}{RULE}{name}{local}{RULE}{end}{RULE}{end}"
    ))?;
    let link = |x: f64, width: f64, target| Link {
        areas: vec![area(x, 2.0, width, 9.0)],
        target,
        border: None,
    };
    let links = [
        link(0.0, 60.0, uri("https://example.org/a#b")),
        link(80.0, 20.0, Target::Destination("q".into())),
    ];
    assert_eq!(page.links, links);
    let places: Vec<_> = page.destinations.iter().map(|one| one.at).collect();
    assert_eq!(places, [point(20.0, 0.0), point(80.0, 0.0)]);
    assert!(
        page.items
            .iter()
            .all(|item| matches!(item, DisplayItem::Graphic(_)))
    );
    Ok(())
}

#[test]
fn a_link_of_breakurl_has_one_area_for_each_line() -> Tested<()> {
    let hyperref = |program: &str| format!(r"\special{{ps:SDict begin {program} end}}");
    let part = |shift: &str| {
        let start = hyperref(r"/BU.L (https://example.org/a\string\(b) def")
            + &hyperref(r"/burl@bordercolor {0 1 1} def /burl@border {0 0 2} def")
            + r"\lower2pt\hbox{"
            + &hyperref("BU.SS")
            + "}";
        format!(
            r"{start}{RULE}\raise7pt\hbox{{{}}}{shift}",
            hyperref("BU.SE")
        )
    };
    let next_line = r"\kern-40pt \lower12pt";
    let lines = format!(
        r"{}{}\hbox{{{}{}}}{RULE}",
        part(""),
        part(next_line),
        part(""),
        hyperref("BU.E")
    );
    let pages = pages(&[&lines, &part(""), "a"])?;
    let parts = |page: &DisplayPage| -> Vec<_> {
        page.links.iter().map(|link| link.areas.clone()).collect()
    };
    let expected = [area(-1.0, 3.0, 42.0, 11.0), area(-1.0, 15.0, 22.0, 11.0)];
    assert_eq!(parts(&pages[0]), expected.map(|area| vec![area]));
    assert_eq!(parts(&pages[1]), [vec![area(-1.0, 3.0, 22.0, 11.0)]]);
    assert_eq!(pages[2].links, []);
    for link in &pages[0].links {
        assert_eq!(link.target, uri("https://example.org/a(b"));
        let border = link.border.as_ref().ok_or("the link has a border")?;
        assert_eq!(
            (border.width, border.color),
            (2.0, Color::Rgb([0.0, 1.0, 1.0]))
        );
    }
    Ok(())
}

#[test]
fn the_marks_of_hyperref_give_the_outlines_and_the_information() -> Tested<()> {
    let marks = [
        r"[/Title (a \string\(b)/Author () /DOCINFO pdfmark",
        r"[/Count -2/Dest (section.1) cvn/Title (\string\376\string\377\string\000A) /OUT pdfmark",
        r"[/Count -0/Action <</Subtype/URI/URI(https://example.org)>>/Title (B) /OUT pdfmark",
        r"[/Count 0/Dest (section.1.2) cvn/Title (C) /OUT pdfmark",
        r"[/Dest (section.2) cvn/Title (D) /OUT pdfmark",
        r"[/PageMode /UseOutlines/Page 2/View [/Fit] /DOCVIEW pdfmark",
        r"[ {Catalog}<</Lang(en)>> /PUT pdfmark",
    ];
    let marks = marks.map(|mark| format!(r"\special{{ps:SDict begin {mark} end}}"));
    let (pages, document) = run(&[&marks.concat()])?;
    assert_eq!(pages[0].items, []);
    assert_eq!(document.info_text("Title").as_deref(), Some("a (b"));
    assert_eq!(document.catalog, "/PageMode /UseOutlines\n/Lang(en)\n");
    let first = Place::Page {
        number: 2,
        view: "/Fit".into(),
    };
    assert_eq!(document.open_action, Some(Target::Destination(first)));
    let outline = |title: &str, target, level, is_open| Outline {
        title: title.into(),
        target,
        level,
        is_open,
        attributes: "".into(),
    };
    let section = |name: &str| Target::Destination(name.into());
    let expected = [
        outline("A", section("section.1"), 0, false),
        outline("B", uri("https://example.org"), 1, true),
        outline("C", section("section.1.2"), 1, true),
        outline("D", section("section.2"), 0, true),
    ];
    assert_eq!(document.outlines, expected);
    Ok(())
}

#[test]
fn a_picture_of_dvips_has_its_part_and_its_size() -> Tested<()> {
    const POINT_OF_PDF: f64 = 72.27 / 72.0;
    let bounds = "llx=10 lly=20 urx=110 ury=70";
    for (special, kind, part, size) in [
        (
            format!("PSfile=\"picture.eps\" {bounds} rwi=500 "),
            ImageKind::PostScript,
            [10.0, 20.0, 110.0, 70.0],
            [50.0, 25.0],
        ),
        (
            format!("psfile=picture.eps {bounds} rwi=500 rhi=1000 clip"),
            ImageKind::PostScript,
            [10.0, 20.0, 110.0, 70.0],
            [50.0, 100.0],
        ),
        (
            format!("psfile=picture.eps {bounds} rhi=1000"),
            ImageKind::PostScript,
            [10.0, 20.0, 110.0, 70.0],
            [200.0, 100.0],
        ),
        (
            "psfile=pages.pdf llx=1 lly=2 urx=31 ury=12".into(),
            ImageKind::Pdf,
            [1.0, 2.0, 31.0, 12.0],
            [30.0, 10.0],
        ),
        (
            "psfile=bitmap.png llx=0 lly=0 urx=1 ury=2 rwi=100".into(),
            ImageKind::Png,
            [0.0, 0.0, 1.0, 2.0],
            [10.0, 20.0],
        ),
    ] {
        let page = page(&format!(r"\kern3pt\lower2pt\hbox{{\special{{{special}}}}}"))?;
        let [
            DisplayItem::Image {
                image,
                at,
                width,
                height,
            },
        ] = &page.items[..]
        else {
            return Err(format!("{special}: {:?}", page.items).into());
        };
        assert_eq!((image.kind, *at), (kind, point(3.0, 2.0)), "{special}");
        let is_near = |(found, expected): (f64, f64)| (found - expected).abs() < 1e-3;
        assert!(
            image.bounds.into_iter().zip(part).all(is_near),
            "{special}: {image:?}"
        );
        let found = [width, height].map(|side| f64::from(side.0) / 65_536.0 / POINT_OF_PDF);
        assert!(
            found.into_iter().zip(size).all(is_near),
            "{special}: {found:?}"
        );
    }
    Ok(())
}

#[test]
fn a_program_of_graphics_changes_the_directions() -> Tested<()> {
    let change = |start: &str, change: &str| {
        format!(
            r"\special{{ps: {start}currentpoint currentpoint translate {change} neg exch neg exch translate}}"
        )
    };
    let at_end = r"\special{pdf:dest (a)}";
    let scaled = page(&format!(
        r"\kern10pt{}\hbox to0pt{{\kern5pt\raise1pt\hbox{{{at_end}}}\hskip0pt minus1fil}}{}\kern1pt{at_end}",
        change("", "2 -3 scale"),
        change("", "1 2 div 1 -3 div scale")
    ))?;
    let turned = page(&format!(
        r"\kern10pt{}\hbox to0pt{{\kern5pt\raise1pt\hbox{{{at_end}}}\hskip0pt minus1fil}}\special{{ps: currentpoint grestore moveto}}{at_end}{}",
        change("gsave ", "90 neg rotate"),
        change("gsave ", "45 neg rotate")
    ))?;
    let places = |page: &DisplayPage| {
        page.destinations
            .iter()
            .map(|one| one.at)
            .collect::<Vec<_>>()
    };
    assert_eq!(places(&scaled), [point(20.0, 3.0), point(11.0, 0.0)]);
    assert_eq!(places(&turned), [point(9.0, -5.0), point(10.0, 0.0)]);
    let scopes: String = turned
        .items
        .iter()
        .map(|item| match item {
            DisplayItem::Graphic(Graphic::Save) => 'q',
            DisplayItem::Graphic(Graphic::Transform(_)) => 'c',
            DisplayItem::Graphic(Graphic::Restore) => 'Q',
            _ => '?',
        })
        .collect();
    assert_eq!(scopes, "qcQqcQ");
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
        "ps:SDict begin [/Title (a) /OBJ pdfmark end",
        "papersize=1in,0in",
        "html:</a>",
        "html:<img src=\"a.png\">",
        "ps:SDict begin BU.SE end",
        "ps: currentpoint grestore moveto",
        "ps: currentpoint currentpoint translate 1 0 div 1 scale neg exch neg exch translate",
        "psfile=missing.png llx=0 lly=0 urx=1 ury=1",
        "psfile=bitmap.png hscale=50",
        "psfile=bitmap.png llx=0 lly=0 urx=0 ury=1",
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
    let places = (1..).map(|place| pt(f64::from(place)));
    assert_eq!(found, places.zip(texts).collect::<Vec<_>>());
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
