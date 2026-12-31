use crate::page::{Book, FixtureReader, Mark, Shape, pdf};
use weavon_accessible_math::speech::EnglishSpeech;
use weavon_tex_semantic::{
    alignment::{Pair, publish},
    html::{Direction, Options},
    origins::{Frame, Licence, Member, Origin},
    tap::*,
    *,
};

const TEX: &str = r"\usepackage{mathtools}
\title{On sets\thanks{Funded.}}
\section{The \mbox{K-means} method}
Let $x^2$,\footnote{A note.} so
\[\frac{a}{b}\]
holds [1, 2]. We write $\coloneqq$.
\begin{figure}\includegraphics{dot}\caption{A dot}\end{figure}
\bibliography{refs}
";
const STY: &str = r"\newcommand\coloneqq{\vcentcolon\mathrel{\mkern-1.2mu}=}";
const BIB: &str = "@book{ada,author={Ada Lovelace},title={Notes},publisher={Press},year={1843}}
@book{bab,author={Charles Babbage},title={Engines},publisher={Press},year={1834}}
";
const AUX: &str = r"\@writefile{toc}{\contentsline {section}{The \input primitive}{1}{}}
\citation{ada,bab}
\bibstyle{plain}
\bibdata{refs}
";
const ALT: &str = "A dot";
pub const DOT: (&str, &[u8]) = (
    "figures/dot.svg",
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 9 9"><circle cx="4" cy="4" r="4"/></svg>"##,
);

pub fn job() -> Job {
    let data = STY.as_bytes().to_vec();
    let mut resources = origins::ResourceInventory::default();
    resources.members.insert(
        "mathtools.sty".into(),
        Member {
            work: "mathtools".into(),
            version: "1".into(),
            origin: "fixture".into(),
            notice: "fixture licence".into(),
            licence: Licence::Permissive,
            review: "fixture review".into(),
            dependencies: Default::default(),
            digest: Sha256::digest(&data),
            data,
        },
    );
    resources.trusted_manifest = resources.manifest(&mut Fuel::new(1 << 20, 1 << 20, 8)).ok();
    let mut job = Job {
        name: "paper".into(),
        format: Sha256::digest(b"fixture-format"),
        fonts: [("Courier".into(), Sha256::digest(b"Courier"))].into(),
        clock: 0,
        files: [
            ("paper.bbl".into(), "An older bibliography".into()),
            ("paper.tex".into(), TEX.into()),
            ("refs.bib".into(), BIB.into()),
        ]
        .into(),
        resources,
        max_passes: 4,
        operators: Default::default(),
        figure_alts: [(tex("dot"), ALT.into())].into(),
    };
    let definition = whole(job.file_id("mathtools.sty").unwrap(), STY);
    job.operators.insert(definition, Composite::Coloneqq);
    job
}

fn whole(file: u32, text: &str) -> Origin {
    Origin {
        file,
        lo: 0,
        hi: text.len() as u64,
        caller: None,
    }
}

fn tex(s: &str) -> Origin {
    let lo = TEX.find(s).unwrap() as u64;
    Origin {
        file: 1,
        lo,
        hi: lo + s.len() as u64,
        caller: None,
    }
}

pub struct Paper;

fn math(display: Display, body: MathNode) -> MathNode {
    MathNode::Math {
        display,
        body: vec![body],
    }
}

