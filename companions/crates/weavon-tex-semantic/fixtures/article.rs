use crate::page::{Book, FixtureReader, Mark, Shape, pdf};
use weavon_accessible_math::{lower, speech::EnglishSpeech};
use weavon_tex_semantic::{
    alignment::{Pair, publish},
    html::{Direction, Options},
    origins::{Frame, Origin},
    tap::*,
    *,
};

const TEX: &str = r"\def\heading#1{\section{#1}}
\def\opt{\mathop{\hbox{arg max}}}
\heading{A\&B}
\twocolumn
office \ref{sec} \cite{ada} \ref{note}
$\frac{\sqrt{x^2}}{\hat{y}_i}$ $\opt$
\[\left(\begin{matrix}a&b\\c&d\end{matrix}\right)\sum_{i=1}^{n}\text{ total}\]
\begin{itemize}\item First\end{itemize}
\caption{Data} Value 42
\begin{figure}Blue square\end{figure}
\footnote{Note}
\bibliography{refs}
";
const ALT: &str = "Blue <square> & outline";
pub const IMAGE: (&str, &[u8]) = (
    "square.svg",
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36"><rect width="36" height="36" fill="#00f"/></svg>"##,
);
const INLINE: &str = r"\frac{\sqrt{x^2}}{\hat{y}_i}";
const DISPLAY: &str = r"\left(\begin{matrix}a&b\\c&d\end{matrix}\right)\sum_{i=1}^{n}\text{ total}";
const BIB: &str = "@book{ada,author={Ada Lovelace},title={Notes},publisher={Press},year={1843}}";

pub fn fuel() -> Fuel {
    Fuel::new(1 << 30, 2_000_000_000, 128)
}

fn origin(s: &str) -> Origin {
    let lo = TEX.find(s).unwrap() as u64;
    Origin {
        file: 0,
        lo,
        hi: lo + s.len() as u64,
        caller: None,
    }
}

pub fn job() -> Job {
    Job {
        name: "article".into(),
        format: Sha256::digest(b"fixture-format"),
        fonts: [("Courier".into(), Sha256::digest(b"Courier"))].into(),
        clock: 0,
        files: [
            ("article.tex".into(), TEX.into()),
            ("refs.bib".into(), BIB.into()),
        ]
        .into(),
        resources: Default::default(),
        max_passes: 4,
        operators: [(origin(r"\def\opt"), Composite::ArgMax)].into(),
        figure_alts: [(origin("Blue square"), ALT.into())].into(),
    }
}

pub fn options() -> Options<'static> {
    Options {
        language: "en",
        direction: Direction::Ltr,
        title: "One <article> & two views",
    }
}

pub struct Article {
    pub math: bool,
}

fn frame(pass: &mut Pass<'_>, definition: &str, site: &str) -> Result<Option<u64>> {
    if !pass.tapping() {
        return Ok(None);
    }
    let frame = Frame {
        parent: None,
        call_site: origin(site),
        definition: origin(definition),
        args: if site.starts_with('$') {
            vec![]
        } else {
            vec![origin(r"A\&B")]
        },
    };
    let id = pass.intern(frame.clone())?;
    assert_eq!(id, pass.intern(frame)?);
    Ok(Some(id))
}

