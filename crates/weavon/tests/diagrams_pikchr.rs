//! The Pikchr renderer: a drawing for each part of the language, the places
//! of the objects, the messages for a wrong source, the size limits and
//! changed sources.
//!
//! Set `WEAVON_DIAGRAM_OUT` to a folder to get each drawing as a file.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a test fails through a panic"
)]

#[path = "diagrams_checks.rs"]
mod checks;

use checks::{assert_has_texts, assert_texts_apart, attribute, draw, fuzz, number, texts};
use weavon::diagrams::{DiagramOptions, render_diagram_svg};

/// A Pikchr source with the texts that its drawing must have.
struct Drawing {
    name: &'static str,
    source: &'static str,
    texts: &'static [&'static str],
}

const DRAWINGS: &[Drawing] = &[
    Drawing {
        name: "pikchr-markdown-formatter",
        source: r##"arrow right 200% "Markdown" "Source"
box rad 10px "Markdown" "Formatter" "(markdown.c)" fit
arrow right 200% "HTML+SVG" "Output"
arrow <-> down 70% from last box.s
box same "Pikchr" "Formatter" "(pikchr.c)" fit
"##,
        texts: &[
            "Markdown",
            "Source",
            "(markdown.c)",
            "HTML+SVG",
            "(pikchr.c)",
        ],
    },
    Drawing {
        name: "pikchr-shapes",
        source: r##"box "box"
circle "circle" at 1 right of previous
ellipse "ellipse" at 1 right of previous
oval "oval" at 1 right of previous
cylinder "cylinder" at .8 below first box
file "file" at 1 right of previous
diamond "diamond" at 1 right of previous
line "line" above from .8 below last cylinder.w
arrow "arrow" above from 1 right of previous
spline from previous+(1.8cm,-.2cm) \
   go right .15 then .3 heading 30 then .5 heading 160 then .4 heading 20 \
   then right .15
"spline" at 3rd vertex of previous
dot at .6 below last line
text "dot" with .s at .2cm above previous.n
arc from 1 right of previous dot
text "arc" at (previous.start, previous.end)
text "text" at 1.3 right of start of previous arc
"##,
        texts: &[
            "box", "circle", "ellipse", "oval", "cylinder", "file", "diamond", "line", "arrow",
            "spline", "dot", "arc", "text",
        ],
    },
    Drawing {
        name: "pikchr-anchors",
        source: r##"A: box
dot color red at A.nw ".nw " rjust above
dot same at A.w ".w " rjust
dot same at A.sw ".sw " rjust below
dot same at A.s ".s" below
dot same at A.se " .se" ljust below
dot same at A.e " .e" ljust
dot same at A.ne " .ne" ljust above
dot same at A.n ".n" above
dot same at A.c " .c" ljust
A: circle at 1.5 right of A
dot color red at A.nw ".nw " rjust above
dot same at A.w ".w " rjust
dot same at A.sw ".sw " rjust below
dot same at A.s ".s" below
dot same at A.se " .se" ljust below
dot same at A.e " .e" ljust
dot same at A.ne " .ne" ljust above
dot same at A.n ".n" above
dot same at A.c " .c" ljust
A: cylinder at 1.5 right of A
dot color red at A.nw ".nw " rjust above
dot same at A.w ".w " rjust
dot same at A.sw ".sw " rjust below
dot same at A.s ".s" below
dot same at A.se " .se" ljust below
dot same at A.e " .e" ljust
dot same at A.ne " .ne" ljust above
dot same at A.n ".n" above
dot same at A.c " .c" ljust
"##,
        texts: &[".nw", ".n", ".ne", ".w", ".c", ".e", ".sw", ".s", ".se"],
    },
    Drawing {
        name: "pikchr-around-an-obstacle",
        source: r##"box "Origin"
Obstacle: oval ht 300% wid 30% with .n at linewid right of Origin.ne;
box "Destination" with .nw at linewid right of Obstacle.n
line invis from 1st oval.s to 1st oval.n "Obstacle" aligned
X: \
   arrow from Origin.s \
      down until even with 1cm below Obstacle.s \
      then right until even with Destination.s \
      then to Destination.s
line invis color gray from X.start to 2nd vertex of X \
    "down until even with" aligned small \
    "1cm below Obstacle.s" aligned small
line invis color gray from 2nd vertex of X to 3rd vertex of X \
    "right until even with Destination.s" aligned small above
line invis color gray from 3rd vertex of X to 4th vertex of X \
    "to Destination.s" aligned small above
assert( 2nd vertex of X == (Origin.s, 1cm below Obstacle.s) )
assert( 3rd vertex of X == (Destination.s, 1cm below Obstacle.s) )
"##,
        texts: &["Origin", "Obstacle", "Destination", "to Destination.s"],
    },
    Drawing {
        name: "pikchr-dimensions",
        source: r##"leftmargin = 1cm
A1: arrow thick right 4cm up 3cm
dot at A1.start
X1: line thin color gray from (0,-3mm) down 0.4cm
X2: line same from (4cm,-3mm) down 0.4cm
arrow thin color gray from X1 to X2 "4cm" above
X3: line same from (4cm+3mm,0) right 0.4cm
X4: line same from (4cm+3mm,3cm) right .4cm
arrow thin color gray from X3 to X4 "3cm" aligned above
X5: line same from A1.start go 4mm heading 90+53.13010235
X6: line same from A1.end go 4mm heading 90+53.13010235
arrow thin color gray from X5 to X6 "5cm" below aligned
line same from (0,1cm) up 1cm
spline -> from 1.5cm heading 0 from A1.start \
   to 1.5cm heading 10 from A1.start \
   to 1.5cm heading 20 from A1.start \
   to 1.5cm heading 30 from A1.start \
   to 1.5cm heading 40 from A1.start \
   to 1.5cm heading 53.13 from A1.start \
   thin color gray "53.13&deg;" aligned center small
"##,
        texts: &["4cm", "3cm", "5cm", "53.13\u{b0}"],
    },
    Drawing {
        name: "pikchr-cylinder-size",
        source: r##"A: cylinder thick rad 150%
line thin color gray left 70% from 2mm left of (A.w,A.n)
line same from 2mm left of (A.w,A.s)
text "height" at (7/8<previous.start,previous.end>,1/2<1st line,2ndline>)
line thin color gray from previous text.n up until even with 1st line ->
line thin color gray from previous text.s down until even with 2nd line ->
X1: line thin color gray down 50% from 2mm below (A.w,A.s)
X2: line thin color gray down 50% from 2mm below (A.e,A.s)
text "width" at (1/2<X1,X2>,6/8<X1.start,X1.end>)
line thin color gray from previous text.w left until even with X1 ->
line thin color gray from previous text.e right until even with X2 ->
X3: line thin color gray right 70% from 2mm right of (A.e,A.ne)
X4: line thin color gray right 70% from A.rad below start of X3
text "radius" at (6/8<X4.start,X4.end>,1/2<X3,X4>)
line thin color gray from (previous,X4) down 30% <-
line thin color gray from (previous text,X3) up 30% <-
"##,
        texts: &["height", "width", "radius"],
    },
    Drawing {
        name: "pikchr-container",
        source: r##"A: [
  oval "Hello"
  arrow
  box "World" radius 4px
]
Border: box thin width A.width+0.5in height A.height+0.5in at A.center
Caption: text "Diagram Caption" italic with .n at 0.1in below Border.s
arrow from A.World.n up 100% then right 1
circle "out" fit
"##,
        texts: &["Hello", "World", "Diagram Caption", "out"],
    },
    Drawing {
        name: "pikchr-text",
        source: r##"box wid 300% \
     "above-ljust" above ljust \
     "above-rjust" above rjust \
     "centered" center \
     "below-ljust" below ljust \
     "below-rjust" below rjust
move to 1cm below last box.s
down
box "small small" small small "small" small \
    "(normal)" italic \
    "big" big "big big" big big ht 200%
move
box "ljust" ljust "longer line" ljust "even longer line" ljust fit
move
box "rjust" rjust "longer line" rjust "even longer line" rjust fit
move
box "monospace text" monospace "bold" bold "bold-italic" bold italic fit
"##,
        texts: &[
            "above-ljust",
            "centered",
            "below-rjust",
            "big big",
            "bold-italic",
            "monospace text",
        ],
    },
    Drawing {
        name: "pikchr-chop",
        source: r##"file "A"
cylinder "B" at 5cm heading 125 from A
arrow <-> from A to B chop "from A to B chop" aligned above
circle "C1" fit at 3 right of A
circle "C0" at C1+(2.5cm,-0.3cm) fit
arrow from C1 to C0 "aligned" aligned above <- chop
E: ellipse "E" at 1.2 below C1
D: diamond "D" at 1.5 right of E
arrow from E to D chop
arrow from C1 to E chop
arrow from C0 to D chop color blue dashed
"##,
        texts: &["from A to B chop", "C1", "C0", "aligned", "E", "D"],
    },
    Drawing {
        name: "pikchr-styles",
        source: r##"boxrad = 12px
box color blue "color blue"
move
box fill lightgray "fill lightgray"
move
box color white fill blue "color white" "fill blue"
down
box dashed "dashed" with .n at 1cm below 1st box.s
line dotted
box dotted "dotted" thick
line dashed 0.1
box thick thick "thick" "thick" fill 0xffe4c4
right
line go 3cm heading 150 then 3cm west close fill 0x006000 color White "green" below "triangle" below
"##,
        texts: &[
            "color blue",
            "fill lightgray",
            "dashed",
            "dotted",
            "green",
            "triangle",
        ],
    },
    Drawing {
        name: "pikchr-macros",
        source: r##"# A bit field drawing with macros
boxht = 0.3
define field { box $1 wid $2*0.09 fill $3 }
field("Version", 8, lightblue)
field("Flags", 8, lightyellow)
field("Length", 16, lightgreen)
define node { circle rad 0.2 $1 at ($2, -1) }
node("A", 0); node("B", 1); node("C", 2)
define link { arc -> from $1 to $2 cw chop }
link(1st circle, 2nd circle)
link(2nd circle, 3rd circle)
arc -> from 3rd circle to 1st circle cw chop color red
"##,
        texts: &["Version", "Flags", "Length", "A", "B", "C"],
    },
    Drawing {
        name: "pikchr-arcs",
        source: r##"arc; arc; arc; arc
move right 1
arc cw -> ; arc cw <-
right
arc <-> rad 0.5 from (3,0)
spline from (4,0) right 0.5 then up 0.5 then right 0.5 then down 0.8 -> "spline" 
line rad 0.1 from (4,-1) right .5 then down .3 then right .5 <-> 
line rad 0.1 from (2,-1) right .5 then down .3 then left .5 close fill pink
"##,
        texts: &["spline"],
    },
    Drawing {
        name: "pikchr-direction",
        source: r##"down
box "one"; arrow; circle "two"; arrow; oval "three"
left; arrow; diamond "four"
up; arrow; file "five"; arrow <- ; cylinder "six"
"##,
        texts: &["one", "two", "three", "four", "five", "six"],
    },
    Drawing {
        name: "pikchr-branches",
        source: r##"scale = 0.8
fill = white
linewid *= 0.5
circle "C0" fit
circlerad = previous.radius
arrow
circle "C1"
arrow
circle "C2"
arrow
circle "C4"
arrow
circle "C6"
circle "C3" at dist(C2,C4) heading 30 from C2
arrow
circle "C5"
arrow from C2 to C3 chop
arrow from C5 to C6 chop
box height C3.y-C2.y \
    width (C5.e.x-C0.w.x)+linewid \
    with .w at 0.5*linewid west of C0.w \
    behind C0 \
    fill 0xc6e2ff thin color gray
box same width previous.e.x - C2.w.x \
    with .se at previous.ne \
    fill 0x9accfc
"trunk" below at 2nd last box.s
"feature branch" above at last box.n
"##,
        texts: &["C0", "C6", "C3", "trunk", "feature branch"],
    },
    Drawing {
        name: "pikchr-nested",
        source: r##"down
Outer: [
  right
  In: [ box "a" fit; arrow 50%; box "b" fit ]
  move 50%
  C: circle "c" fit
]
box thin dashed wid Outer.wid+0.2 ht Outer.ht+0.2 at Outer.c
arrow from Outer.C.s down 0.6
D: ellipse "done" fit
arrow from Outer.In.s to D.w
B1: 1st box of Outer.In
line from (B1,Outer.In.n) up 0.2 then right until even with Outer.C then to Outer.C.n ->
"##,
        texts: &["a", "b", "c", "done"],
    },
    Drawing {
        name: "pikchr-fitted-text",
        source: r##"boxwid = 0; boxht = 0
box "Hello"; move; box "A longer label" "with multiple lines" "of label text"
down
oval "An oval with a text" fit with .n at 0.3 below last box.s
move 50%
ellipse "An ellipse" "with two lines" fit
move 50%
diamond "A diamond" "with two" "or three lines" fit
right
circle "A circle" "with text" fit with .w at 0.4 right of last ellipse.e
move 40%
cylinder "Database" "main" "replica" fit
move 40%
file "report.pdf" "42 pages" fit
circle "small" small "big" big "mono" mono fit with .n at 0.3 below last cylinder.s
box "left" ljust "right side" rjust "mid" fit
"##,
        texts: &[
            "A longer label",
            "or three lines",
            "replica",
            "report.pdf",
            "right side",
        ],
    },
    Drawing {
        name: "pikchr-release-train",
        source: r##"T: text "Release train" big bold
down
line invis 40% from T.s
B: box "main" wid 3 ht 0.35 fill 0xeef2ff
right
arrow from B.sw + (0.4,0) down 0.4
box "rc.1" fit fill 0xfff8c4
arrow
box "rc.2" fit same as last box
arrow
box "1.0" bold fit fill lightgreen
spline -> from last box.e right until even with 0.4 right of B.e \
  then up until even with B then to B.e color gray dashed
"tests pass" ljust at 0.08 right of 3rd arrow.c
"tag and merge" at 0.12 above (B, last box)
"##,
        texts: &["Release train", "rc.1", "rc.2", "1.0"],
    },
    Drawing {
        name: "pikchr-units",
        source: r##"margin = 5mm
box wid 2cm ht 1cm "2cm"
line right 25.4mm "1in" above
circle rad 0.25in "r"
arrow 48px
cylinder diameter 12pt "cyl" 
print "x", 1cm
$a = 3; $a += 1; $a /= 2
assert($a == 2)
dot color red at 1/2 of the way between 1st box and last circle
text "half" small with .n at 0.5<1st box.s,last circle.s>
box "min" wid max(0.5, abs(-0.6)) ht sqrt(0.09) at 1.0 below 1st circle
"##,
        texts: &["2cm", "1in", "cyl", "half", "min"],
    },
];

