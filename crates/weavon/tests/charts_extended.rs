//! Tests of the `x_charts` types and options beyond bar, line, scatter and
//! area (LIM-032), and a byte pin of the four original types.

#![cfg(feature = "format-markdown")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use weavon::charts::{ChartOptions, expand_charts, render_chart_svg};
use weavon::diagrams::DiagramOutput;
use weavon::pipeline::{PipelineOptions, convert_bytes};
use weavon::shared::sha256_hex;
use weavon::{
    CompatMode, Context, Extension, PureHost, Reader, ReaderOptions, Sources, default_extensions,
};

fn render(spec: &str) -> Result<String, String> {
    render_chart_svg(spec, &ChartOptions::default(), &mut Context::pure())
}

/// Renders `spec` and checks that the result is a well-formed SVG document.
fn svg(spec: &str) -> String {
    let svg = render(spec).unwrap_or_else(|error| panic!("{error}\n{spec}"));
    assert_well_formed(&svg);
    svg
}

fn error(spec: &str) -> String {
    render(spec).expect_err(spec)
}

fn assert_well_formed(svg: &str) {
    assert!(
        svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\""),
        "{svg}"
    );
    assert!(svg.contains(" role=\"img\" aria-label=\""), "{svg}");
    assert!(svg.ends_with("</svg>"), "{svg}");
    assert!(
        !svg.contains("\n\n"),
        "a blank line ends a Markdown HTML block"
    );
    assert!(!svg.contains("NaN") && !svg.contains("inf"), "{svg}");
    let mut open = Vec::new();
    for chunk in svg.split('<').skip(1) {
        let end = chunk
            .find('>')
            .unwrap_or_else(|| panic!("unclosed tag in {svg}"));
        let (tag, text) = chunk.split_at(end);
        assert!(!text[1..].contains('>'), "raw > in {svg}");
        assert_eq!(
            tag.matches('"').count() % 2,
            0,
            "unbalanced quotes in <{tag}>"
        );
        if let Some(name) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(name), "{svg}");
        } else if !tag.ends_with('/') {
            open.push(tag.split(' ').next().unwrap());
        }
    }
    assert!(open.is_empty(), "unclosed {open:?} in {svg}");
}

type Element<'a> = Vec<(&'a str, &'a str)>;

/// Returns the attributes of each `<tag>` element, in document order.
fn elements<'a>(svg: &'a str, tag: &str) -> Vec<Element<'a>> {
    svg.split('<')
        .filter_map(|chunk| {
            let rest = chunk.strip_prefix(tag)?.strip_prefix(' ')?;
            Some(attributes(rest.split('>').next()?))
        })
        .collect()
}

fn attributes(head: &str) -> Element<'_> {
    let parts: Vec<&str> = head.split('"').collect();
    parts
        .chunks(2)
        .filter_map(|pair| match pair {
            [key, value] => Some((key.trim().trim_end_matches('='), *value)),
            _ => None,
        })
        .collect()
}

fn attr<'a>(element: &Element<'a>, key: &str) -> &'a str {
    element
        .iter()
        .find(|(k, _)| *k == key)
        .map_or_else(|| panic!("no {key} in {element:?}"), |(_, v)| *v)
}

fn num(element: &Element<'_>, key: &str) -> f64 {
    attr(element, key).parse().unwrap()
}

fn has(element: &Element<'_>, key: &str, value: &str) -> bool {
    element.iter().any(|(k, v)| *k == key && *v == value)
}

/// Returns the attributes and the text of each `<text>` element.
fn texts(svg: &str) -> Vec<(Element<'_>, &str)> {
    svg.split("<text ")
        .skip(1)
        .map(|chunk| {
            let (head, rest) = chunk.split_once('>').unwrap();
            (attributes(head), rest.split("</text>").next().unwrap())
        })
        .collect()
}

fn has_text(svg: &str, text: &str) -> bool {
    texts(svg).iter().any(|(_, t)| *t == text)
}

/// Returns the text of each data label, with its position.
fn data_labels(svg: &str) -> Vec<(f64, f64, &str)> {
    texts(svg)
        .into_iter()
        .filter(|(e, _)| has(e, "font-size", "10.5"))
        .map(|(e, text)| (num(&e, "x"), num(&e, "y"), text))
        .collect()
}

/// Returns the top and the bottom of the plot, from the left axis line.
fn plot_rows(svg: &str) -> (f64, f64) {
    let axis = elements(svg, "line")
        .into_iter()
        .find(|e| has(e, "stroke", "#334155") && attr(e, "x1") == attr(e, "x2"))
        .unwrap();
    (num(&axis, "y1"), num(&axis, "y2"))
}

/// Compares coordinates. The SVG has one decimal, so each of up to four
/// added coordinates can be off by 0.05.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.21
}

const BLUE: &str = "#0072B2";
const ORANGE: &str = "#E69F00";