/// The events of the document. `cited` gives the origin of each bibliography word.
fn tokens(
    p: &mut Pass<'_>,
    trees: [&MathNode; 2],
    cited: impl Fn(&str) -> Origin,
    operator: Origin,
) -> Result<()> {
    use Meaning::*;
    use Role::*;
    let o = tex("Let");
    for e in [
        Open(1, Document, o),
        Open(2, Title, o),
        Word(10, "On", tex("On")),
        Word(11, "sets", tex("sets")),
        Word(12, "*", tex(r"\thanks")),
        Join(12),
        Reference(12, "thanks"),
        Open(3, Footnote, o),
        Label(3, "thanks"),
        Word(13, "Funded.", tex("Funded.")),
        Close(3),
        Close(2),
        Open(4, Section(1), o),
        Word(14, "The", tex("The")),
        Open(5, Box, tex(r"\mbox{K-means}")),
        Word(15, "K-means", tex("K-means")),
        Close(5),
        Word(16, "method", tex("method")),
        Open(6, Paragraph, o),
        Word(17, "Let", o),
        Formula(
            30,
            MathView::Executed {
                tree: trees[0],
                source: Some("x^2"),
            },
            tex("x^2"),
        ),
        Word(18, ",", tex(",")),
        Join(18),
        Word(19, "1", tex(r"\footnote")),
        Join(19),
        Reference(19, "note"),
        Open(7, Footnote, o),
        Label(7, "note"),
        Word(20, "A", tex("A note.")),
        Word(21, "note.", tex("note.")),
        Close(7),
        Word(22, "so", tex("so\n")),
        Open(8, Equation, tex(r"\frac{a}{b}")),
        Formula(
            31,
            MathView::Executed {
                tree: trees[1],
                source: Some(r"\frac{a}{b}"),
            },
            tex(r"\frac{a}{b}"),
        ),
        Close(8),
        Word(23, "holds", tex("holds")),
        Word(24, "[1,2]", tex("[1, 2]")),
        Citation(24, "ada"),
        Citation(24, "bab"),
        Word(25, ".", tex(". We")),
        Join(25),
        Word(26, "We", tex("We")),
        Word(27, "write", tex("write")),
        Formula(
            32,
            MathView::Boxed {
                version: 1,
                display: Display::Inline,
                source: r"\coloneqq",
                outline: Sha256::digest(b"outline"),
            },
            operator,
        ),
        Word(28, ".", tex(".\n\\begin{figure}")),
        Join(28),
        Close(6),
        Open(40, Float, tex(r"\begin{figure}")),
        Open(41, Figure, tex(r"\includegraphics{dot}")),
        FigureAlt(41, ALT, tex("dot")),
        FigureImage(41, DOT.0, DOT.1),
        Close(41),
        Open(42, Caption, o),
        Word(29, "A", tex("A dot")),
        Word(33, "dot", tex("dot}\\end")),
        Close(42),
        Close(40),
        Open(43, Bibliography, o),
        Open(44, BibItem, o),
        Label(44, "bab"),
        Word(34, "Babbage", cited("Babbage")),
        Close(44),
        Open(45, BibItem, o),
        Label(45, "ada"),
        Word(35, "Lovelace", cited("Lovelace")),
        Close(45),
        Close(43),
        Close(4),
        Open(50, Box, o),
        Word(51, "measured", o),
        Reference(51, "nowhere"),
        Join(51),
        Close(50),
        Discard(50),
        Close(1),
    ] {
        p.emit(e)?;
    }
    Ok(())
}

impl TeXPassRunner for Paper {
    fn run(&mut self, _: &Job, previous: &Auxiliary, p: &mut Pass<'_>) -> Result<PassOutput> {
        p.fuel().reserve(65536)?;
        p.fuel().step(2048)?;
        let pair = |a, b| [Box::new(a), Box::new(b)];
        let [base, superscript] = pair(MathNode::mi("x"), MathNode::Mn("2".into()));
        let square = math(Display::Inline, MathNode::Msup { base, superscript });
        let [numerator, denominator] = pair(MathNode::mi("a"), MathNode::mi("b"));
        let fraction = math(
            Display::Block,
            MathNode::Mfrac {
                numerator,
                denominator,
                bar: true,
            },
        );
        if p.tapping() {
            let package = p.file_id("mathtools.sty").unwrap();
            let operator = Origin {
                caller: Some(p.intern(Frame {
                    parent: None,
                    call_site: tex(r"\coloneqq"),
                    definition: whole(package, STY),
                    args: Vec::new(),
                })?),
                ..tex(r"\coloneqq")
            };
            let file = p.file_id("paper.bbl").unwrap();
            let bbl = previous.files.get("paper.bbl").map_or("", String::as_str);
            let cited = |name: &str| {
                let lo = bbl.find(name).unwrap_or(0) as u64;
                let hi = lo + if bbl.is_empty() { 0 } else { name.len() as u64 };
                Origin {
                    file,
                    lo,
                    hi,
                    caller: None,
                }
            };
            tokens(p, [&square, &fraction], cited, operator)?;
        }
        Ok(PassOutput {
            pdf: pdf(&paint(p, &square, &fraction)?),
            writes: Auxiliary {
                files: [("paper.aux".into(), AUX.into())].into(),
                ..Default::default()
            },
        })
    }
}

struct Painter<'a, 'b> {
    pass: &'a mut Pass<'b>,
    book: Book,
}

type Word<'a> = (u64, u64, f64, f64, f64, &'a str);