#[test]
fn diagrams_pikchr_draws_each_part_of_the_language() {
    assert!(DRAWINGS.len() >= 12);
    for drawing in DRAWINGS {
        let svg = draw(drawing.name, "pikchr", drawing.source);
        assert_has_texts(drawing.name, &svg, drawing.texts);
        assert_texts_apart(drawing.name, &svg);
    }
}

fn svg(source: &str) -> String {
    draw(source, "pikchr", source)
}

/// The tags of one element, without the element name.
fn tags<'a>(svg: &'a str, element: &str) -> Vec<&'a str> {
    svg.split('<')
        .filter_map(|part| part.strip_prefix(element)?.split('>').next())
        .filter(|tag| tag.starts_with(' '))
        .collect()
}

/// The left, top, width and height of each rectangle.
fn boxes(svg: &str) -> Vec<[f64; 4]> {
    tags(svg, "rect")
        .iter()
        .map(|tag| ["x", "y", "width", "height"].map(|name| number(tag, name).expect("a number")))
        .collect()
}

/// The points of each path that has only straight lines.
fn paths(svg: &str) -> Vec<Vec<(f64, f64)>> {
    tags(svg, "path")
        .iter()
        .map(|tag| {
            let data = attribute(tag, "d").expect("a path has data");
            let values: Vec<f64> = data
                .split(['M', 'L', ' '])
                .filter(|part| !part.is_empty())
                .map(|part| part.parse().expect("a straight line"))
                .collect();
            values.chunks(2).map(|pair| (pair[0], pair[1])).collect()
        })
        .collect()
}

