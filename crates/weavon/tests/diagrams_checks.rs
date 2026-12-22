//! The checks that the diagram tests share: a small XML reader, the places
//! of the texts, and a deterministic source mutator.

#![allow(
    clippy::expect_used,
    clippy::panic,
    dead_code,
    reason = "a test fails through a panic, and each test program uses a part of the checks"
)]

use weavon::Context;
use weavon::ast::{Attr, Block, Pandoc};
use weavon::diagrams::{DiagramOptions, expand_diagrams, render_diagram_svg};

/// One text of a drawing with its estimated box.
#[derive(Debug, Clone)]
pub(crate) struct Text {
    pub(crate) content: String,
    pub(crate) left: f64,
    pub(crate) right: f64,
    pub(crate) top: f64,
    pub(crate) bottom: f64,
}

impl Text {
    pub(crate) fn overlaps(&self, other: &Text) -> bool {
        self.left < other.right - 1.0
            && other.left < self.right - 1.0
            && self.top < other.bottom - 2.0
            && other.top < self.bottom - 2.0
    }
}

pub(crate) fn document(kind: &str, source: &str) -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks: vec![Block::code_block(
            Attr {
                id: Default::default(),
                classes: vec![kind.into()],
                attributes: Vec::new(),
            },
            source.into(),
        )],
    }
}

/// Draws a code block through the document step, and checks that the step
/// gives no diagnostic and a correct drawing.
pub(crate) fn draw(name: &str, kind: &str, source: &str) -> String {
    let mut doc = document(kind, source);
    let mut context = Context::pure();
    let stats = expand_diagrams(&mut doc, &DiagramOptions::default(), &mut context)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(context.diagnostics(), [], "{name}");
    assert_eq!(
        (stats.rendered, stats.unsupported),
        (1, 0),
        "{name}: {stats:?}"
    );
    let svg = render_diagram_svg(kind, source, &DiagramOptions::default())
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    check_svg(name, &svg);
    if let Ok(folder) = std::env::var("WEAVON_DIAGRAM_OUT") {
        std::fs::write(format!("{folder}/{}.svg", name.replace('/', "-")), &svg)
            .expect("write the SVG");
    }
    svg
}

pub(crate) fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[start..].split('"').next()
}

/// A number attribute of a tag.
pub(crate) fn number(tag: &str, name: &str) -> Option<f64> {
    attribute(tag, name)?.parse().ok()
}

/// Checks that the elements nest, that each number is finite, and that each
/// text and each shape is inside the `viewBox`.
pub(crate) fn check_svg(name: &str, svg: &str) {
    assert!(svg.starts_with("<svg xmlns="), "{name}: {svg}");
    assert!(svg.ends_with("</svg>"), "{name}: {svg}");
    assert!(!svg.contains("NaN") && !svg.contains("inf\""), "{name}");
    assert!(
        !svg.contains("\n\n"),
        "{name}: a blank line ends an HTML block"
    );
    let mut open: Vec<&str> = Vec::new();
    for part in svg.split('<').skip(1) {
        let (tag, _) = part.split_once('>').expect("a tag has an end");
        if let Some(close) = tag.strip_prefix('/') {
            assert_eq!(open.pop(), Some(close), "{name}: {svg}");
        } else if !tag.ends_with('/') {
            open.push(tag.split(' ').next().unwrap_or_default());
        }
    }
    assert!(open.is_empty(), "{name}: {open:?}");

    let view: Vec<f64> = attribute(svg, "viewBox")
        .expect("a view box")
        .split(' ')
        .map(|value| value.parse().expect("a number"))
        .collect();
    let (left, top) = (view[0], view[1]);
    let (right, bottom) = (left + view[2], top + view[3]);
    for text in texts(svg) {
        assert!(
            text.left >= left && text.right <= right && text.top >= top && text.bottom <= bottom,
            "{name}: {text:?} is outside {view:?}"
        );
    }
    let body = svg.split_once("</defs>").map_or(svg, |(_, body)| body);
    for tag in body.split('<') {
        for attribute_name in ["d", "stroke-width"] {
            let largest = attribute(tag, attribute_name)
                .unwrap_or_default()
                .split(|sign: char| !sign.is_ascii_digit() && sign != '.')
                .filter_map(|number| number.parse().ok())
                .fold(0.0, f64::max);
            assert!(largest <= 1_000_000.0, "{name}: {tag}");
        }
        let value = |name| number(tag, name).unwrap_or(0.0);
        let round = |rx, ry| [value("cx") - rx, value("cy") - ry, 2.0 * rx, 2.0 * ry];
        let [x, y, width, height] = match tag.split(' ').next() {
            Some("rect") => [value("x"), value("y"), value("width"), value("height")],
            Some("circle") => round(value("r"), value("r")),
            Some("ellipse") => round(value("rx"), value("ry")),
            Some("line") => {
                let (x, y) = (value("x1").min(value("x2")), value("y1").min(value("y2")));
                let (width, height) = (value("x2") - value("x1"), value("y2") - value("y1"));
                [x, y, width.abs(), height.abs()]
            }
            _ => continue,
        };
        assert!(width >= 0.0 && height >= 0.0, "{name}: {tag}");
        assert!(
            x >= left && y >= top && x + width <= right && y + height <= bottom,
            "{name}: {tag} is outside {view:?}"
        );
    }
}