impl Painter<'_, '_> {
    fn words(&mut self, page: u32, words: &[Word<'_>]) -> Result<()> {
        for &(id, order, x, y, size, s) in words {
            self.token(page, (id, order), [x, y], Shape::Text(s, size), s, None)?;
        }
        Ok(())
    }

    fn token(
        &mut self,
        page: u32,
        owner: (u64, u64),
        [x, y]: [f64; 2],
        shape: Shape<'_>,
        actual: &str,
        alt: Option<&str>,
    ) -> Result<()> {
        let mark = Mark {
            page,
            owner: Some(owner),
            x,
            y,
            shape,
            turned: false,
            actual,
            alt,
            kind: PlacementKind::Content,
            copy: None,
        };
        self.book.paint(self.pass, &mark)
    }

    fn furniture(
        &mut self,
        page: u32,
        kind: PlacementKind,
        [x, y]: [f64; 2],
        shape: Shape<'_>,
    ) -> Result<()> {
        use Shape::*;
        let mark = Mark {
            page,
            owner: None,
            x,
            y,
            shape,
            turned: kind == PlacementKind::Artifact && matches!(shape, Text(..)),
            actual: match shape {
                Text(s, _) => s,
                Fill(..) => "",
            },
            alt: None,
            kind,
            copy: None,
        };
        self.book.paint(self.pass, &mark)
    }
}

fn paint(pass: &mut Pass<'_>, square: &MathNode, fraction: &MathNode) -> Result<Book> {
    use PlacementKind::*;
    use Shape::*;
    let mut page = Painter {
        pass,
        book: Book::default(),
    };
    page.words(
        1,
        &[
            (10, 0, 72.27, 700.125, 10., "On"),
            (11, 1, 90.27, 700.125, 10., "sets"),
            (12, 2, 114.27, 703.753, 7., "*"),
            (14, 4, 72.27, 670.5, 10., "The"),
            (15, 5, 96.27, 670.5, 10., "K-means"),
            (16, 6, 144.27, 670.5, 10., "method"),
            (17, 7, 72.27, 650.001, 10., "Let"),
        ],
    )?;
    let (markup, speech) = (square.to_mathml(), EnglishSpeech.words(square));
    let owner = (30, 8);
    page.token(1, owner, [96.27, 650.001], Text("x", 10.), "x", None)?;
    page.token(
        1,
        owner,
        [102.27, 653.6],
        Text("2", 7.),
        &markup,
        Some(&speech),
    )?;
    page.words(
        1,
        &[
            (18, 9, 106.47, 650.001, 10., ","),
            (19, 10, 112.47, 653.6, 7., "1"),
            (22, 13, 122.67, 650.001, 10., "so"),
        ],
    )?;
    let (markup, speech) = (fraction.to_mathml(), EnglishSpeech.words(fraction));
    let owner = (31, 14);
    page.token(
        1,
        owner,
        [300., 636.77],
        Text("a", 10.),
        &markup,
        Some(&speech),
    )?;
    page.token(1, owner, [298.8, 632.5], Fill(8.4, 0.398), "", None)?;
    page.token(1, owner, [300., 623.14], Text("b", 10.), "b", None)?;
    page.furniture(1, Artifact, [20., 200.], Text("Preprint", 20.))?;
    page.furniture(1, Artifact, [72.27, 120.], Fill(100., 0.398))?;
    page.words(
        1,
        &[
            (13, 3, 72.27, 105., 8., "Funded."),
            (20, 11, 72.27, 95., 8., "A"),
            (21, 12, 81.87, 95., 8., "note."),
        ],
    )?;
    page.furniture(1, Footer, [303., 40.], Text("1", 10.))?;
    page.furniture(2, Header, [72.27, 750.], Text("ON SETS", 10.))?;
    page.words(
        2,
        &[
            (23, 15, 72.27, 700., 10., "holds"),
            (24, 16, 106.27, 700., 10., "[1,2]"),
            (25, 17, 136.27, 700., 10., "."),
            (26, 18, 146.27, 700., 10., "We"),
            (27, 19, 162.27, 700., 10., "write"),
        ],
    )?;
    let operator = math(Display::Inline, MathNode::mo("≔"));
    let (markup, speech) = (operator.to_mathml(), EnglishSpeech.words(&operator));
    let owner = (32, 20);
    page.token(
        2,
        owner,
        [196.27, 700.],
        Text(":", 10.),
        &markup,
        Some(&speech),
    )?;
    page.token(2, owner, [201.8, 700.], Text("=", 10.), "=", None)?;
    page.words(2, &[(28, 21, 207.8, 700., 10., ".")])?;
    page.token(2, (41, 22), [300., 640.], Fill(9., 9.), ALT, Some(ALT))?;
    page.words(
        2,
        &[
            (29, 23, 290., 620., 10., "A"),
            (33, 24, 300., 620., 10., "dot"),
            (34, 25, 72.27, 580., 10., "Babbage"),
            (35, 26, 72.27, 566., 10., "Lovelace"),
        ],
    )?;
    page.furniture(2, Footer, [303., 40.], Text("2", 10.))?;
    Ok(page.book)
}

pub fn pair(f: &mut Fuel) -> Result<(Converged, TapOff, Pair)> {
    let job = job();
    let run = converge_job(&job, &mut Paper, f)?;
    let off = tap_off(&job, &run, &mut Paper, f)?;
    let options = Options {
        language: "en",
        direction: Direction::Ltr,
        title: "On sets",
    };
    let pair = publish(&run, options, &off, &mut FixtureReader, f)?;
    Ok((run, off, pair))
}