#[test]
fn diagrams_pikchr_puts_objects_beside_each_other() {
    // One inch is 128 pixels, and a box is 0.75 by 0.5 inches.
    for (direction, places) in [
        ("right", [(-48.0, -32.0), (112.0, -32.0)]),
        ("left", [(-48.0, -32.0), (-208.0, -32.0)]),
        ("down", [(-48.0, -32.0), (-48.0, 96.0)]),
        ("up", [(-48.0, -32.0), (-48.0, -160.0)]),
    ] {
        let svg = svg(&format!("{direction}; box; line; box"));
        let found: Vec<(f64, f64)> = boxes(&svg).iter().map(|b| (b[0], b[1])).collect();
        assert_eq!(found, places, "{direction}");
    }
}

#[test]
fn diagrams_pikchr_reads_each_form_of_a_position() {
    // Each position is the point 1 inch right of and 1 inch below A.
    let same = [
        "A + (1, -1)",
        "A - (-1, 1)",
        "(B, C)",
        "1 below B",
        "1 right of C",
        "1 south of B",
        "sqrt(2) heading 135 from A",
        "0.5 of the way between A and (2, -2)",
        "0.5 way between A and (2, -2)",
        "1/2 between A and 2, -2",
        "0.5<A, (2, -2)>",
        "(B.x, C.y)",
        "2nd vertex of last line",
        "end of 1st line",
        "last line.end",
        "(1 below B)",
        "1, -1",
        "Blk.D",
        "1st dot of Blk",
        "last dot of last []",
        "D3",
    ];
    for position in same {
        let source = format!(
            "A: dot at (0,0); B: dot at (1,0); C: dot at (0,-1)\n\
             line from A to (1,-1)\nBlk: [ D: dot; box ] with .D at 1,-1\n\
             D3: 1, -1\nassert(({position}) == (1, -1))"
        );
        let source = source.replace("with .D at 1,-1", "with .w at (1-dotrad, -1)");
        draw(position, "pikchr", &source);
    }
}