/// The place of a point after the `rotate` of its tag.
fn turned(tag: &str, (x, y): (f64, f64)) -> (f64, f64) {
    let Some(turn) = attribute(tag, "transform") else {
        return (x, y);
    };
    let values: Vec<f64> = turn
        .trim_start_matches("rotate(")
        .trim_end_matches(')')
        .split(' ')
        .map(|value| value.parse().expect("a number"))
        .collect();
    let (sin, cos) = values[0].to_radians().sin_cos();
    let (dx, dy) = (x - values[1], y - values[2]);
    (
        values[1] + dx * cos - dy * sin,
        values[2] + dx * sin + dy * cos,
    )
}

/// The texts of a drawing. A line of a longer label is one text.
pub(crate) fn texts(svg: &str) -> Vec<Text> {
    let mut out = Vec::new();
    for part in svg.split("<text").skip(1) {
        let (tag, rest) = part.split_once('>').expect("a tag has an end");
        let inner = rest.split("</text>").next().unwrap_or_default();
        let size = number(tag, "font-size").unwrap_or(14.0);
        let mut y = number(tag, "y").expect("a text has a place");
        let mut push = |line: &str, x: f64, y: f64| {
            let content = line
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&#123;", "{")
                .replace("&#125;", "}")
                .replace("&amp;", "&");
            let width = content.chars().count() as f64 * size * 0.42;
            let left = match attribute(tag, "text-anchor") {
                Some("start") => x,
                Some("end") => x - width,
                _ => x - width / 2.0,
            };
            let corners = [0.0, width].into_iter().flat_map(|dx| {
                [-size / 2.0, size / 2.0].map(|dy| turned(tag, (left + dx, y + dy)))
            });
            let corners: Vec<(f64, f64)> = corners.collect();
            let limit = |pick: fn(&(f64, f64)) -> f64, of: fn(f64, f64) -> f64| {
                corners.iter().map(pick).reduce(of).expect("a corner")
            };
            out.push(Text {
                content,
                left: limit(|p| p.0, f64::min),
                right: limit(|p| p.0, f64::max),
                top: limit(|p| p.1, f64::min),
                bottom: limit(|p| p.1, f64::max),
            });
        };
        if inner.starts_with("<tspan") {
            for line in inner.split("<tspan").skip(1) {
                let (tag, line) = line.split_once('>').expect("a tag has an end");
                y += number(tag, "dy").unwrap_or(0.0);
                let line = line.split('<').next().unwrap_or_default();
                push(line, number(tag, "x").expect("a line has a place"), y);
            }
        } else {
            push(inner, number(tag, "x").expect("a text has a place"), y);
        }
    }
    out
}

