#[path = "../fixtures/page.rs"]
mod page;
use page::{Book, FixtureReader, Mark, Shape, pdf};
use std::{env, process::Command};
use weavon_accessible_math::{
    alt::AltText,
    lower,
    mathml::{Display, MathNode},
    speech::EnglishSpeech,
};
use weavon_tex_semantic::{
    Files, Fuel, Result, Sha256,
    alignment::publish,
    bibliography::{biblatex, bibtex},
    html::{Direction, Options},
    origins::Origin,
    tap::*,
};

#[derive(Default, Debug)]
struct Sweep {
    files: usize,
    non_utf8: usize,
    structure_files: usize,
    bibliography_files: usize,
    verified: usize,
    unresolved: usize,
    unclosed: usize,
    certified: usize,
    bib_entries: usize,
}

/// Taps up to 250 formulas of one manuscript as one document. Each formula has a
/// glyph run that carries its meaning and a rule that carries none.
struct Formulas<'a>(&'a [(MathNode, String, String)]);

const O: Origin = Origin {
    file: 0,
    lo: 0,
    hi: 1,
    caller: None,
};

impl TeXPassRunner for Formulas<'_> {
    fn run(&mut self, _: &Job, _: &Auxiliary, p: &mut Pass<'_>) -> Result<PassOutput> {
        p.emit(Meaning::Open(1, Role::Document, O))?;
        for (id, (tree, ..)) in (2..).zip(self.0) {
            p.emit(Meaning::Formula(
                id,
                MathView::Executed { tree, source: None },
                O,
            ))?;
        }
        p.emit(Meaning::Close(1))?;
        let mut book = Book::default();
        for (n, (_, markup, speech)) in (0..).zip(self.0) {
            let line = Mark {
                page: n / 50 + 1,
                owner: Some((u64::from(n) + 2, u64::from(n))),
                x: 72.27,
                y: 740. - f64::from(n % 50) * 14.,
                shape: Shape::Text("formula", 10.),
                turned: false,
                actual: markup,
                alt: Some(speech),
                kind: PlacementKind::Content,
                copy: None,
            };
            let rule = Mark {
                shape: Shape::Fill(42., 0.398),
                actual: "",
                alt: None,
                ..line
            };
            book.paint(p, &line)?;
            book.paint(p, &rule)?;
        }
        Ok(PassOutput {
            pdf: pdf(&book),
            writes: Auxiliary::default(),
        })
    }
}

fn certify(formulas: &[(MathNode, String, String)]) -> Result<usize> {
    let job = Job {
        name: "formulas".into(),
        format: Sha256::digest(b"format"),
        fonts: [("Courier".into(), Sha256::digest(b"Courier"))].into(),
        clock: 0,
        files: [("formulas.tex".into(), "x".into())].into(),
        resources: Default::default(),
        max_passes: 2,
        operators: Default::default(),
        figure_alts: Default::default(),
    };
    let options = Options {
        language: "en",
        direction: Direction::Ltr,
        title: "Formulas",
    };
    let (f, mut runner) = (
        &mut Fuel::new(usize::MAX, usize::MAX, 128),
        Formulas(formulas),
    );
    let run = converge_job(&job, &mut runner, f)?;
    let off = tap_off(&job, &run, &mut runner, f)?;
    let pair = publish(&run, options, &off, &mut FixtureReader, f)?;
    let certificate = std::str::from_utf8(&pair.formulas).unwrap();
    Ok(certificate.matches("\"disposition\":\"covered\"").count())
}

/// Sends each entry of a database through both bibliography paths.
fn entries(bib: &str) -> [usize; 2] {
    let fuel = || Fuel::new(1 << 30, 4_000_000_000, 128);
    let files = |name: &str, text: &str| Files::from([(name.into(), text.into())]);
    let data = files("references.bib", bib);
    let control = include_str!("../fixtures/references.bcf");
    let (head, rest) = control.split_once("<bcf:citekey").unwrap();
    let (_, tail) = rest.rsplit_once("</bcf:citekey>").unwrap();
    let control = format!("{head}<bcf:citekey>*</bcf:citekey>{tail}");
    let modern = biblatex(&control, &data, &mut fuel()).unwrap();
    let aux = files(
        "a.aux",
        "\\citation{*}\\bibstyle{plain}\\bibdata{references}",
    );
    let classic = bibtex("a.aux", &aux, &data, &mut fuel()).unwrap().unwrap();
    println!("{} field warnings", modern.warnings.len());
    [modern.entries, classic.entries]
}

fn clean(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let mut escaped = false;
        for c in line.chars() {
            if c == '%' && !escaped {
                break;
            }
            escaped = c == '\\' && !escaped;
            out.push(c);
        }
        out.push('\n');
    }
    out
}