#[test]
fn diagrams_pikchr_calculates_numbers() {
    for (expression, value) in [
        ("1 + 2 * 3", 7.0),
        ("(1 + 2) * 3", 9.0),
        ("-2 + 1", -1.0),
        ("7 / 2 - 1", 2.5),
        ("abs(-3) + int(2.9)", 5.0),
        ("max(1, 2) * min(3, 4)", 6.0),
        ("cos(0) + sin(0)", 1.0),
        ("dist((0,0), (3,4))", 5.0),
        ("2.54cm + 25.4mm + 72pt + 96px + 6pc + 1in", 6.0),
        ("0x10", 16.0),
        ("boxwid + $x", 2.75),
        ("B.wid + B.ht", 1.25),
        ("B.e.x - B.w.x", 0.75),
        ("(thickness)", 0.015),
    ] {
        let source = format!("$x = 1; $x *= 4; $x /= 2\nB: box\nassert({expression} == {value})");
        draw(expression, "pikchr", &source);
    }
}

#[test]
fn diagrams_pikchr_gives_a_line_its_path() {
    let first = |source: &str| paths(&svg(source)).remove(0);
    let line = |points: &[(f64, f64)]| -> Vec<(f64, f64)> {
        points
            .iter()
            .map(|&(x, y)| (x * 128.0, y * 128.0))
            .collect()
    };
    let bent = line(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]);
    assert_eq!(first("line right 1 then down 1"), bent);
    assert_eq!(first("line to (1,0) to (1,-1)"), bent);
    assert_eq!(first("line go 1 heading 90 then 1 south"), bent);
    assert_eq!(first("line wid 2 right 50% then down 1"), bent);
    assert_eq!(
        first("line right until even with (1,5) then down until even with (7,-1)"),
        bent
    );
    // Two directions without `then` are one segment.
    let slope = line(&[(0.0, 0.0), (1.0, 1.0)]);
    assert_eq!(first("line right 1 down 1"), slope);
    assert_eq!(first("line down 1 from (0,0) right 1"), slope);
    assert_eq!(paths(&svg("line right 1 down 1; line same"))[1].len(), 2);
    assert!(svg("line right 1 then up 1 close fill red").contains(" Z\" fill=\"red\""));
}

