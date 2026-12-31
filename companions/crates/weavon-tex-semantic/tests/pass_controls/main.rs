//! Pass validation tests. Each one gives an input that a
//! correction must still refuse, or a form that the report did not name.
mod bindings;
mod marks;
mod nesting;
#[path = "../../fixtures/page.rs"]
mod page;
#[path = "../../fixtures/paper.rs"]
mod paper;
mod proofs;
use Meaning::*;
use PlacementKind::*;
use page::{Book, FixtureReader, Mark, Shape, pdf};
use weavon_page_diff as pd;
use weavon_tex_semantic::{alignment::*, html::*, origins::*, tap::*, *};

const O: Origin = Origin {
    file: 0,
    lo: 0,
    hi: 1,
    caller: None,
};
const DOC: Meaning<'static> = Open(1, Role::Document, O);
const END: Meaning<'static> = Close(1);
const ALT: &str = "A blue square";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfixture";
/// The advance of one character at 10 points.
const ADVANCE: f64 = 6.;

fn fuel() -> Fuel {
    Fuel::new(1 << 31, 4_000_000_000, 256)
}

fn files(v: &[(&str, &str)]) -> Files {
    v.iter().map(|&(k, v)| (k.into(), v.into())).collect()
}

fn job() -> Job {
    Job {
        name: "article".into(),
        format: Sha256::digest(b"format"),
        fonts: [("cmr10".into(), Sha256::digest(b"cmr10"))].into(),
        clock: 0,
        files: files(&[("article.tex", "s é")]),
        resources: Default::default(),
        max_passes: 4,
        operators: Default::default(),
        figure_alts: [(O, ALT.into())].into(),
    }
}

const OPTIONS: Options<'static> = Options {
    language: "en",
    direction: Direction::Ltr,
    title: "Title",
};

/// Replays fixed events and paints fixed marks into a real PDF.
struct Host<'a> {
    events: &'a [Meaning<'a>],
    marks: &'a [Mark<'a>],
    writes: Files,
}

impl TeXPassRunner for Host<'_> {
    fn run(&mut self, _: &Job, _: &Auxiliary, p: &mut Pass<'_>) -> Result<PassOutput> {
        for e in self.events {
            p.emit(*e)?;
        }
        let mut book = Book::default();
        for mark in self.marks {
            book.paint(p, mark)?;
        }
        Ok(PassOutput {
            pdf: pdf(&book),
            writes: Auxiliary {
                files: self.writes.clone(),
                ..Default::default()
            },
        })
    }
}

/// Changes each mark that the fixture reader returns, on both PDFs.
struct Altered<F>(F);

impl<F: Fn(usize, &mut PdfMark)> PdfReader for Altered<F> {
    fn read(&mut self, pdf: &[u8], f: &mut Fuel) -> Result<Vec<PdfPage>> {
        let mut pages = FixtureReader.read(pdf, f)?;
        let marks = pages.iter_mut().flat_map(|p| &mut p.marks);
        marks.enumerate().for_each(|(n, mark)| (self.0)(n, mark));
        Ok(pages)
    }
    fn render_owner(&mut self, pdf: &[u8], n: u64, f: &mut Fuel) -> pd::Result<pd::PageAtom> {
        FixtureReader.render_owner(pdf, n, f)
    }
}

fn publish_with<'a>(
    events: &[Meaning<'_>],
    marks: &[Mark<'_>],
    settings: impl Into<Settings<'a>>,
    reader: &mut dyn PdfReader,
) -> Result<(Converged, Pair)> {
    let mut host = Host {
        events,
        marks,
        writes: Files::new(),
    };
    let f = &mut fuel();
    let run = converge_job(&job(), &mut host, f)?;
    let off = tap_off(&job(), &run, &mut host, f)?;
    let pair = publish(&run, settings, &off, reader, f)?;
    assert_eq!(f.depth(), 0);
    Ok((run, pair))
}

fn publish_page(events: &[Meaning<'_>], marks: &[Mark<'_>]) -> Result<(Converged, Pair)> {
    publish_with(events, marks, OPTIONS, &mut FixtureReader)
}

fn outcome(events: &[Meaning<'_>], marks: &[Mark<'_>]) -> Result<()> {
    publish_page(events, marks).map(|_| ())
}

/// A word on the line at 700 points. `order` is its place in the reading order.
fn text(id: u64, order: u64, x: f64, s: &str) -> Mark<'_> {
    Mark {
        page: 1,
        owner: Some((id, order)),
        x,
        y: 700.,
        shape: Shape::Text(s, 10.),
        turned: false,
        actual: s,
        alt: None,
        kind: Content,
        copy: None,
    }
}

fn formula(id: u64, tree: &MathNode) -> Meaning<'_> {
    Formula(id, MathView::Executed { tree, source: None }, O)
}

fn inline(body: Vec<MathNode>) -> MathNode {
    MathNode::Math {
        display: Display::Inline,
        body,
    }
}

fn body(pair: &Pair) -> &str {
    let (_, body) = pair.projection.html.split_once("<body>").unwrap();
    body.strip_suffix("</body></html>").unwrap()
}