/// The formula, its markup and its speech if the markup reads back as the same tree.
fn verified(s: &str, display: Display) -> Option<(MathNode, String, String)> {
    if s.len() > 16384 || s.trim().is_empty() {
        return None;
    }
    let tree = lower::latex(s, display).ok()?;
    let alt = AltText::new(&EnglishSpeech, &tree).ok()?;
    let read = MathNode::parse(&alt.label(&tree)).ok()?;
    let equal = !alt.text.trim().is_empty() && read.canonical() == tree.canonical();
    equal.then(|| {
        let (markup, speech) = (tree.to_mathml(), EnglishSpeech.words(&tree));
        (tree, markup, speech)
    })
}

impl Sweep {
    fn tex(&mut self, text: &str) {
        use Display::*;
        self.files += 1;
        let text = clean(text);
        self.structure_files += usize::from(
            [
                r"\section",
                r"\chapter",
                r"\begin{table",
                r"\begin{figure",
                r"\title",
                r"\subsection",
            ]
            .iter()
            .any(|needle| text.contains(needle)),
        );
        self.bibliography_files += usize::from(
            [
                r"\cite",
                r"\bibliography",
                r"\addbibresource",
                r"\printbibliography",
                r"\bibitem",
            ]
            .iter()
            .any(|needle| text.contains(needle)),
        );
        let mut formulas = Vec::new();
        let mut s = text.as_str();
        while let Some(i) = s.find(['\\', '$']) {
            s = &s[i..];
            if let Some(env) = ["verbatim", "lstlisting", "minted"]
                .iter()
                .find(|env| s.starts_with(&format!("\\begin{{{env}}}")))
            {
                s = s
                    .split_once(&format!("\\end{{{env}}}"))
                    .map_or("", |(_, rest)| rest);
                continue;
            }
            let Some((open, close, display)) = [
                ("$$", "$$", Block),
                ("$", "$", Inline),
                (r"\(", r"\)", Inline),
                (r"\[", r"\]", Block),
                (r"\begin{equation}", r"\end{equation}", Block),
                (r"\begin{equation*}", r"\end{equation*}", Block),
                (r"\begin{align}", r"\end{align}", Block),
                (r"\begin{align*}", r"\end{align*}", Block),
                (r"\begin{gather}", r"\end{gather}", Block),
                (r"\begin{multline}", r"\end{multline}", Block),
            ]
            .into_iter()
            .find(|(open, _, _)| s.starts_with(open)) else {
                s = if s.starts_with(r"\$") || s.starts_with(r"\\") {
                    &s[2..]
                } else {
                    &s[1..]
                };
                continue;
            };
            s = &s[open.len()..];
            let Some((end, _)) = s.match_indices(close).find(|(i, _)| {
                s.as_bytes()[..*i]
                    .iter()
                    .rev()
                    .take_while(|&&b| b == b'\\')
                    .count()
                    % 2
                    == 0
            }) else {
                self.unclosed += 1;
                continue;
            };
            match verified(&s[..end], display) {
                Some(formula) => formulas.push(formula),
                None => self.unresolved += 1,
            }
            s = &s[end + close.len()..];
        }
        self.verified += formulas.len();
        let documents = formulas.chunks(250);
        self.certified += documents.map(|d| certify(d).unwrap()).sum::<usize>();
    }
}

#[test]
fn delimiter_controls() {
    let mut s = Sweep::default();
    s.tex(
        r"\$5 $x$ \[y^2\] % $skipped$
\begin{verbatim}$ignored$\end{verbatim} \(z\) $",
    );
    assert_eq!((s.verified, s.unresolved, s.unclosed), (3, 0, 1));
}

#[test]
#[ignore = "I-COMP-03 Needs the pinned manifest at WEAVON_CORPUS_MANIFEST and its local corpus"]
fn cleared_gc03() {
    let output =
        Command::new(env::var_os("WEAVON_CORPUS_PYTHON").unwrap_or_else(|| "python3".into()))
            .args(["-B", "tests/corpus.py"])
            .arg(env::var_os("WEAVON_CORPUS_MANIFEST").expect("WEAVON_CORPUS_MANIFEST"))
            .output()
            .unwrap();
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success());
    let mut bytes = &output.stdout[..];
    let mut sweep = Sweep::default();
    while !bytes.is_empty() {
        let n = u64::from_be_bytes(bytes[1..9].try_into().unwrap()) as usize;
        let body = &bytes[9..9 + n];
        if std::str::from_utf8(body).is_err() {
            sweep.non_utf8 += 1;
        }
        let text = String::from_utf8_lossy(body);
        match bytes[0] {
            b'T' => sweep.tex(&text),
            b'B' => {
                let [modern, classic] = entries(&text);
                assert_eq!(modern, classic);
                sweep.bib_entries += modern;
            }
            _ => panic!("unexpected member type"),
        }
        bytes = &bytes[9 + n..];
    }
    println!("{sweep:?}");
    assert_eq!(sweep.files, 116);
    assert_eq!(sweep.bib_entries, 61);
    assert_eq!(sweep.certified, sweep.verified);
    assert!(sweep.verified > 0 && sweep.structure_files > 0 && sweep.bibliography_files > 0);
}