#[test]
fn diagrams_pikchr_stops_a_line_at_the_outline() {
    let svg = svg("circle rad 0.5; circle rad 0.5 at (3,0); box at (0,-2)\n\
                   line from 1st circle to 2nd circle chop\n\
                   line from 1st circle to last box chop");
    let paths = paths(&svg);
    assert_eq!(paths[0], [(64.0, 0.0), (320.0, 0.0)]);
    assert_eq!(paths[1], [(0.0, 64.0), (0.0, 224.0)]);
}

#[test]
fn diagrams_pikchr_draws_arrowheads_in_the_line_color() {
    let heads = |source: &str| tags(&svg(source), "polygon").len();
    assert_eq!(heads("line"), 0);
    assert_eq!(heads("arrow"), 1);
    assert_eq!(heads("line <->"), 2);
    assert_eq!(heads("spline \u{2192}"), 1);
    assert_eq!(heads("arc <-"), 1);
    let svg = svg("arrow color blue");
    let head = tags(&svg, "polygon")[0];
    assert_eq!(attribute(head, "fill"), Some("blue"));
    assert!(attribute(head, "points").is_some_and(|points| points.starts_with("64,0 ")));
}

#[test]
fn diagrams_pikchr_puts_a_text_around_the_center() {
    let rows = |source: &str| -> Vec<(String, f64)> {
        let svg = svg(source);
        let texts = texts(&svg).into_iter();
        texts
            .map(|text| (text.content, f64::midpoint(text.top, text.bottom)))
            .collect()
    };
    let row = |name: &str, y: f64| (name.to_owned(), y);
    assert_eq!(rows("box \"a\""), [row("a", 0.0)]);
    let three = [row("a", -17.9), row("b", 0.0), row("c", 17.9)];
    let found = rows("box \"a\" \"b\" \"c\"");
    for (found, wanted) in found.iter().zip(&three) {
        assert_eq!(found.0, wanted.0);
        assert!((found.1 - wanted.1).abs() < 0.2, "{found:?}");
    }
    // A single mark moves the other text to the other side of the line.
    let marked = rows("line \"a\" above \"b\"");
    assert!(marked[0].1 < 0.0 && marked[1].1 > 0.0, "{marked:?}");
}

