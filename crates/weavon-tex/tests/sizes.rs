//! Runs programs with sizes at the limits of 32 bits.

use weavon_core::PureHost;
use weavon_tex::{BoxFault, Config, Engine, Graphic, Halt, Item, Point, Problem, Scaled};

const CATEGORIES: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \catcode`\&=4 ";

type Shipped = (Vec<Vec<Item>>, Vec<Problem>);

fn shipped(program: &str) -> Result<Shipped, Halt> {
    let mut host = PureHost::default();
    let mut engine = Engine::new(&mut host, Config::default())?;
    engine.push_text("test", format!("{CATEGORIES}{program}"))?;
    let mut pages = Vec::new();
    while let Some(page) = engine.next_page()? {
        pages.push(page.items().to_vec());
    }
    let problems = engine.diagnostics().iter();
    Ok((pages, problems.map(|found| found.problem).collect()))
}

fn rules(items: &[Item]) -> Vec<(i32, i32)> {
    let places = items.iter().filter_map(|item| match item {
        Item::Graphic(Graphic::Rule { at, .. }) => Some((at.x.0, at.y.0)),
        _ => None,
    });
    places.collect()
}

/// The space of the leaders starts at -1,000,000,000 sp and has room for one
/// copy of the box. The copies of `\leaders` start at the multiples of the
/// width of the box, and no multiple with a complete copy is in the space.
#[test]
fn leaders_fill_the_largest_space() {
    let rule = |x: i32, width: i32| {
        Item::Graphic(Graphic::Rule {
            at: Point {
                x: Scaled(x),
                y: Scaled(1),
            },
            width: Scaled(width),
            height: Scaled(1),
        })
    };
    let centered = vec![
        rule(-676_258_174, 1_000_000_000),
        rule(323_741_826, 500_000_000),
    ];
    for (command, expected) in [
        ("xleaders", centered.clone()),
        ("cleaders", centered),
        ("leaders", vec![]),
    ] {
        let program = format!(
            r"\setbox0\hbox{{\vrule height 1sp width 1000000000sp \vrule width 500000000sp}}\shipout\hbox to 1073741823sp{{\hskip 0pt plus -500000000sp \{command}\box0\hskip 147483642sp plus 1000000000sp \hskip -147483642sp}}"
        );
        let (pages, problems) = shipped(&program).expect("the program is short");
        assert_eq!(problems, []);
        let rules = pages[0]
            .iter()
            .filter(|item| matches!(item, Item::Graphic(Graphic::Rule { .. })));
        assert_eq!(rules.cloned().collect::<Vec<_>>(), expected, "{command}");
    }
}

#[test]
fn leaders_stop_at_the_largest_position() {
    const START: &str = r"\kern1000000000sp\kern500000000sp";
    for (command, starts) in [
        ("leaders", &[1_500_000_000, 1_800_000_000][..]),
        ("cleaders", &[1_550_000_005]),
        ("xleaders", &[1_525_000_003]),
    ] {
        let horizontal = starts.iter().map(|start| (*start, 1));
        let vertical = starts.iter().map(|start| (0, start + 300_000_000));
        for (program, expected) in [
            (
                format!(
                    r"\setbox0\hbox{{\vrule height 1sp width 300000000sp}}\shipout\hbox to 0sp{{{START}\{command}\box0\hskip 1000000000sp}}"
                ),
                horizontal.collect::<Vec<_>>(),
            ),
            (
                format!(
                    r"\setbox0\vbox{{\hrule height 300000000sp width 1sp}}\shipout\vbox to 0sp{{{START}\{command}\box0\vskip 1000000000sp}}"
                ),
                vertical.collect(),
            ),
        ] {
            let (pages, problems) = shipped(&program).expect("the program is short");
            assert_eq!(problems, []);
            assert_eq!(rules(&pages[0]), expected, "{program}");
        }
    }
    for command in ["leaders", "cleaders", "xleaders"] {
        let program = format!(
            r"\setbox0\hbox{{\vrule height 1sp width 1000000000sp}}\shipout\hbox to 1073741823sp{{\kern1073741823sp\kern1073741823sp\{command}\box0\hskip 1073741823sp}}"
        );
        let (pages, problems) = shipped(&program).expect("the program is short");
        assert_eq!(problems, []);
        assert_eq!(rules(&pages[0]), [], "{command}");
    }
}

#[test]
fn a_box_with_an_excess_that_does_not_fit_is_overfull() {
    const FAR: i32 = 1_073_741_823;
    for (kind, skip) in [("hbox", "hskip"), ("vbox", "vskip")] {
        for (more, glue, amount) in [
            (0, "minus 1000sp", 2_147_482_646),
            (1, "minus 1000sp", 2_147_482_647),
            (2, "minus 1000sp", 2_147_482_648),
            (1001, "minus 1000sp", i32::MAX),
            (1_000_000_000, "minus 1000sp", i32::MAX),
            (1, "", 2_147_483_647),
            (2, "", i32::MAX),
        ] {
            let mut host = PureHost::default();
            let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
            let program = format!(
                r"{CATEGORIES}\setbox0\{kind} to -{FAR}sp{{\kern{FAR}sp\kern{more}sp\{skip}0pt {glue}}}\message{{\the\badness}}\end"
            );
            engine.push_text("test", program).expect("one level");
            engine.run_text().expect("the program is short");
            assert_eq!(engine.messages(), ["1000000"], "{kind} {more} {glue}");
            let faults: Vec<_> = engine.bad_boxes().iter().map(|found| found.fault).collect();
            assert_eq!(
                faults,
                [BoxFault::Overfull(Scaled(amount))],
                "{kind} {more} {glue}"
            );
        }
    }
}

#[test]
fn glue_does_not_change_its_direction_at_the_largest_excess() {
    const RULE: &str = r"\vrule height 1sp width 1sp";
    for (program, expected) in [
        (
            format!(
                r"\setbox0\hbox to -1073741823sp{{\kern1073741823sp\hskip0pt minus 1000sp{RULE}}}\wd0=0sp \shipout\box0"
            ),
            1_073_740_823,
        ),
        (
            format!(
                r"\setbox0\hbox to -1073741823sp{{\kern1073741823sp\kern1sp\hskip0pt minus 1000sp{RULE}}}\wd0=0sp \shipout\box0"
            ),
            1_073_740_824,
        ),
        (
            format!(
                r"\setbox0\hbox to 1073741823sp{{\kern-1073741823sp\kern-3sp\hskip0pt plus 1sp{RULE}}}\wd0=0sp \shipout\box0"
            ),
            -1_073_741_826 + 1_000_000_000,
        ),
        (
            r"\shipout\vbox{\halign to -1073741823sp{#\tabskip=0pt minus 1000000000sp&#&#&#\tabskip=0pt\cr &&&\cr
                  \omit\hskip0pt minus 1000sp\vrule height 1sp width 1000000000sp\span\omit\span\omit\span\omit\cr}}"
                .to_owned(),
            -1000,
        ),
    ] {
        let (pages, problems) = shipped(&program).expect("the program is short");
        assert_eq!(problems, []);
        let places = rules(&pages[0]).into_iter().map(|(x, _)| x);
        assert_eq!(places.collect::<Vec<_>>(), [expected], "{program}");
    }
}

/// The first break gives a part that is 2,147,483,648 sp too large, and the
/// last break gives a part with the correct size. A part that is too large ends
/// the search.
#[test]
fn a_break_with_the_largest_excess_is_too_late() {
    for (program, expected) in [
        (
            r"\setbox1\vbox{\hrule height 1073741823sp \kern2sp\penalty0
              \hrule height 1sp \kern-1073741823sp\kern-1073741823sp\kern-3sp}
              \setbox2\vsplit1 to -1073741823sp \message{\ifvoid1 0\else 1\fi}",
            "1",
        ),
        (
            r"\hsize=-1073741823sp \pretolerance=-1 \tolerance=10000
              \setbox1\vbox{\noindent\vrule width 1073741823sp \kern2sp\penalty0
              \vrule width 1sp \kern-1073741823sp\kern-1073741823sp\kern-3sp\par
              \message{\the\prevgraf}}",
            "2",
        ),
    ] {
        let mut host = PureHost::default();
        let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
        let program = format!(r"{CATEGORIES}{program}\end");
        engine.push_text("test", program).expect("one level");
        engine.run_text().expect("the program is short");
        assert_eq!(engine.messages(), [expected]);
    }
}

/// The last line needs 2,147,483,657 sp more, which is 5 sp from the stretch of
/// the line and the rest from `\parfillskip`.
#[test]
fn the_last_line_can_have_the_largest_shortfall() {
    let mut host = PureHost::default();
    let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
    let program = format!(
        r"{CATEGORIES}\tolerance=10000 \lastlinefit=1000 \parfillskip=0pt plus 1fil
          \hsize=1073741823sp \advance\hsize by 1073741823sp \advance\hsize by 1sp
          \setbox1\vbox{{\noindent\vrule width 1073741823sp \vrule width 1073741814sp
          \hskip0pt plus 10sp\vrule width 0sp \penalty-10000
          \vrule width -10sp \hskip0pt plus 5sp\vrule width 0sp \par
          \setbox2\lastbox \setbox3\hbox{{\unhbox2 \unskip\message{{\number\lastskip}}}}}}\end"
    );
    engine.push_text("test", program).expect("one level");
    engine.run_text().expect("the program is short");
    assert_eq!(engine.messages(), ["2147483642"]);
}

#[test]
fn a_page_with_a_size_that_is_not_in_the_range_is_a_problem() {
    const LARGEST: &str = "1073741823sp";
    let huge = |program: &str| {
        let (pages, problems) = shipped(program).expect("the program is short");
        match (pages.len(), &problems[..]) {
            (1, []) => false,
            (0, [Problem::HugePage]) => true,
            other => panic!("{program}: {other:?}"),
        }
    };
    for kind in ["hbox", "vbox"] {
        for sign in ["", "-"] {
            let page = format!(r"\shipout\{kind}{{\kern{sign}{LARGEST}\kern{sign}");
            assert!(!huge(&format!("{page}0sp}}")), "{kind} {sign}");
            assert!(huge(&format!("{page}1sp}}")), "{kind} {sign}");
            assert!(
                huge(&format!(r"{page}{LARGEST}\kern{sign}2sp}}")),
                "{kind} {sign}"
            );
        }
    }
    for program in [
        r"\hoffset=-1073741823sp \shipout\hbox{\kern-1sp}",
        r"\voffset=-1073741823sp \shipout\vbox{\kern-1sp}",
        r"\setbox1\hbox{}\dp1=-1073741823sp \ht1=-1sp \shipout\box1",
        r"\hoffset=1073741823sp \advance\hoffset by 1073741823sp
          \shipout\hbox{\kern-1073741823sp\kern-1sp}",
        r"\voffset=1073741823sp \advance\voffset by 1073741823sp
          \setbox1\hbox{}\ht1=1073741823sp \dp1=1073741823sp \shipout\box1",
        r"\voffset=1073741823sp \setbox1\hbox{}\dp1=1sp \shipout\box1",
        r"\hoffset=-1073741823sp \shipout\hbox{\kern1073741823sp\kern1sp}",
        r"\voffset=-1073741823sp \setbox1\hbox{\vrule width 1sp}
          \ht1=1073741823sp \dp1=1073741823sp \shipout\box1",
        r"\voffset=1073741823sp \setbox1\hbox{}
          \ht1=-1073741823sp \dp1=-1073741823sp \shipout\box1",
        r"\voffset=-1073741823sp \setbox1\hbox{}
          \ht1=-1073741823sp \dp1=1073741823sp \shipout\box1",
        r"\voffset=1073741823sp \advance\voffset by 1073741823sp
          \setbox1\hbox{}\ht1=-1073741823sp \shipout\box1",
        r"\hoffset=1073741823sp \advance\hoffset by 1073741823sp
          \setbox1\hbox{}\wd1=-1073741823sp \shipout\box1",
    ] {
        assert!(huge(program), "{program}");
    }
}