pub(crate) fn assert_texts_apart(name: &str, svg: &str) {
    let texts = texts(svg);
    for (index, a) in texts.iter().enumerate() {
        for b in &texts[index + 1..] {
            assert!(!a.overlaps(b), "{name}: {a:?} covers {b:?}");
        }
    }
}

pub(crate) fn assert_has_texts(name: &str, svg: &str, words: &[&str]) {
    let all = texts(svg);
    for word in words {
        assert!(
            all.iter().any(|text| text.content.contains(word)),
            "{name}: no text {word:?} in {all:?}"
        );
    }
}

/// A small deterministic generator, so a failure is the same in each run.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit.max(1) as u64) as usize
    }
}

/// Changes a source at one to six places: it deletes, repeats, swaps or
/// inserts characters, tokens and lines.
pub(crate) fn mutate(source: &str, tokens: &[&str], rng: &mut Rng) -> String {
    let mut chars: Vec<char> = source.chars().collect();
    for _ in 0..=rng.below(6) {
        let at = rng.below(chars.len() + 1);
        let size = rng.below(12).min(chars.len() - at);
        match rng.below(6) {
            0 => {
                chars.drain(at..at + size);
            }
            1 => {
                let part: Vec<char> = chars[at..at + size].to_vec();
                let to = rng.below(chars.len() + 1);
                chars.splice(to..to, part);
            }
            2 | 3 => {
                let token = tokens[rng.below(tokens.len())];
                chars.splice(at..at, token.chars());
            }
            4 if at < chars.len() => {
                chars[at] = char::from_u32(rng.below(0x3000) as u32).unwrap_or('\u{0}');
            }
            _ => {
                let mut lines: Vec<String> = chars
                    .iter()
                    .collect::<String>()
                    .split('\n')
                    .map(str::to_owned)
                    .collect();
                let (a, b) = (rng.below(lines.len()), rng.below(lines.len()));
                lines.swap(a, b);
                chars = lines.join("\n").chars().collect();
            }
        }
    }
    chars.into_iter().collect()
}

/// Draws changed copies of the sources. Each one gives a correct drawing or
/// a message. `WEAVON_DIAGRAM_ROUNDS` sets another number of rounds.
pub(crate) fn fuzz(sources: &[(&str, &str)], tokens: &[&str], rounds: usize) {
    let options = DiagramOptions {
        max_nodes: 64,
        max_edges: 128,
        ..DiagramOptions::default()
    };
    let rounds = std::env::var("WEAVON_DIAGRAM_ROUNDS")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(rounds);
    let mut rng = Rng(7);
    let mut drawn = 0;
    for round in 0..rounds {
        let (kind, source) = sources[round % sources.len()];
        let changed = mutate(source, tokens, &mut rng);
        match render_diagram_svg(kind, &changed, &options) {
            Ok(svg) => {
                drawn += 1;
                check_svg(&changed, &svg);
            }
            Err(message) => assert!(!message.is_empty(), "{changed:?}"),
        }
    }
    assert!(drawn > rounds / 20, "only {drawn} of {rounds} were drawn");
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_TEXTS: &str = "<svg xmlns=\"x\" viewBox=\"0 0 100 100\"><text x=\"10\" y=\"10\" \
         text-anchor=\"start\">one &amp; two</text><text x=\"12\" y=\"12\" \
         text-anchor=\"start\">three</text></svg>";

    #[test]
    fn diagrams_checks_find_a_covered_text() {
        let texts = texts(TWO_TEXTS);
        assert_eq!(texts[0].content, "one & two");
        assert!(texts[0].overlaps(&texts[1]));
        check_svg("two texts", TWO_TEXTS);
    }

    #[test]
    #[should_panic(expected = "outside")]
    fn diagrams_checks_find_a_text_outside_the_view() {
        check_svg("small", &TWO_TEXTS.replace("0 0 100 100", "0 0 20 20"));
    }

    #[test]
    fn diagrams_checks_change_a_source() {
        let mut rng = Rng(1);
        let changed = (0..20).filter(|_| mutate("a -> b\nc", &["x"], &mut rng) != "a -> b\nc");
        assert!(changed.count() > 10);
    }
}