#[test]
fn diagrams_pikchr_fits_an_object_to_its_text() {
    for class in [
        "box", "circle", "cylinder", "diamond", "ellipse", "file", "oval",
    ] {
        let words = "\"A longer text\" \"in two lines\"";
        let svg = svg(&format!(
            "B: {class} {words} fit\nT: text {words} at B\n\
             assert(max(B.wid, T.wid) == B.wid)\nassert(max(B.ht, T.ht) == B.ht)"
        ));
        assert_eq!(texts(&svg).len(), 4, "{class}");
    }
}

#[test]
fn diagrams_pikchr_draws_the_layers_in_order() {
    let svg = svg("A: box fill red\nbox fill blue behind A at A\nbox same at 1,1");
    let fills: Vec<Option<&str>> = tags(&svg, "rect")
        .iter()
        .map(|tag| attribute(tag, "fill"))
        .collect();
    assert_eq!(fills, [Some("blue"), Some("blue"), Some("red")]);
}

#[test]
fn diagrams_pikchr_adds_the_margins() {
    let size = |source: &str| {
        let svg = svg(source);
        (number(&svg, "width"), number(&svg, "height"))
    };
    let (width, height) = size("box");
    let wider = size("margin = 0.5; leftmargin = -0.5; box");
    assert_eq!(wider, (width.map(|w| w + 64.0), height.map(|h| h + 128.0)));
}

#[test]
fn diagrams_pikchr_a_wrong_source_gives_a_message_with_its_line() {
    let cases = [
        ("box\nrocket", "line 2: the object 'rocket' is not known"),
        ("box shiny", "line 1: the attribute 'shiny' is not known"),
        ("box from (0,0)", "the attribute 'from'"),
        ("line at (0,0)", "the attribute 'at'"),
        ("box at", "a number or a position is expected"),
        ("box wid", "a number or a position is expected"),
        ("arrow from A to B", "no object has the name 'A'"),
        ("box; arrow from last circle", "there is no such object"),
        ("box wid huge", "the name 'huge' has no value"),
        ("box wid 1/0", "a division by zero"),
        ("x = 1e300 * 1e300", "a number is too large"),
        ("x = sqrt(-1)", "no square root"),
        ("box \"open", "line 1: a text has no closing quote"),
        ("box /* open", "a comment has no end"),
        ("[ box", "a '[' has no ']'"),
        ("box ]", "a ']' has no '['"),
        ("define f { box", "a macro body has no closing brace"),
        ("define f { box $1 }\nf(1", "no closing parenthesis"),
        ("\nassert(1 == 2)", "line 2: the two values of the 'assert'"),
        ("circle circle", "the attribute 'circle'"),
        ("box; line from 3rd vertex of last box", "this vertex"),
        ("box \u{7}", "is not expected"),
        ("[box] wid 3", "a block has the size of its objects"),
    ];
    for (source, message) in cases {
        let error = render_diagram_svg("pikchr", source, &DiagramOptions::default())
            .expect_err("the source is wrong");
        assert!(error.contains(message), "{source:?}: {error}");
    }
}

#[test]
fn diagrams_pikchr_stops_at_the_limits() {
    let nested = |open: &str, close: &str, count: usize| {
        format!("{}{}{}", open.repeat(count), "1", close.repeat(count))
    };
    let cases = [
        ("box\n".repeat(257), "256 objects (the node limit)"),
        ("line\n".repeat(1025), "1024 lines (the edge limit)"),
        (
            format!("x = {}", nested("(", ")", 5000)),
            "the nesting limit",
        ),
        (format!("x = {}1", "-".repeat(5000)), "the nesting limit"),
        (
            format!("box; dot at {}last box", "1 below ".repeat(5000)),
            "the nesting limit",
        ),
        (
            format!("dot at 1st dot of {}last []", "1st [] of ".repeat(5000)),
            "the nesting limit",
        ),
        ("[".repeat(5000), "the nesting limit"),
        ("define f { f }\nf".to_owned(), "the macro limit"),
        (
            "box \"a\" \"b\" \"c\" \"d\" \"e\" \"f\"".to_owned(),
            "the text limit",
        ),
        (
            format!(
                "line {}\n{}",
                "to 1,1 ".repeat(1000),
                "line same\n".repeat(100)
            ),
            "the point limit",
        ),
        ("box wid 1000".to_owned(), "the size limit"),
        (
            "scale = 1e200; box; line to 1e200, 0".to_owned(),
            "the size limit",
        ),
        (format!("box \"{}\"", "x".repeat(600)), "the label limit"),
    ];
    for (source, message) in cases {
        let start: String = source.chars().take(40).collect();
        let error = render_diagram_svg("pikchr", &source, &DiagramOptions::default())
            .expect_err("over the limit");
        assert!(error.contains(message), "{start:?}: {error}");
    }
}

