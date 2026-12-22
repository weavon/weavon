//! Runs programs with sizes at the limits of 32 bits.

use weavon_core::PureHost;
use weavon_tex::{Config, Engine, Halt, Item, Point, Problem, Scaled};

const CATEGORIES: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 ";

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

/// The space of the leaders starts at -1,000,000,000 sp and has room for one
/// copy of the box. The copies of `\leaders` start at the multiples of the
/// width of the box, and no multiple with a complete copy is in the space.
#[test]
fn leaders_fill_the_largest_space() {
    let rule = |x: i32, width: i32| Item::Rule {
        at: Point {
            x: Scaled(x),
            y: Scaled(1),
        },
        width: Scaled(width),
        height: Scaled(1),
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
            .filter(|item| matches!(item, Item::Rule { .. }));
        assert_eq!(rules.cloned().collect::<Vec<_>>(), expected, "{command}");
    }
}

#[test]
fn a_box_with_an_excess_that_does_not_fit_is_infinitely_bad() {
    let mut host = PureHost::default();
    let mut engine = Engine::new(&mut host, Config::default()).expect("the primitives fit");
    let program = r"\catcode`\{=1 \catcode`\}=2 \setbox0\hbox to -1073741823sp{\kern 1073741823sp \kern 2sp \hskip 0pt minus 1sp}\message{badness=\the\badness}\end";
    engine.push_text("test", program).expect("one level");
    engine.run_text().expect("the program is short");
    assert_eq!(engine.messages(), ["badness=10000"]);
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
    ] {
        assert!(huge(program), "{program}");
    }
}