impl TeXPassRunner for Article {
    fn run(&mut self, _: &Job, previous: &Auxiliary, p: &mut Pass<'_>) -> Result<PassOutput> {
        use Meaning::*;
        use Role::*;
        p.fuel().reserve(65536)?;
        p.fuel().step(2048)?;
        let final_pass = previous
            .files
            .get("article.bbl")
            .is_some_and(|s| s.contains(r"\bibitem{ada}"));
        let heading = Origin {
            caller: frame(p, r"\def\heading", r"\heading{A\&B}")?,
            ..origin(r"A\&B")
        };
        let boxed = Origin {
            caller: frame(p, r"\def\opt", r"$\opt$")?,
            lo: origin(r"$\opt$").lo + 1,
            hi: origin(r"$\opt$").hi - 1,
            ..origin(r"$\opt$")
        };
        let o = origin("office");
        let inline = lower::latex(INLINE, Display::Inline).map_err(|_| Error::InvalidMath)?;
        let display = lower::latex(DISPLAY, Display::Block).map_err(|_| Error::InvalidMath)?;
        let composite = MathNode::Math {
            display: Display::Inline,
            body: vec![MathNode::mo("arg max")],
        };
        if p.tapping() {
            for e in [
                Open(1, Document, o),
                Open(2, Section(1), heading),
                Label(2, "sec"),
                Word(10, if final_pass { "A&B" } else { "provisional" }, heading),
                Open(3, Columns(2), o),
                Open(4, Paragraph, o),
                Word(11, "office", o),
                AdditionalOrigin(11, origin("ffi")),
                Word(12, "1", origin(r"\ref{sec}")),
                Reference(12, "sec"),
                Word(13, "[1]", origin(r"\cite{ada}")),
                Citation(13, "ada"),
                Word(14, "*", origin(r"\ref{note}")),
                Reference(14, "note"),
            ] {
                p.emit(e)?;
            }
            if self.math {
                p.emit(Formula(
                    15,
                    MathView::Executed {
                        tree: &inline,
                        source: Some(INLINE),
                    },
                    origin(INLINE),
                ))?;
                p.emit(Formula(
                    16,
                    MathView::Boxed {
                        version: 1,
                        display: Display::Inline,
                        source: r"\opt",
                        outline: Sha256::digest(b"operator"),
                    },
                    boxed,
                ))?;
            }
            p.emit(Close(4))?;
            if self.math {
                p.emit(Open(5, Equation, o))?;
                p.emit(Formula(
                    17,
                    MathView::Executed {
                        tree: &display,
                        source: Some(DISPLAY),
                    },
                    origin(DISPLAY),
                ))?;
                p.emit(Close(5))?;
            }
            for e in [
                Open(6, List, o),
                Open(7, ListItem, o),
                Word(18, "First", origin("First")),
                Close(7),
                Close(6),
                Open(20, Table, o),
                Open(21, Caption, o),
                Word(22, "Data", origin("Data")),
                Close(21),
                Open(23, TableHeader, o),
                Open(24, TableRow, o),
                Open(25, TableCell, o),
                Word(26, "Value", origin("Value")),
                Close(25),
                Close(24),
                Close(23),
                Open(27, TableBody, o),
                Open(28, TableRow, o),
                Open(29, TableCell, o),
                Word(30, "42", origin("42")),
                Close(29),
                Close(28),
                Close(27),
                Close(20),
                Open(31, Float, o),
                Open(32, Figure, origin("figure")),
                FigureAlt(32, ALT, origin("Blue square")),
                FigureImage(32, IMAGE.0, IMAGE.1),
                Open(33, Caption, o),
                Word(34, "Blue", origin("Blue")),
                Close(33),
                Close(32),
                Close(31),
                Open(35, Footnote, o),
                Label(35, "note"),
                Word(36, "Note", origin("Note")),
                Close(35),
                Close(3),
                Open(37, Bibliography, o),
                Open(38, BibItem, o),
                Label(38, "ada"),
                Word(39, "Lovelace", {
                    let lo = BIB.find("Lovelace").unwrap() as u64;
                    Origin {
                        file: 1,
                        lo,
                        hi: lo + 8,
                        caller: None,
                    }
                }),
                Close(38),
                Close(37),
                Open(40, Role::Box, o),
                Word(41, "discarded", o),
                Close(40),
                Discard(40),
                Close(2),
                Close(1),
            ] {
                p.emit(e)?;
            }
        }
        let mut book = Book::default();
        use PlacementKind::*;
        let mut paint = |id,
                         order,
                         x: i64,
                         y: i64,
                         visible: &str,
                         actual: &str,
                         alt: Option<&str>,
                         kind,
                         copy: Option<u64>|
         -> Result<()> {
            book.paint(
                p,
                &Mark {
                    page: 1,
                    owner: Some((id, order)),
                    x: x as f64,
                    y: y as f64,
                    shape: if id == 32 {
                        Shape::Fill(36., 36.)
                    } else {
                        Shape::Text(visible, 10.)
                    },
                    turned: false,
                    actual,
                    alt,
                    kind,
                    copy,
                },
            )
        };
        let offset = if self.math { 3 } else { 0 };
        paint(10, 0, 40, 740, "A&B", "A&B", None, Content, None)?;
        paint(32, 9 + offset, 340, 600, "", ALT, Some(ALT), Content, None)?;
        paint(11, 1, 40, 690, "of", "of", None, Content, None)?;
        paint(
            11,
            1,
            52,
            690,
            "-",
            "-",
            None,
            HyphenationPresentation,
            None,
        )?;
        paint(11, 1, 40, 670, "fice", "fice", None, Content, None)?;
        for (id, order, s, x) in [(12, 2, "1", 80), (13, 3, "[1]", 98), (14, 4, "*", 125)] {
            paint(id, order, x, 670, s, s, None, Content, None)?;
        }
        if self.math {
            for (id, order, s, node, y) in [
                (15, 5, "sqrt x^2 / y_i", &inline, 640),
                (16, 6, "arg max", &composite, 620),
                (17, 7, "[a b / c d] sum i=1..n total", &display, 590),
            ] {
                paint(
                    id,
                    order,
                    40,
                    y,
                    s,
                    &node.to_mathml(),
                    Some(&EnglishSpeech.words(node)),
                    Content,
                    None,
                )?;
            }
        }
        for (id, order, s, x, y) in [
            (18, 5, "First", 40, 550),
            (22, 6, "Data", 340, 550),
            (26, 7, "Value", 340, 530),
            (30, 8, "42", 340, 510),
            (34, 10, "Blue", 340, 580),
            (36, 11, "Note", 40, 200),
            (39, 12, "Lovelace", 40, 130),
        ] {
            paint(id, order + offset, x, y, s, s, None, Content, None)?;
        }
        paint(
            18,
            5 + offset,
            100,
            550,
            "First",
            "First",
            None,
            Content,
            Some(500),
        )?;
        paint(10, 0, 340, 740, "A&B", "A&B", None, PaginationRepeat, None)?;
        let writes = Auxiliary {
            files: [
                (
                    "article.aux".into(),
                    r"\@input{part.aux}\bibstyle{plain}\bibdata{refs}".into(),
                ),
                ("part.aux".into(), r"\citation{ada}".into()),
            ]
            .into(),
            labels: [("sec".into(), "1".into())].into(),
            page_refs: [("note".into(), "1".into())].into(),
        };
        Ok(PassOutput {
            pdf: pdf(&book),
            writes,
        })
    }
}

pub fn pair(math: bool, f: &mut Fuel) -> Result<(Converged, TapOff, Pair)> {
    let job = job();
    let mut article = Article { math };
    let run = converge_job(&job, &mut article, f)?;
    let off = tap_off(&job, &run, &mut article, f)?;
    let pair = publish(&run, options(), &off, &mut FixtureReader, f)?;
    Ok((run, off, pair))
}