#[test]
fn diagrams_pikchr_a_number_that_is_too_large_gives_a_message() {
    let cases = [
        ("box wid 1e308 * 10", "a number is too large"),
        (
            "boxwid = 1e308; box wid 1000% wid 0%",
            "a number is too large",
        ),
        (
            "box at (1e308, 1e308) + (1e308, 1e308) - (1e308, 1e308) - (1e308, 1e308)",
            "a number is too large",
        ),
        (
            "box at (1e308, 0) + (1e308, 0) - (1e308, 0)",
            "a number is too large",
        ),
        (
            "box at (1e308, 0) + 1e308, 0 - 1e308, 0",
            "a number is too large",
        ),
        (
            "box at 1 between (-1e308, 0) and (1e308, 0)",
            "a number is too large",
        ),
        (
            "circlerad = 1e308; circle; x = last circle.diameter",
            "a number is too large",
        ),
        (
            "margin = 1e308; leftmargin = 1e308; box \"hi\"",
            "the size limit",
        ),
        ("scale = 1e308; box \"hi\"", "the size limit"),
        ("file wid 1e308 ht 1e308", "the size limit"),
        ("arrow from (1e308,0) to (-1e308,0)", "the size limit"),
        ("box at (1e20, 0)", "the size limit"),
        ("box \"far\" at (0, -1e20)", "the size limit"),
        ("arrowht = 1e308; arrow", "the size limit"),
        ("arc rad 1e200", "the size limit"),
    ];
    for (source, message) in cases {
        let error =
            render_diagram_svg("pikchr", source, &DiagramOptions::default()).expect_err(source);
        assert!(error.contains(message), "{source:?}: {error}");
    }
}

fn assert_above_the_size_limit(sources: &[&str]) {
    for source in sources {
        let error =
            render_diagram_svg("pikchr", source, &DiagramOptions::default()).expect_err(source);
        assert!(error.contains("the size limit"), "{source:?}: {error}");
    }
}

#[test]
fn diagrams_pikchr_a_line_that_is_too_far_away_gives_a_message() {
    assert_above_the_size_limit(&[
        "line from (1e308, 0) to (1e307, 0)",
        "arrow from (1e308, 0) to (1e307, 0)",
        "spline from (1e308, 0) to (1e307, 0) to (1e308, 0)",
        "line from (1e20, 0) to (1e20 + 1, 0)",
        "arrow from (0, 1e20) to (0, 1e20)",
        "arc from (1e20, 0) to (1e20 + 1, 0)",
        "scale = 1e308; line from (1, 1) right 1",
        "scale = 1e308; arrow from (1, 1) to (2, 1)",
        "scale = 1e308; arc from (1, 1) to (2, 2)",
    ]);
    let nearby = "box; line from (50, 50) to (50, 50)";
    assert_eq!(svg(nearby), svg("box"));
}

#[test]
fn diagrams_pikchr_an_arc_that_is_too_large_gives_a_message() {
    assert_above_the_size_limit(&[
        "arc from (-1e308, 0) to (1e308, 0)",
        "arc rad 1e200 from (0, 0) to (1, 0)",
        "arc rad 1e308 from (0, 0) to (1, 0)",
        "arc rad 10000 from (0, 0) to (1, 0)",
    ]);
    let flat = draw("flat arc", "pikchr", "arc rad 5000 from (0, 0) to (1, 0)");
    assert!(
        flat.contains("d=\"M0 0 A640000 640000 0 0 0 128 0\""),
        "{flat}"
    );
}

#[test]
fn diagrams_pikchr_a_scale_that_is_too_large_gives_a_message() {
    assert_above_the_size_limit(&[
        "scale = 1e7; text \"hi\"",
        "scale = 1e20; thickness = 1e-22; arc from (0, 0) to (1e-20, 0)",
    ]);
    let path = |source: &str| {
        let svg = svg(source);
        attribute(tags(&svg, "path")[0], "d").map(str::to_owned)
    };
    assert_eq!(
        path("scale = 1e6; thickness = 1e-8; arc from (0, 0) to (1e-6, 0)"),
        path("arc from (0, 0) to (1, 0)"),
    );
}

