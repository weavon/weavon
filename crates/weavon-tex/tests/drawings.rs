//! Runs the commands of `packs/latex/pgfsys-weavon.def` and compares the
//! drawings of the page. A program here replaces the parts of PGF that the
//! driver uses. `tools/draw.py` runs the driver with PGF.

use std::error::Error;
use std::io;
use std::path::Path;

use weavon_core::{Host, PureHost, Timestamp};
use weavon_tex::{
    Color, Config, Dash, Diagnostic, Drawing, Engine, Fill, FillRule, Gradient, Graphic, Ink, Item,
    LineCap, LineJoin, Matrix, Page, Paint, Point, Problem, Scaled, Segment, Shading, Stroke,
    Tiles,
};

type Tested<T> = Result<T, Box<dyn Error>>;

const PGF: &str = r"\catcode`\{=1 \catcode`\}=2 \catcode`\#=6 \catcode`\@=11
    \catcode`\%=14 \def\space{ }
    \def\pgfsysprotocol@literal#1{\edef\text{#1}%
      \expandafter\pgfsys@invoke\expandafter{\text}}
    \def\pgfsys@eorulefalse{\let\ifpgfsys@eorule=\iffalse}
    \def\pgfsys@eoruletrue{\let\ifpgfsys@eorule=\iftrue}
    \pgfsys@eorulefalse
    \dimendef\pgf@x=1 \dimendef\pgf@y=2
    \def\pgf@process#1{#1}
    \def\extractcolorspecs#1#2#3{\def#2{gray}\def#3{0.5}}
    \def\convertcolorspec#1#2#3#4{\def#4{#2,#2,#2}}
    \font\f=wvtext \input pgfsys-weavon.def ";

struct PackHost;

impl Host for PackHost {
    fn read_regular_file(&mut self, path: &str, _: Option<usize>) -> io::Result<Vec<u8>> {
        let folder = match path.ends_with(".def") {
            true => "../../packs/latex",
            false => "tests/cases",
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::read(root.join(folder).join(path))
    }

    fn current_time(&mut self) -> Timestamp {
        PureHost::default().current_time()
    }
}

fn run(program: &str) -> Tested<(Vec<Page>, Vec<Diagnostic>)> {
    let mut host = PackHost;
    let mut engine = Engine::new(&mut host, Config::default())?;
    engine.push_text("drawing", format!("{PGF}{program}\\end"))?;
    let mut pages = Vec::new();
    while let Some(page) = engine.next_page()? {
        pages.push(page);
    }
    Ok((pages, engine.diagnostics().to_vec()))
}

/// Returns the items of a page with one box. The current point of the box is
/// 10pt from the left edge, and the drawing has the height 0.
fn items(commands: &str) -> Tested<Vec<Item>> {
    let (pages, problems) = run(&format!(
        r"\setbox9\hbox{{\kern10pt{commands}}}\ht9=0pt \shipout\box9 "
    ))?;
    assert_eq!(problems, [], "{commands}");
    let [page] = &pages[..] else {
        return Err("the program has one page".into());
    };
    Ok(page.items().to_vec())
}

fn pt(size: f64) -> Scaled {
    Scaled((size * 65_536.0).round() as i32)
}

/// Returns a point of a drawing with a `y` that is larger further up.
fn at(x: f64, y: f64) -> Point {
    let (x, y) = (pt(10.0 + x), pt(-y));
    Point { x, y }
}

const BLACK: Ink = Ink {
    color: Color::Gray(0.0),
    opacity: 1.0,
};

fn solid() -> Dash {
    Dash {
        lengths: [].into(),
        phase: pt(0.0),
    }
}

fn line() -> Stroke {
    Stroke {
        ink: BLACK,
        width: Scaled(26_214),
        cap: LineCap::Butt,
        join: LineJoin::Miter,
        miter_limit: 10.0,
        dash: solid(),
    }
}

fn filled(ink: Ink, rule: FillRule) -> Option<Fill> {
    let paint = Paint::Ink(ink);
    Some(Fill { paint, rule })
}

fn drawing(path: &[Segment], fill: Option<Fill>, stroke: Option<Stroke>) -> Item {
    let path = path.into();
    Item::Graphic(Graphic::Drawing(Drawing { path, fill, stroke }.into()))
}

const DOT: &str = r"\pgfsys@moveto{0pt}{0pt}\pgfsys@lineto{1pt}{0pt}";

fn dot() -> [Segment; 2] {
    [Segment::Move(at(0.0, 0.0)), Segment::Line(at(1.0, 0.0))]
}

fn stroke_after(commands: &str) -> Tested<Stroke> {
    let items = items(&format!(r"{commands}{DOT}\pgfsys@stroke"))?;
    match &items[..] {
        [Item::Graphic(Graphic::Drawing(drawing))] => {
            Ok(drawing.stroke.clone().ok_or("the path has a line")?)
        }
        items => Err(format!("not one drawing: {items:?}").into()),
    }
}

#[test]
fn each_path_command_adds_its_segments() -> Tested<()> {
    use Segment::{Close, Curve, Line, Move};
    let drawn = items(
        r"\pgfsys@moveto{1pt}{2pt}\pgfsys@lineto{\pgf@x+3pt}{-4pt}%
          \pgfsys@curveto{1pt}{0pt}{2pt}{1pt}{3pt}{3pt}\pgfsys@closepath
          \pgfsys@rect{0pt}{0pt}{5pt}{7pt}\pgfsys@stroke",
    )?;
    let path = [
        Move(at(1.0, 2.0)),
        Line(at(3.0, -4.0)),
        Curve(at(1.0, 0.0), at(2.0, 1.0), at(3.0, 3.0)),
        Close,
        Move(at(0.0, 0.0)),
        Line(at(5.0, 0.0)),
        Line(at(5.0, 7.0)),
        Line(at(0.0, 7.0)),
        Close,
    ];
    assert_eq!(drawn, [drawing(&path, None, Some(line()))]);
    Ok(())
}

#[test]
fn a_path_has_a_line_a_fill_or_a_clip() -> Tested<()> {
    const EVEN: &str = r"\pgfsys@eoruletrue";
    let odd = FillRule::EvenOdd;
    let fill = |rule| filled(BLACK, rule);
    let path = dot();
    let closed = [path[0], path[1], Segment::Close];
    let clip = |rule| {
        Item::Graphic(Graphic::Clip {
            path: path.into(),
            rule,
        })
    };
    for (before, command, expected) in [
        ("", "stroke", vec![drawing(&path, None, Some(line()))]),
        (
            "",
            "closestroke",
            vec![drawing(&closed, None, Some(line()))],
        ),
        (
            "",
            "fill",
            vec![drawing(&path, fill(FillRule::NonZero), None)],
        ),
        (EVEN, "fill", vec![drawing(&path, fill(odd), None)]),
        (
            EVEN,
            "fillstroke",
            vec![drawing(&path, fill(odd), Some(line()))],
        ),
        ("", "discardpath", vec![]),
        (
            r"\pgfsys@clipnext",
            "discardpath",
            vec![clip(FillRule::NonZero)],
        ),
        (
            r"\pgfsys@eoruletrue\pgfsys@clipnext",
            "fill",
            vec![drawing(&path, fill(odd), None), clip(odd)],
        ),
    ] {
        let commands = format!(r"{DOT}{before}\pgfsys@{command}\pgfsys@stroke\pgfsys@fill");
        assert_eq!(items(&commands)?, expected, "{before} {command}");
    }
    Ok(())
}

#[test]
fn a_line_has_its_width_its_ends_its_corners_and_its_dashes() -> Tested<()> {
    let dash = |lengths: &[f64], phase| Dash {
        lengths: lengths.iter().map(|size| pt(*size)).collect(),
        phase: pt(phase),
    };
    let dashed = |dash| Stroke { dash, ..line() };
    for (commands, expected) in [
        (
            r"\pgfsys@setlinewidth{2pt}",
            Stroke {
                width: pt(2.0),
                ..line()
            },
        ),
        (
            r"\pgfsys@roundcap",
            Stroke {
                cap: LineCap::Round,
                ..line()
            },
        ),
        (
            r"\pgfsys@rectcap",
            Stroke {
                cap: LineCap::Square,
                ..line()
            },
        ),
        (r"\pgfsys@rectcap\pgfsys@buttcap", line()),
        (
            r"\pgfsys@roundjoin",
            Stroke {
                join: LineJoin::Round,
                ..line()
            },
        ),
        (
            r"\pgfsys@beveljoin",
            Stroke {
                join: LineJoin::Bevel,
                ..line()
            },
        ),
        (r"\pgfsys@beveljoin\pgfsys@miterjoin", line()),
        (
            r"\pgfsys@setmiterlimit{2.5}",
            Stroke {
                miter_limit: 2.5,
                ..line()
            },
        ),
        (
            r"\pgfsys@setdash{3pt,1pt}{2pt}",
            dashed(dash(&[3.0, 1.0], 2.0)),
        ),
        (r"\pgfsys@setdash{3pt}{0pt}", dashed(dash(&[3.0, 3.0], 0.0))),
        (
            r"\def\list{1pt, 2pt,3pt}\pgfsys@setdash{\list}{0pt}",
            dashed(dash(&[1.0, 2.0, 3.0, 1.0, 2.0, 3.0], 0.0)),
        ),
        (r"\pgfsys@setdash{3pt}{0pt}\pgfsys@setdash{}{0pt}", line()),
        (r"\pgfsys@setdash{0pt,0pt}{0pt}", line()),
    ] {
        assert_eq!(stroke_after(commands)?, expected, "{commands}");
    }
    Ok(())
}

#[test]
fn a_scope_restores_the_lines_the_colors_and_the_maps() -> Tested<()> {
    let drawn = items(&format!(
        r"\pgfsys@beginscope
            \pgfsys@setlinewidth{{2pt}}\pgfsys@color@rgb{{1}}{{0}}{{0}}%
            {DOT}\pgfsys@fillstroke
          \pgfsys@endscope
          \pgfsys@beginpicture
            \pgfsys@transformcm{{0}}{{1}}{{-1}}{{0}}{{3pt}}{{4pt}}%
            \pgfsys@beginscope{DOT}\pgfsys@clipnext\pgfsys@discardpath\pgfsys@endscope
          \pgfsys@endpicture
          {DOT}\pgfsys@fillstroke"
    ))?;
    let red = Ink {
        color: Color::Rgb([1.0, 0.0, 0.0]),
        opacity: 1.0,
    };
    let red_line = Stroke {
        ink: red,
        width: pt(2.0),
        ..line()
    };
    let path = dot();
    let rule = FillRule::NonZero;
    let values = [0.0, -1.0, 1.0, 0.0, 13.0 * 65_536.0, 6.0 * 65_536.0];
    let clip = Item::Graphic(Graphic::Clip {
        path: path.into(),
        rule,
    });
    assert_eq!(
        drawn,
        [
            drawing(&path, filled(red, rule), Some(red_line)),
            Item::Graphic(Graphic::Save),
            Item::Graphic(Graphic::Transform(Matrix { values }.into())),
            Item::Graphic(Graphic::Save),
            clip,
            Item::Graphic(Graphic::Restore),
            Item::Graphic(Graphic::Restore),
            drawing(&path, filled(BLACK, rule), Some(line())),
        ]
    );
    Ok(())
}

#[test]
fn each_color_model_sets_the_color_of_the_line_and_the_fill() -> Tested<()> {
    let gray = Color::Gray(0.5);
    let rgb = Color::Rgb([0.25, 0.5, 1.0]);
    let cmy = Color::Cmyk([0.25, 0.5, 1.0, 0.0]);
    let cmyk = Color::Cmyk([0.25, 0.5, 1.0, 0.125]);
    let black = Color::Gray(0.0);
    for (command, line_color, fill_color) in [
        ("color@gray{0.5}", gray, gray),
        ("color@gray@stroke{0.5}", gray, black),
        ("color@gray@fill{0.5}", black, gray),
        ("color@rgb{.25}{.5}{1}", rgb, rgb),
        ("color@rgb@stroke{.25}{.5}{1}", rgb, black),
        ("color@rgb@fill{.25}{.5}{1}", black, rgb),
        ("color@cmy{.25}{.5}{1}", cmy, cmy),
        ("color@cmy@stroke{.25}{.5}{1}", cmy, black),
        ("color@cmy@fill{.25}{.5}{1}", black, cmy),
        ("color@cmyk{.25}{.5}{1}{.125}", cmyk, cmyk),
        ("color@cmyk@stroke{.25}{.5}{1}{.125}", cmyk, black),
        ("color@cmyk@fill{.25}{.5}{1}{.125}", black, cmyk),
    ] {
        let ink = |color, opacity| Ink { color, opacity };
        let commands = format!(
            r"\pgfsys@{command}\pgfsys@stroke@opacity{{0.5}}\pgfsys@fill@opacity{{0.25}}%
              {DOT}\pgfsys@fillstroke
              \pgfsys@color@reset\pgfsys@opacity{{1}}{DOT}\pgfsys@fillstroke"
        );
        let own_line = Stroke {
            ink: ink(line_color, 0.5),
            ..line()
        };
        let rule = FillRule::NonZero;
        let expected = [
            drawing(&dot(), filled(ink(fill_color, 0.25), rule), Some(own_line)),
            drawing(&dot(), filled(BLACK, rule), Some(line())),
        ];
        assert_eq!(items(&commands)?, expected, "{command}");
    }
    Ok(())
}

fn text_colors(program: &str) -> Tested<Vec<(usize, char, Ink)>> {
    let (pages, problems) = run(program)?;
    assert_eq!(problems, []);
    let mut colors = Vec::new();
    for (number, page) in pages.iter().enumerate() {
        let mut ink = BLACK;
        for item in page.items() {
            match item {
                Item::Graphic(Graphic::Ink(new)) => ink = *new,
                Item::Glyph { code, .. } => colors.push((number, char::from(*code), ink)),
                _ => {}
            }
        }
    }
    Ok(colors)
}

#[test]
fn a_text_has_the_color_of_the_specials_of_dvips() -> Tested<()> {
    let colors = text_colors(
        r"\f\shipout\hbox{a\special{color push rgb 1 0 0}c%
            \special{color push cmyk 0 1 0 0}m\special{color pop}l}%
          \shipout\hbox{e\special{color pop}f\special{color gray 0.5}g%
            \pgfsys@beginscope\pgfsys@fill@opacity{0.5}h\pgfsys@endscope i%
            \special{color push hsb 0.5 1 1}j\pgfsys@color@unstacked{x}k%
            \special{color pop}l}%
          \shipout\hbox{\special{color push ForestGreen}m\special{color pop}l}",
    )?;
    let solid = |color| Ink {
        color,
        opacity: 1.0,
    };
    let red = solid(Color::Rgb([1.0, 0.0, 0.0]));
    let gray = solid(Color::Gray(0.5));
    let expected = [
        (0, 'a', BLACK),
        (0, 'c', red),
        (0, 'm', solid(Color::Cmyk([0.0, 1.0, 0.0, 0.0]))),
        (0, 'l', red),
        (1, 'e', red),
        (1, 'f', BLACK),
        (1, 'g', gray),
        (
            1,
            'h',
            Ink {
                opacity: 0.5,
                ..gray
            },
        ),
        (1, 'i', gray),
        (1, 'j', solid(Color::Rgb([0.0, 1.0, 1.0]))),
        (1, 'k', solid(Color::Rgb([0.5; 3]))),
        (1, 'l', gray),
        (2, 'm', solid(Color::Cmyk([0.91, 0.0, 0.88, 0.12]))),
        (2, 'l', gray),
    ];
    assert_eq!(colors, expected);
    Ok(())
}

#[test]
fn a_box_in_a_picture_does_not_move_the_current_point() -> Tested<()> {
    let commands = r"\setbox3\hbox{\f a}\pgfsys@hbox3";
    let drawn = items(&format!(r"{commands}{DOT}\pgfsys@stroke"))?;
    let [Item::Glyph { at: place, .. }, line_after] = &drawn[..] else {
        return Err(format!("not a character and a drawing: {drawn:?}").into());
    };
    assert_eq!(*place, at(0.0, 0.0));
    assert_eq!(*line_after, drawing(&dot(), None, Some(line())));
    Ok(())
}

/// The package xcolor writes the names with its option `prologue`, which the
/// class acmart uses.
#[test]
fn a_color_has_the_last_meaning_of_its_name_in_the_file_of_xcolor() -> Tested<()> {
    let colors = text_colors(
        r"\immediate\openout1=\jobname.xcp
          \def\define#1#2{\immediate\write1{/#1\string{#2\string}XC\model}}%
          \def\model{rgb}\define{XC@mine}{0 0 1}\define{XC@mine}{0.25 0.5 1}\define{Red}{1 0 0}%
          \def\model{cmyk}\define{XC@min}{0 0 1 0}\def\model{gray}\define{XC@dark}{0.25}%
          \shipout\hbox{\f\special{color push  XC@mine}a\special{color  XC@min}c%
            \special{color  XC@dark}e\special{color  Red}g\special{color  Green}m%
            \special{color pop}}",
    )?;
    let expected = [
        ('a', Color::Rgb([0.25, 0.5, 1.0])),
        ('c', Color::Cmyk([0.0, 0.0, 1.0, 0.0])),
        ('e', Color::Gray(0.25)),
        ('g', Color::Rgb([1.0, 0.0, 0.0])),
        ('m', Color::Cmyk([1.0, 0.0, 1.0, 0.0])),
    ]
    .map(|(ch, color)| {
        let opacity = 1.0;
        (0, ch, Ink { color, opacity })
    });
    assert_eq!(colors, expected);
    Ok(())
}

#[test]
fn a_pattern_fills_with_tiles_in_its_color() -> Tested<()> {
    let blue = Ink {
        color: Color::Rgb([0.0, 0.0, 1.0]),
        opacity: 1.0,
    };
    let blue_line = Stroke {
        ink: blue,
        ..line()
    };
    let tile_path = |stroke| {
        let start = Point::default();
        let end = Point {
            x: pt(0.0),
            y: pt(-3.0),
        };
        let drawing = Drawing {
            path: [Segment::Move(start), Segment::Line(end)].into(),
            fill: None,
            stroke: Some(stroke),
        };
        vec![Graphic::Drawing(drawing.into())]
    };
    for (flag, command, stroke) in [
        (
            "0",
            r"\pgfsys@setpatternuncolored{hori}{0}{0}{1}",
            blue_line,
        ),
        ("1", r"\pgfsys@setpatterncolored{hori}", line()),
    ] {
        let drawn = items(&format!(
            r"\edef\code{{0 0 m 0 \number\dimexpr3pt\relax\space l S}}%
              \def\declare{{\pgfsys@declarepattern{{hori}}{{-.5pt}}{{0pt}}{{.5pt}}{{3pt}}%
                {{2pt}}{{3pt}}{{1.0}}{{0.5}}{{0.0}}{{1.0}}{{0pt}}{{1pt}}}}%
              \expandafter\declare\expandafter{{\code}}{{{flag}}}%
              {command}\pgfsys@fill@opacity{{0.5}}{DOT}\pgfsys@fill"
        ))?;
        let tiles = Tiles {
            items: tile_path(stroke),
            corners: [(-0.5, -3.0), (0.5, 0.0)].map(|(x, y)| Point { x: pt(x), y: pt(y) }),
            step: Point {
                x: pt(2.0),
                y: pt(3.0),
            },
            matrix: Matrix {
                values: [1.0, -0.5, 0.0, 1.0, 0.0, -65_536.0],
            },
        };
        let fill = Fill {
            paint: Paint::Tiles {
                tiles: tiles.into(),
                opacity: 0.5,
            },
            rule: FillRule::NonZero,
        };
        assert_eq!(drawn, [drawing(&dot(), Some(fill), None)], "{flag}");
    }
    Ok(())
}

#[test]
fn a_shading_is_a_box_with_the_size_of_its_colors() -> Tested<()> {
    const STOPS: &str = "rgb(0pt)=(1,0,0); gray(5pt)=(0.25);color(20pt)=(name)";
    let stops = [
        (0.0, Color::Rgb([1.0, 0.0, 0.0])),
        (0.25, Color::Rgb([0.25; 3])),
        (1.0, Color::Rgb([0.5; 3])),
    ];
    for (command, size, gradient) in [
        (
            format!(r"\pgfsys@horishading{{s}}{{8pt}}{{{STOPS}}}"),
            [20.0, 8.0],
            Gradient::Linear(at(0.0, 0.0), at(20.0, 0.0)),
        ),
        (
            format!(r"\pgfsys@vertshading{{s}}{{8pt}}{{{STOPS}}}"),
            [8.0, 20.0],
            Gradient::Linear(at(0.0, 0.0), at(0.0, 20.0)),
        ),
        (
            format!(r"\pgfsys@radialshading{{s}}{{\pgf@x=1pt \pgf@y=-2pt }}{{{STOPS}}}"),
            [40.0, 40.0],
            Gradient::Radial {
                focus: at(21.0, 18.0),
                center: at(20.0, 20.0),
                radius: pt(20.0),
            },
        ),
    ] {
        let drawn = items(&format!(
            r"{command}\setbox3\hbox{{\csname @pgfshadings!\endcsname}}%
              \copy3\vrule width\wd3 height\ht3 depth\dp3"
        ))?;
        let [width, height] = size.map(pt);
        let shading = Shading {
            at: at(0.0, 0.0),
            width,
            height,
            gradient,
            stops: stops.to_vec(),
            opacity: 1.0,
        };
        let rule = Item::Graphic(Graphic::Rule {
            at: at(size[0], 0.0),
            width,
            height,
        });
        assert_eq!(
            drawn,
            [Item::Graphic(Graphic::Shading(shading.into())), rule],
            "{command}"
        );
    }
    Ok(())
}

#[test]
fn an_incorrect_special_is_a_problem_and_draws_nothing() -> Tested<()> {
    for (text, detail) in [
        ("weavon:pgf:1 l", "l"),
        ("weavon:pgf:1 1 l", "l"),
        ("weavon:pgf:h", "h"),
        ("weavon:pgf:1 m 2", "m"),
        ("weavon:pgf:3 J", "J"),
        ("weavon:pgf:d", "d"),
        ("weavon:pgf:1 2 rg", "rg"),
        ("weavon:pgf:1 0 0 1 1 cm", "cm"),
        ("weavon:pgf:1e300 0 0 1e300 1 1 1e99 cm", "cm"),
        ("weavon:pgf:nan", "nan"),
        ("weavon:pgf:unknown", "unknown"),
        ("weavon:pgf:Q", "Q"),
        ("weavon:pgf:q", "q"),
        ("weavon:pgf:]", "]"),
        ("weavon:pgf:1 [", "["),
        ("weavon:pgf:0 0 1 1 0 1 1 0 0 1 0 0 [", "["),
        ("weavon:pgf:0 0 1 1 1 1 1 0 0 1 0 0 [", "["),
        ("weavon:pgf:1 1 0 0 1 1 0 1 1 1 axial", "axial"),
        ("color pop", "color pop"),
        ("color push rgb 1 0", "push rgb 1 0"),
        ("color red", "red"),
        ("color push Red Green", "push Red Green"),
        ("weavon:char:20013", "20013"),
        ("weavon:char:a 65536", "a 65536"),
        ("weavon:char:55296 65536", "55296 65536"),
        ("weavon:char:10 65536", "10 65536"),
        ("weavon:char:20013 0", "20013 0"),
        ("weavon:char:20013 1073741824", "20013 1073741824"),
    ] {
        let (pages, problems) = run(&format!(r"\shipout\hbox{{\special{{{text}}}}}"))?;
        let problems: Vec<_> = problems
            .iter()
            .map(|found| (found.problem, found.detail.as_str()))
            .collect();
        assert_eq!(problems, [(Problem::BadSpecial, detail)], "{text}");
        assert_eq!(pages[0].items(), [], "{text}");
    }
    Ok(())
}

#[test]
fn a_page_closes_each_scope_that_is_open() -> Tested<()> {
    let program = r"\shipout\hbox{\special{weavon:pgf:q 1 0 0 1 0 0 cm q 1 0 0 1 0 0 cm}}";
    let (pages, problems) = run(program)?;
    let count = |kind: &Item| pages[0].items().iter().filter(|item| *item == kind).count();
    assert_eq!(
        [
            count(&Item::Graphic(Graphic::Save)),
            count(&Item::Graphic(Graphic::Restore))
        ],
        [2, 2]
    );
    assert_eq!(problems.len(), 2);
    Ok(())
}

#[test]
fn a_character_of_the_special_has_a_size_a_place_and_the_color_of_the_text() -> Tested<()> {
    let drawn = items(
        r"\special{color push rgb 1 0 0}\kern2pt\special{weavon:char:20013 655360}%
          \special{color pop}",
    )?;
    let red = Ink {
        color: Color::Rgb([1.0, 0.0, 0.0]),
        opacity: 1.0,
    };
    let character = Item::Graphic(Graphic::Character {
        character: '中',
        size: Scaled(655_360),
        at: at(2.0, 0.0),
    });
    assert_eq!(drawn, [Item::Graphic(Graphic::Ink(red)), character]);
    Ok(())
}

#[test]
fn a_different_special_stays_a_text() -> Tested<()> {
    let expected = Item::Special {
        at: at(0.0, 0.0),
        text: "papersize=1in,1in".into(),
    };
    assert_eq!(items(r"\special{papersize=1in,1in}")?, [expected]);
    Ok(())
}

#[test]
fn a_marked_position_is_the_distance_from_the_lower_left_corner_of_the_page() -> Tested<()> {
    // The origin of a TeX page is one inch from the left and the top edge.
    const INCH: i32 = 4_736_286;
    let (pages, problems) = run(r"\def\pgfqpoint#1#2{\pgf@x=#1\pgf@y=#2}
        \pdfpageheight=300pt \chardef\@auxout=3 \immediate\openout3=marks
        \def\name{here}
        \shipout\vbox{\kern20pt\hbox{\kern30pt\pgfsys@markposition{\name}}\let\name=\relax}
        \immediate\closeout3 \let\@auxout=\undefined
        \pgfsys@getposition{here}\early \input marks
        \pgfsys@getposition{here}\late \pgfsys@getposition{pgfpageorigin}\origin
        \shipout\hbox{\ifx\early\relax\late\pgfsys@moveto{\pgf@x}{\pgf@y}%
          \origin\pgfsys@lineto{\pgf@x}{\pgf@y}\fi
          \pgfsys@markposition{there}\pgfsys@stroke}")?;
    assert_eq!(problems, []);
    // The second page draws at its own origin, so its `y` is the distance up.
    let place = Point {
        x: Scaled(INCH + pt(30.0).0),
        y: Scaled(INCH + pt(20.0).0 - pt(300.0).0),
    };
    let zero = Scaled(0);
    let expected = [
        Segment::Move(place),
        Segment::Line(Point { x: zero, y: zero }),
    ];
    let path = pages.get(1).map(Page::items);
    assert_eq!(path, Some(&[drawing(&expected, None, Some(line()))][..]));
    Ok(())
}