/// Specs of the four original chart types. Their SVG bytes must not change.
const ORIGINAL: &[&str] = &[
    "type: bar\ntitle: Quarterly Net Income\nx_label: Quarter\ny_label: USD (M)\nlabels: [Q1, Q2, Q3, Q4]\nseries:\n  - name: \"2025\"\n    values: [12, -5, 18, 24]\n  - name: \"2026\"\n    values: [16, 4, -8, 31]\n",
    "{\"type\": \"line\", \"title\": \"Latency\", \"x_label\": \"Build\", \"y_label\": \"ms\", \"labels\": [\"v1\", \"v2\", \"v3\", \"v4\"], \"series\": [{\"name\": \"p50\", \"values\": [12.5, 11.0, 9.8, 8.4]}, {\"name\": \"p99\", \"values\": [48.2, 44.0, 39.5, 31.0]}]}",
    "type: scatter\ntitle: Height vs Weight\nx_label: Height (cm)\ny_label: Weight (kg)\nseries:\n  - name: Group A\n    points: [[160, 58], [170, 68], [180, 77]]\n  - name: Group B\n    points:\n      - { x: 165, y: 63 }\n      - { x: 175, y: 74 }\n",
    "type: area\ntitle: Active Users\nlabels: [Jan, Feb, Mar, Apr]\nseries:\n  - name: Free\n    values: [120, 180, 240, 310]\n  - name: Pro\n    values: [40, 65, 95, 140]\n",
    "type: bar\ntitle: Languages\ndata:\n  Rust: 42\n  Python: 35\n  Go: 21\n",
    "type: line\nx: month\ny: [rev, cost]\ndata:\n  - { month: Jan, rev: 100, cost: 60 }\n  - { month: Feb, rev: 130, cost: 72 }\n",
    "type: bar\ntitle: Quarterly revenue and cost\nx_label: Quarter\ny_label: USD (millions)\ndata:\n  - quarter: Q1\n    revenue: 12\n    cost: 8\n  - quarter: Q2\n    revenue: 19\n    cost: 11\n  - quarter: Q3\n    revenue: 15\n    cost: 9\n",
    "type: line\ntitle: Monthly active users\nlabels: [Jan, Feb, Mar, Apr]\nseries:\n  - name: Web\n    color: \"#2563eb\"\n    values: [120, 145, 168, 192]\n  - name: Mobile\n    color: \"#16a34a\"\n    values: [80, 110, 140, 175]\n",
    "type: bar\ntitle: \"<script>alert(1)</script> {expr}\"\nlabels: [\"A & B\", \"<img src=x>\"]\nseries:\n  - name: \"S1\"\n    color: \"#ff0000\\\" onload=\\\"alert(1)\"\n    values: [10, 20]\n",
    "type: line\nx: [1, 2, 3, 4, 5]\ny: [0.0001, 0.0003, 0.0002, 0.0005, 0.0004]\nlegend: true\ngrid: false\n",
    "type: area\nwidth: 900\nheight: 300\nseries:\n  - name: Big\n    values: [1200000000, 2500000000, 1800000000]\n  - name: Small\n    values: [-300000000, 100000000, 400000000]\n",
    "type: scatter\nx: [-5, 0, 5, 10]\ny: [3, -2, 8, 1]\nname: Solo\ncolor: red\n",
    "type: bar\ndata: [[\"a\", 1], [\"b\", 2], [\"c\", -3]]\nlegend: false\n",
    "type: line\nseries:\n  - name: Long\n    values: [1, 3, 2, 5, 4, 6, 5, 7, 6, 8, 7, 9, 8, 10, 9, 11, 10, 12, 11, 13, 12, 14, 13, 15, 14, 16, 15, 17, 16, 18, 17, 19, 18, 20, 19, 21, 20, 22, 21, 23, 22, 24, 23, 25, 24, 26, 25, 27, 26, 28, 27, 29, 28, 30, 29, 31, 30, 32, 31, 33, 32, 34, 33, 35, 34, 36]\n",
    "type: bar\nlabels: [Jan, Feb, Mar]\nseries:\n  A: [1, 2, 3]\n  B: [4, 5, 6]\n  C: [7, 8, 9]\n",
];

/// The SHA-256 of each [`ORIGINAL`] SVG, recorded before the new types.
const ORIGINAL_SHA256: &[&str] = &[
    "7a93bb788516d8dc3859e675ba8750a1403dd625bb7a02aca94150b63b78e4cf",
    "49071b5292ae94782487cd3928bacd1c0acc3a5333e6789c2ee45bad584dd6ee",
    "df45a7df8a2b8c4137086f5042435a59e4da0388648be127158ef00f9e36d947",
    "51dff7877fdc734c32d0b853470079f4a628b69d5c34950e72e2367685784748",
    "86ac2bca4632119b8165771ae825ff056b09a457fa4c1ac5e7b4198265ac83b3",
    "9d0b2983827bf1f62d22576e4cb713ec90783fa4fb7530744f82031a6923dae9",
    "953facd0165493e37c387dc28e7c3f21780e023b680e57087c69bb0668b1eb41",
    "3951c4b1e04c919d35815ffea1e12ddf92dbc90a88ecc8924fc72e8655e927ec",
    "3a8071c14584f603afb31a69dfde8d1c1047d2862901e219fef9672841bd8679",
    "9112aac2085e20c36fc6c8291d5b9a8b15679903dc0ada92db750cee6b27eda8",
    "cff44ef20ad3c709f99ed64afa579bd80bb38504bd1d96c0ad0938fc2811401b",
    "b27ac5b82aad744e323af8d32e016642a9b92078d678a4213eee5bb99817b95d",
    "61da5656f8210645e1060287921ca8612bd01ef941f6d49251580d90d790d7f8",
    "9460773ad0ecbcf39d114628500f3af8e90e3c8be9a7e4ac78d4655faba6d04d",
    "c843793b6ef36228e07736b5b319b9c28f262c04e88c2116b9e23e0f92ad19de",
];