#[test]
fn diagrams_pikchr_a_border_that_is_wider_than_a_drawing_gives_a_message() {
    assert_above_the_size_limit(&[
        "scale = 1e6; box wid 1e-6 ht 1e-6",
        "scale = 1e6; box invis fill red wid 1e-6 ht 1e-6",
        "scale = 1e6; line from (0, 0) to (1e-6, 0)",
        "scale = 1e6; arc from (0, 0) to (1e-6, 0)",
        "scale = 1e20; box wid 1e-20 ht 1e-20",
        "scale = 1e300; circle rad 1e-300",
        "scale = 1e300; line from (0, 0) to (1e-300, 0)",
        "scale = 1e300; arc from (0, 0) to (1e-300, 0)",
        "scale = 1e306; thickness = 10; box wid 1e-306 ht 1e-306",
    ]);
    let thick = draw("thick border", "pikchr", "thickness = 10; box");
    assert!(thick.contains("stroke-width=\"1280\""), "{thick}");
    for source in [
        "scale = 1e6; text \"hi\"",
        "scale = 1e6; box invis wid 1e-6 ht 1e-6 \"hi\"",
    ] {
        assert!(draw(source, "pikchr", source).contains(">hi</text>"));
    }
}

#[test]
fn diagrams_pikchr_a_long_gap_leaves_one_dot() {
    let gap = |source: &str| {
        let svg = svg(source);
        let pattern = attribute(tags(&svg, "path")[0], "stroke-dasharray").expect("a pattern");
        let (_, gap) = pattern.split_once(' ').expect("a dot and a gap");
        gap.parse::<f64>().expect("a number")
    };
    assert!(gap("line dotted 1e308") > gap("line dotted 10"));
}

#[test]
fn diagrams_pikchr_an_empty_drawing_has_only_its_margin() {
    for source in ["x = 1", "margin = 1; leftmargin = 1e308"] {
        assert_eq!(attribute(&svg(source), "viewBox"), Some("-16 -16 32 32"));
    }
}

#[test]
fn diagrams_pikchr_a_negative_size_variable_counts_as_zero() {
    let cases = [
        ("box", "boxwid = -2; boxht = -3; box"),
        ("box with a corner", "boxrad = -2; box"),
        ("circle", "circlerad = -2; circle"),
        ("oval", "ovalwid = -2; ovalht = -3; oval"),
        ("dot", "dotrad = -2; dot"),
        ("ellipse", "ellipsewid = -2; ellipseht = -3; ellipse"),
        ("cylinder", "cylwid = -2; cylht = -3; cylinder"),
        ("cylinder rim", "cylrad = -2; cylinder"),
        ("file", "filewid = -2; fileht = -3; filerad = -1; file"),
        ("diamond", "diamondwid = -2; diamondht = -3; diamond"),
    ];
    for (name, source) in cases {
        let drawing = draw(name, "pikchr", &format!("dot; right; {source}; dot"));
        for size in ["width", "height", "rx", "ry"] {
            assert!(
                !drawing.contains(&format!(" {size}=\"-")),
                "{name}: {drawing}"
            );
        }
    }
    for source in [
        "linewid = -2; line; dot",
        "movewid = -2; move; dot",
        "arcrad = -2; arc; dot",
        "boxwid = -2; box; dot",
    ] {
        assert_eq!(svg(source), svg(&source.replace("-2", "0")), "{source}");
    }
}

/// Words and signs that reach different parts of the parser.
const TOKENS: &[&str] = &[
    "\n",
    " ",
    ";",
    ":",
    ",",
    "\"",
    "[",
    "]",
    "(",
    ")",
    "{",
    "}",
    "<",
    ">",
    "%",
    ".",
    "->",
    "<->",
    "= ",
    "-",
    "+",
    "*",
    "/",
    "0",
    "-1",
    "1e9",
    "1e300",
    "-1e308",
    "0.0001",
    "50%",
    "2nd ",
    "last ",
    "1st ",
    "box ",
    "circle ",
    "file ",
    "cylinder ",
    "arc ",
    "spline ",
    "line ",
    "move ",
    "at ",
    "with .n ",
    "from ",
    "to ",
    "then ",
    "until even with ",
    "heading ",
    "close ",
    "chop ",
    "fit ",
    "same ",
    "same as ",
    "behind ",
    "rad ",
    "wid ",
    "ht ",
    "thick ",
    "aligned ",
    "above ",
    "ljust ",
    "big ",
    "define ",
    "$1",
    "scale = ",
    "boxwid = ",
    "circlerad = ",
    "thickness = ",
    "charwid = ",
    "margin = ",
    "down ",
    "left ",
    "vertex of ",
    "A",
    "previous ",
    "&amp;",
    "\\",
];

#[test]
fn diagrams_pikchr_changed_sources_give_a_drawing_or_a_message() {
    let sources: Vec<(&str, &str)> = DRAWINGS
        .iter()
        .map(|drawing| ("pikchr", drawing.source))
        .collect();
    fuzz(&sources, TOKENS, 6000);
}