#[test]
fn original_chart_types_keep_their_bytes() {
    let actual: Vec<String> = ORIGINAL
        .iter()
        .map(|spec| sha256_hex(render(spec).unwrap().as_bytes()))
        .collect();
    assert_eq!(actual, ORIGINAL_SHA256, "{actual:#?}");
}

fn rects_with_fill<'a>(svg: &'a str, fill: &str) -> Vec<Element<'a>> {
    elements(svg, "rect")
        .into_iter()
        .filter(|e| has(e, "fill", fill) && !has(e, "width", "12"))
        .collect()
}

fn aria(svg: &str) -> &str {
    svg.split("aria-label=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
}

fn path_numbers(d: &str) -> Vec<f64> {
    d.split(|c: char| c.is_ascii_alphabetic() || c == ' ')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect()
}

const STACKED: &str = "labels: [Q1, Q2]\nseries:\n  A: [2, 3]\n  B: [4, -1]\n";

#[test]
fn stacked_bars_put_each_series_on_the_one_below() {
    for head in [
        "type: stacked-bar\n",
        "type: stacked_bar\n",
        "type: bar\nstacked: true\n",
    ] {
        let svg = svg(&format!("{head}{STACKED}"));
        assert_eq!(aria(&svg), "Stacked bar chart");
        let a = rects_with_fill(&svg, BLUE);
        let b = rects_with_fill(&svg, ORANGE);
        assert_eq!((a.len(), b.len()), (2, 2), "{svg}");
        // Q1: B (4) sits on top of A (2) and is twice as tall.
        assert!(close(
            num(&b[0], "y") + num(&b[0], "height"),
            num(&a[0], "y")
        ));
        assert!(close(num(&b[0], "height"), 2.0 * num(&a[0], "height")));
        assert!(close(num(&a[0], "x"), num(&b[0], "x")));
        // Q2: B (-1) hangs below the zero line where A (3) starts.
        assert!(close(
            num(&a[1], "y") + num(&a[1], "height"),
            num(&b[1], "y")
        ));
        assert!(close(num(&a[1], "height"), 3.0 * num(&b[1], "height")));
    }
    let grouped = svg(&format!("type: bar\n{STACKED}"));
    let (a, b) = (
        rects_with_fill(&grouped, BLUE),
        rects_with_fill(&grouped, ORANGE),
    );
    assert!(
        num(&a[0], "x") < num(&b[0], "x"),
        "a grouped bar chart puts bars side by side"
    );
    assert_eq!(aria(&grouped), "Bar chart");
}

#[test]
fn pie_slices_go_clockwise_from_the_top() {
    let svg = svg("type: pie\ndata:\n  Rust: 50\n  Go: 25\n  Zig: 25\n");
    assert_eq!(aria(&svg), "Pie chart");
    let paths = elements(&svg, "path");
    assert_eq!(paths.len(), 3, "{svg}");
    for (path, color) in paths.iter().zip([BLUE, ORANGE, "#009E73"]) {
        assert!(has(path, "fill", color), "{path:?}");
    }
    for name in ["Rust", "Go", "Zig"] {
        assert!(has_text(&svg, name), "{name} in the legend");
    }
    // M cx cy L x0 y0 A r r 0 large sweep x1 y1
    let n = path_numbers(attr(&paths[0], "d"));
    let (cx, cy, r) = (n[0], n[1], n[4]);
    assert!(
        close(n[2], cx) && close(n[3], cy - r),
        "the first slice starts at the top"
    );
    assert!(
        close(n[n.len() - 2], cx) && close(n[n.len() - 1], cy + r),
        "half of the pie ends at the bottom"
    );
    assert_eq!(&n[6..9], [0.0, 0.0, 1.0], "a half slice is not a large arc");
    let second = path_numbers(attr(&paths[1], "d"));
    assert!(
        close(second[9], cx - r) && close(second[10], cy),
        "a quarter ends at the left"
    );
}

#[test]
fn donut_slices_leave_a_hole_and_one_slice_is_a_full_ring() {
    let ring = svg("type: donut\ndata_labels: true\ndata: {Only: 7}\n");
    assert_eq!(aria(&ring), "Donut chart");
    let paths = elements(&ring, "path");
    assert_eq!(paths.len(), 1);
    assert_eq!(
        attr(&paths[0], "d").matches('M').count(),
        2,
        "outer and inner circle"
    );
    assert!(has(&paths[0], "fill-rule", "evenodd"));
    assert_eq!(data_labels(&ring).len(), 1);

    let full = svg("type: pie\ndata_labels: true\ndata: {Only: 7}\n");
    let paths = elements(&full, "path");
    assert_eq!(attr(&paths[0], "d").matches('M').count(), 1);
    let labels = data_labels(&full);
    assert_eq!(labels[0].2, "7");

    let holed = svg("type: pie\ninner_radius: 0.3\ndata: [1, 3]\n");
    let d = attr(&elements(&holed, "path")[0], "d").to_owned();
    assert_eq!(d.matches(" A").count(), 2, "{d}");
    let n = path_numbers(&d);
    assert!(
        close(n[11], n[2] * 0.3),
        "the hole has 0.3 of the radius: {d}"
    );
}

/// Returns the points of an SVG path of `M`, `L`, `A` and `Z` commands. Each
/// arc becomes 64 chords, with the center from SVG 1.1 appendix F.6.5.
fn flatten(d: &str) -> Vec<(f64, f64)> {
    let mut points: Vec<(f64, f64)> = Vec::new();
    let starts: Vec<usize> = d
        .char_indices()
        .filter(|(_, c)| c.is_ascii_uppercase())
        .map(|(i, _)| i)
        .collect();
    for (i, &start) in starts.iter().enumerate() {
        let command = &d[start..starts.get(i + 1).copied().unwrap_or(d.len())];
        let n = path_numbers(command);
        match command.as_bytes()[0] {
            b'M' | b'L' => points.push((n[0], n[1])),
            b'A' => {
                let (x1, y1) = *points.last().unwrap();
                let (r, large, sweep, x2, y2) = (n[0], n[3], n[4], n[5], n[6]);
                assert!((x1, y1) != (x2, y2), "a renderer omits this arc: {d}");
                let (dx, dy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
                let half_chord = dx.hypot(dy);
                let r = r.max(half_chord);
                let side = if large == sweep { -1.0 } else { 1.0 };
                let k = side * ((r * r / (half_chord * half_chord)) - 1.0).max(0.0).sqrt();
                let (cx, cy) = ((x1 + x2) / 2.0 + k * dy, (y1 + y2) / 2.0 - k * dx);
                let from = (y1 - cy).atan2(x1 - cx);
                let turn = (y2 - cy).atan2(x2 - cx) - from;
                let tau = std::f64::consts::TAU;
                let turn = if sweep == 1.0 {
                    turn.rem_euclid(tau)
                } else {
                    turn.rem_euclid(tau) - tau
                };
                points.extend((1..=64).map(|i| {
                    let angle = from + turn * f64::from(i) / 64.0;
                    (cx + r * angle.cos(), cy + r * angle.sin())
                }));
            }
            _ => {}
        }
    }
    points
}

fn area(points: &[(f64, f64)]) -> f64 {
    let next = points.iter().cycle().skip(1);
    let sum: f64 = points
        .iter()
        .zip(next)
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum();
    sum.abs() / 2.0
}

#[test]
fn a_dominant_slice_keeps_its_area_and_its_hole() {
    for (head, center, radius, hole) in [
        ("type: pie\n", (320.0, 206.0), 158.0, 0.0),
        ("type: donut\n", (320.0, 206.0), 158.0, 0.55),
        (
            "type: donut\ninner_radius: 0.1\nwidth: 240\nheight: 180\n",
            (120.0, 106.0),
            58.0,
            0.1,
        ),
    ] {
        for data in [
            vec![20_000.0, 1.0],
            vec![1.0, 20_000.0, 1.0],
            vec![12_000.0, 1.0],
            vec![100_000.0, 1.0],
            vec![1_000.0, 1.0],
            vec![99.0, 1.0],
            vec![1.0, 98.0, 1.0],
            vec![2.0, 1.0],
            vec![3.0, 10.0, 7.0],
        ] {
            let spec = format!("{head}data: {data:?}\n");
            let svg = svg(&spec);
            let paths = elements(&svg, "path");
            assert_eq!(paths.len(), data.len());
            let total: f64 = data.iter().sum();
            let full = std::f64::consts::PI * radius * radius;
            for (path, value) in paths.iter().zip(&data) {
                let points = flatten(attr(path, "d"));
                let expected = value / total * full * (1.0 - hole * hole);
                assert!(
                    (area(&points) - expected).abs() < 0.005 * full,
                    "area {} is not {expected}: {spec}{path:?}",
                    area(&points)
                );
                for (x, y) in points {
                    let from_center = (x - center.0).hypot(y - center.1);
                    assert!(
                        from_center < radius + 0.3 && from_center > radius * hole - 0.3,
                        "({x}, {y}) is off the ring: {spec}{path:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_pie_with_a_long_legend_stays_inside_the_chart() {
    let long: Vec<String> = (0..32)
        .map(|i| format!("Long_Category_Name_With_Details_Number_{i:02}: 1"))
        .collect();
    let long = long.join(", ");
    for head in [
        "type: pie\ntitle: 32 Long Labels\n",
        "type: donut\nwidth: 240\nheight: 180\n",
    ] {
        let svg = svg(&format!("{head}data: {{{long}}}\n"));
        let (width, height) = canvas(&svg);
        let legend_end = texts(&svg)
            .iter()
            .map(|(e, _)| num(e, "y"))
            .fold(0.0, f64::max);
        let paths = elements(&svg, "path");
        assert_eq!(paths.len(), 32);
        for (x, y) in paths.iter().flat_map(|p| flatten(attr(p, "d"))) {
            assert!(x > 0.0 && x < width, "x {x} outside 0..{width}");
            assert!(
                y > legend_end && y <= height - 16.0 + 0.1,
                "y {y} outside {legend_end}..{height}"
            );
        }
        let backdrop = &elements(&svg, "rect")[0];
        assert_eq!(num(backdrop, "height"), height);
    }

    let eight = "data: {A: 1, B: 1, C: 1, D: 1, E: 1, F: 1, G: 1, H: 1}\n";
    for (size, expected) in [
        ("", (640.0, 380.0)),
        ("width: 240\nheight: 180\n", (240.0, 180.0)),
    ] {
        let svg = svg(&format!("type: pie\ntitle: Short\n{size}{eight}"));
        assert_eq!(canvas(&svg), expected, "a short legend keeps the size");
    }
}

fn canvas(svg: &str) -> (f64, f64) {
    let view_box = svg.split("viewBox=\"0 0 ").nth(1).unwrap();
    let (width, height) = view_box.split('"').next().unwrap().split_once(' ').unwrap();
    (width.parse().unwrap(), height.parse().unwrap())
}

#[test]
fn pie_charts_reject_bad_values() {
    assert!(error("type: pie\ndata: {A: 3, B: -3}\n").contains("negative value -3"));
    assert!(error("type: pie\ndata: {A: 0, B: 0}\n").contains("add up to zero"));
    assert!(error("type: pie\nseries:\n  A: [1]\n  B: [2]\n").contains("one series"));
    let many: Vec<String> = (0..33).map(|i| format!("S{i}: 1")).collect();
    let spec = format!("type: pie\ndata: {{{}}}\n", many.join(", "));
    assert!(error(&spec).contains("more than 32 slices"));
    assert!(error("type: pie\ndata: []\n").contains("empty"));
    let zero = svg("type: pie\ndata: {A: 0, B: 2}\n");
    assert_eq!(
        elements(&zero, "path").len(),
        1,
        "a zero slice is not drawn"
    );
}

#[test]
fn histogram_counts_values_into_equal_bins() {
    let spec = "type: histogram\ndata_labels: true\ndata: [0, 1, 2, 3, 4, 6, 7, 8]\n";
    // Eight values give four bins without `bins` (Sturges), as `bins: 4` does.
    for spec in [spec.to_owned(), format!("{spec}bins: 4\n")] {
        let svg = svg(&spec);
        assert_eq!(aria(&svg), "Histogram");
        let bars = rects_with_fill(&svg, BLUE);
        assert_eq!(bars.len(), 4, "{svg}");
        let heights: Vec<f64> = bars.iter().map(|b| num(b, "height")).collect();
        assert!(close(heights[0], heights[1]) && close(heights[0], heights[2] * 2.0));
        assert!(close(heights[3], heights[2] * 3.0), "{heights:?}");
        for pair in bars.windows(2) {
            let end = num(&pair[0], "x") + num(&pair[0], "width");
            assert!(close(end, num(&pair[1], "x")), "bins touch");
        }
        let counts: Vec<&str> = data_labels(&svg).into_iter().map(|l| l.2).collect();
        assert_eq!(counts, ["2", "2", "1", "3"]);
    }
    let same = svg("type: histogram\ndata: [5, 5, 5]\nbins: 3\n");
    assert_eq!(
        rects_with_fill(&same, BLUE).len(),
        1,
        "equal values fill one bin"
    );
    let column = svg("type: histogram\ndata: [{ms: 1}, {ms: 2}, {ms: 9}]\nbins: 2\n");
    assert_eq!(
        rects_with_fill(&column, BLUE).len(),
        2,
        "one column is enough"
    );
    let two = svg("type: histogram\nseries:\n  A: [1, 2, 3]\n  B: [2, 3, 4]\n");
    assert_eq!(rects_with_fill(&two, ORANGE).len(), 3, "{two}");
}

#[test]
fn histogram_rejects_bad_bins_and_ranges() {
    for bins in ["0", "2.5", "-1", "2049", "many"] {
        let message = error(&format!("type: histogram\nbins: {bins}\ndata: [1, 2]\n"));
        assert!(
            message.contains("`bins` must be a whole number from 1 to 2048"),
            "{message}"
        );
    }
    let message = error("type: histogram\ndata: [-1e308, 1e308]\n");
    assert!(message.contains("finite numeric bounds"), "{message}");
    let rows: Vec<String> = (0..2049).map(|i| i.to_string()).collect();
    let message = error(&format!("type: histogram\ndata: [{}]\n", rows.join(", ")));
    assert!(message.contains("more than 2048"), "{message}");
}

#[test]
fn box_plots_draw_quartiles_whiskers_and_medians() {
    let chart = svg(
        "type: box\ndata_labels: true\nseries:\n  Control: [9, 2, 1, 3, 2]\n  Treatment: [2, 4, 6, 8, 10, 12]\n",
    );
    assert_eq!(aria(&chart), "Box plot");
    assert!(has_text(&chart, "Control") && has_text(&chart, "Treatment"));
    assert!(rects_with_fill(&chart, BLUE).len() == 1 && rects_with_fill(&chart, ORANGE).len() == 1);
    assert!(
        !elements(&chart, "rect")
            .iter()
            .any(|e| has(e, "width", "12")),
        "no legend by default"
    );
    let boxes: Vec<_> = elements(&chart, "rect")
        .into_iter()
        .filter(|e| has(e, "fill-opacity", "0.25"))
        .collect();
    let medians: Vec<_> = elements(&chart, "line")
        .into_iter()
        .filter(|e| has(e, "stroke-width", "2.4"))
        .collect();
    // Control: Q1 = median = 2, Q3 = 3, so the median is the bottom of the box.
    let bottom = num(&boxes[0], "y") + num(&boxes[0], "height");
    assert!(close(num(&medians[0], "y1"), bottom));
    // Treatment: Q1 = 4.5, median = 7, Q3 = 9.5, so the median is in the middle.
    let middle = num(&boxes[1], "y") + num(&boxes[1], "height") / 2.0;
    assert!(close(num(&medians[1], "y1"), middle));
    let labels: Vec<&str> = data_labels(&chart).into_iter().map(|l| l.2).collect();
    assert_eq!(labels, ["2", "7"]);
    // The whiskers of Control reach 1 and 9.
    let whiskers: Vec<_> = elements(&chart, "line")
        .into_iter()
        .filter(|e| has(e, "stroke", BLUE) && has(e, "stroke-width", "1.4"))
        .collect();
    assert_eq!(whiskers.len(), 4);

    let partial =
        svg("type: box\nseries:\n  - name: A\n    values: [1, 2]\n  - name: B\n    values: []\n");
    assert_eq!(rects_with_fill(&partial, BLUE).len(), 1);
    assert!(
        has_text(&partial, "B"),
        "an empty series keeps its category"
    );
}

#[test]
fn right_axis_series_get_their_own_scale() {
    let chart = svg(
        "type: line\nlabels: [Jan, Feb, Mar]\ny_label: Users\ny2_label: Revenue (USD)\nseries:\n  - name: Users\n    values: [10, 20, 30]\n  - name: Revenue\n    axis: right\n    values: [1000, 3000, 2000]\n",
    );
    assert!(
        has_text(&chart, "Revenue (right)"),
        "the legend names the axis"
    );
    let right_ticks: Vec<&str> = texts(&chart)
        .into_iter()
        .filter(|(e, _)| has(e, "text-anchor", "start") && has(e, "font-size", "11.5"))
        .map(|(_, t)| t)
        .collect();
    assert!(right_ticks.contains(&"3000"), "{right_ticks:?}");
    assert!(
        chart.contains(" transform=\"rotate(90 "),
        "the right axis title"
    );
    assert!(chart.contains(">Revenue (USD)</text>"));
    let users: Vec<f64> = elements(&chart, "circle")
        .iter()
        .filter(|e| has(e, "fill", BLUE) && has(e, "r", "3.5"))
        .map(|e| num(e, "cy"))
        .collect();
    let spread = users.iter().copied().fold(f64::MIN, f64::max)
        - users.iter().copied().fold(f64::MAX, f64::min);
    assert!(
        spread > 150.0,
        "the left axis keeps its own scale: {users:?}"
    );

    let rows = svg(
        "type: bar\ny2: [cost]\nx: q\ndata:\n  - { q: Q1, rev: 10, cost: 1000 }\n  - { q: Q2, rev: 12, cost: 1500 }\n",
    );
    assert!(has_text(&rows, "cost (right)") && has_text(&rows, "rev"));
    let all_right = svg("type: line\nseries:\n  - name: R\n    axis: y2\n    values: [1, 2]\n");
    assert!(!all_right.contains("(right)") && !all_right.contains("rotate(90 "));

    let picked = svg(
        "type: line\nx: q\ny: rev\ny2: cost\ndata:\n  - { q: Q1, rev: 10, tax: 5, cost: 1000 }\n  - { q: Q2, rev: 12, tax: 6, cost: 1500 }\n",
    );
    assert!(has_text(&picked, "rev") && has_text(&picked, "cost (right)"));
    assert!(
        !has_text(&picked, "tax"),
        "`y` and `y2` select the columns together"
    );

    for kind in ["stacked-bar", "histogram", "box", "pie"] {
        let message = error(&format!(
            "type: {kind}\nseries:\n  - name: B\n    axis: right\n    values: [2]\n"
        ));
        assert!(
            message.contains("cannot use the right axis"),
            "{kind}: {message}"
        );
    }
    let message = error("type: line\ny2: cots\nseries:\n  cost: [1, 2]\n");
    assert!(message.contains("unknown series 'cots'"), "{message}");
    let message = error("type: line\nseries:\n  - name: A\n    axis: top\n    values: [1]\n");
    assert!(message.contains("unknown axis 'top'"), "{message}");
}

#[test]
fn an_axis_title_follows_series_that_are_all_on_the_right_axis() {
    let series = "series:\n  - name: R\n    axis: right\n    values: [10, 20, 30]\n";
    let left_title = |spec: &str| {
        let svg = svg(spec);
        assert!(!svg.contains("rotate(90 "), "{svg}");
        texts(&svg)
            .into_iter()
            .find(|(e, _)| attr(e, "x") == "16")
            .map(|(e, text)| {
                assert!(attr(&e, "transform").starts_with("rotate(-90 "));
                text.to_owned()
            })
    };
    let only_y2 = left_title(&format!("type: line\ny2_label: Revenue\n{series}"));
    assert_eq!(only_y2.as_deref(), Some("Revenue"));
    let both = left_title(&format!(
        "type: line\ny_label: USD\ny2_label: Revenue\n{series}"
    ));
    assert_eq!(both.as_deref(), Some("USD"));
    assert_eq!(left_title(&format!("type: line\n{series}")), None);
}

#[test]
fn data_labels_in_a_bar_read_on_named_and_hex_colors() {
    let ink = |color: &str| {
        let svg = svg(&format!(
            "type: stacked-bar\ndata_labels: true\nseries:\n  - name: A\n    color: \"{color}\"\n    values: [50]\n"
        ));
        texts(&svg)
            .into_iter()
            .find(|(e, _)| has(e, "font-size", "10.5"))
            .map(|(e, _)| attr(&e, "fill").to_owned())
            .unwrap()
    };
    for dark in [
        "black",
        "Navy",
        "darkblue",
        "darkgreen",
        "darkred",
        "indigo",
        "midnightblue",
        "maroon",
        "purple",
        "darkslategray",
        "darkslategrey",
        "teal",
        "brown",
        "crimson",
        "blue",
        "green",
        "red",
        "rebeccapurple",
        "#000",
        "#000080",
    ] {
        assert_eq!(ink(dark), "#ffffff", "{dark}");
    }
    for light in [
        "white",
        "gold",
        "yellow",
        "orange",
        "pink",
        "lightblue",
        "silver",
        "#fff",
        "#E69F00",
    ] {
        assert_eq!(ink(light), "#1e293b", "{light}");
    }
}

#[test]
fn the_chart_name_has_the_label_limit() {
    for data in [
        "data: [1, 2, 3]\n",
        "data: {A: 1, B: 2}\n",
        "x: [1, 2]\ny: [3, 4]\n",
    ] {
        let spec = |length| format!("type: box\nname: {}\n{data}", "X".repeat(length));
        assert!(has_text(&svg(&spec(256)), &"X".repeat(256)), "{data}");
        let message = error(&spec(257));
        assert!(message.contains("exceeds 256 characters"), "{message}");
    }
}

#[test]
fn data_labels_show_values_inside_the_plot() {
    for flag in ["data_labels: true", "data-labels: true", "labels: true"] {
        let svg = svg(&format!(
            "type: bar\n{flag}\ndata: {{A: 12.5, B: -4, C: 30}}\n"
        ));
        let (top, bottom) = plot_rows(&svg);
        let labels = data_labels(&svg);
        let values: Vec<&str> = labels.iter().map(|l| l.2).collect();
        assert_eq!(values, ["12.5", "-4", "30"], "{flag}");
        for &(_, y, _) in &labels {
            assert!(y > top && y < bottom, "{y} outside {top}..{bottom}");
        }
    }
    let categories = svg("type: bar\nlabels: [x, y]\ndata: [1, 2]\n");
    assert!(data_labels(&categories).is_empty() && has_text(&categories, "x"));

    for kind in ["line", "area", "scatter"] {
        let svg = svg(&format!(
            "type: {kind}\ndata_labels: true\nx: [1, 2, 3]\ny: [0.5, 1000000, 0.0001]\n"
        ));
        let values: Vec<&str> = data_labels(&svg).into_iter().map(|l| l.2).collect();
        assert_eq!(values, ["0.5", "1000000", "1e-4"], "{kind}");
        let (top, _) = plot_rows(&svg);
        assert!(data_labels(&svg).iter().all(|l| l.1 > top), "{kind}");
    }
    let small = svg("type: bar\ndata_labels: true\ndata: [0.0015, 0.126, 1.005]\n");
    let values: Vec<&str> = data_labels(&small).into_iter().map(|l| l.2).collect();
    assert_eq!(values[..2], ["0.0015", "0.126"], "small values keep digits");
    let dense: Vec<String> = (0..60).map(|i| (1000 + i % 2).to_string()).collect();
    let dense = svg(&format!(
        "type: line\ndata_labels: true\ndata: [{}]\n",
        dense.join(", ")
    ));
    let labels = data_labels(&dense);
    assert!(labels.len() >= 10, "{}", labels.len());
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[..i] {
            // A label of four digits is a little wider than this distance.
            assert!(
                (a.0 - b.0).abs() > 23.0 || (a.1 - b.1).abs() >= 10.5,
                "{a:?} covers {b:?}"
            );
        }
    }
    let long: Vec<String> = (0..61).map(|i| i.to_string()).collect();
    let crowded = svg(&format!(
        "type: line\ndata_labels: true\ndata: [{}]\n",
        long.join(", ")
    ));
    assert!(data_labels(&crowded).is_empty(), "61 points get no labels");
    let narrow: Vec<String> = (0..400).map(|i| (i * 1000).to_string()).collect();
    let narrow = svg(&format!(
        "type: bar\ndata_labels: true\ndata: [{}]\n",
        narrow.join(", ")
    ));
    assert!(
        data_labels(&narrow).is_empty(),
        "labels wider than their bars are left out"
    );
    assert!(data_labels(&svg("type: bar\ndata: [1, 2]\n")).is_empty());
}

#[test]
fn bad_data_gives_a_message_and_no_chart() {
    for (spec, message) in [
        (
            "type: histogram\ndata: [1, .nan, 3]\n",
            "non-numeric value at index 1",
        ),
        (
            "{\"type\": \"box\", \"data\": [1, 1e999]}",
            "non-numeric value at index 1",
        ),
        ("type: box\ndata: []\n", "empty"),
        ("type: donut\n", "no `series`, `data`, or `source`"),
        (
            "type: radar\ndata: [1]\n",
            "expected bar, stacked-bar, line, scatter, area, pie, donut, histogram, or box",
        ),
    ] {
        let error = error(spec);
        assert!(error.contains(message), "{spec}: {error}");
    }
    let series: Vec<String> = (0..33).map(|i| format!("  S{i}: [1]")).collect();
    let error = error(&format!("type: box\nseries:\n{}\n", series.join("\n")));
    assert!(error.contains("more than 32 series"), "{error}");
}

const REPORT: &str = "# Report

```chart
type: stacked-bar
data_labels: true
labels: [Q1, Q2]
series:
  A: [2, 3]
  B: [4, 1]
```

```chart
type: pie
data_labels: true
data: {Rust: 5, Go: 3}
```

```chart
type: donut
data: {Rust: 5, Go: 3}
```

```chart
type: histogram
data: [1, 2, 2, 3, 3, 3, 4]
```

```chart
type: box
series:
  A: [1, 2, 3, 4]
  B: [2, 3, 5, 8]
```

```chart
type: line
y2_label: Revenue
series:
  - name: Users
    values: [1, 2, 3]
  - name: Revenue
    axis: right
    values: [100, 300, 200]
```
";

#[test]
fn new_chart_types_reach_html_and_the_pdf_media_bag() {
    let mut options = PipelineOptions::new(CompatMode::Native, "html");
    options.from = Some("markdown".into());
    let mut extensions = default_extensions("markdown");
    extensions.enable(Extension::XCharts);
    options.reader_options.extensions = extensions;
    let mut context = Context::new(Box::new(PureHost::sandboxed()));
    let result = convert_bytes(REPORT.as_bytes(), None, &options, &mut context).unwrap();
    let html = String::from_utf8(result.output.into_bytes()).unwrap();
    assert!(
        context.diagnostics().is_empty(),
        "{:?}",
        context.diagnostics()
    );
    let svgs: Vec<&str> = html
        .split("<svg ")
        .skip(1)
        .map(|rest| rest.split("</svg>").next().unwrap())
        .collect();
    assert_eq!(svgs.len(), 6, "{html}");
    for label in [
        "Stacked bar chart",
        "Pie chart",
        "Donut chart",
        "Histogram",
        "Box plot",
        "Line chart",
    ] {
        assert!(html.contains(&format!("aria-label=\"{label}\"")), "{label}");
    }
    for svg in svgs {
        assert_well_formed(&format!("<svg {svg}</svg>"));
    }

    let Some(Reader::Text(reader)) = weavon::formats::reader("markdown") else {
        panic!("no markdown reader");
    };
    let mut reader_options = ReaderOptions::default();
    reader_options.extensions = default_extensions("markdown");
    let mut context = Context::pure();
    let mut doc = reader
        .read(&Sources::from_text(REPORT), &reader_options, &mut context)
        .unwrap();
    let pdf = ChartOptions {
        output: DiagramOutput::for_writer("pdf").unwrap(),
        ..ChartOptions::default()
    };
    let stats = expand_charts(&mut doc, &pdf, &mut context).unwrap();
    assert_eq!((stats.rendered, stats.unsupported), (6, 0));
    assert_eq!(context.media.len(), 6);
    for (path, item) in context.media.iter() {
        assert!(
            path.starts_with("media/chart-") && path.ends_with(".svg"),
            "{path}"
        );
        assert_eq!(item.mime_type, "image/svg+xml");
        assert_well_formed(std::str::from_utf8(&item.contents).unwrap());
    }
}
