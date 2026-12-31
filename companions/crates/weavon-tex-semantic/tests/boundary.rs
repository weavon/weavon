use Meaning::*;
use PlacementKind::*;
use weavon_page_diff as pd;
use weavon_tex_semantic::{alignment::*, bibliography::*, html::*, origins::*, tap::*, *};

const O: Origin = Origin {
    file: 0,
    lo: 0,
    hi: 1,
    caller: None,
};
const DOC: Meaning<'static> = Open(1, Role::Document, O);
const ALT: &str = "A blue square";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfixture";

fn fuel() -> Fuel {
    Fuel::new(1 << 31, 4_000_000_000, 128)
}
fn job() -> Job {
    Job {
        name: "article".into(),
        format: Sha256::digest(b"format"),
        fonts: [("cmr10".into(), Sha256::digest(b"cmr10"))].into(),
        clock: 0,
        files: files(&[("article.tex", "source text")]),
        resources: Default::default(),
        max_passes: 4,
        operators: Default::default(),
        figure_alts: [(O, ALT.into())].into(),
    }
}
fn files(v: &[(&str, &str)]) -> Files {
    v.iter().map(|&(k, v)| (k.into(), v.into())).collect()
}
fn options(language: &str) -> Options<'_> {
    Options {
        language,
        direction: Direction::Ltr,
        title: "Title",
    }
}

/// Replays fixed events. The PDF gains a comment while the tap is on if `drifts` is set.
struct Host<'a> {
    events: Vec<Meaning<'a>>,
    writes: Files,
    drifts: bool,
}
impl TeXPassRunner for Host<'_> {
    fn run(&mut self, _: &Job, _: &Auxiliary, p: &mut Pass<'_>) -> Result<PassOutput> {
        for e in &self.events {
            p.emit(*e)?;
        }
        let mut pdf = b"%PDF-1.7\n".to_vec();
        if self.drifts && p.tapping() {
            pdf.extend(b"% moved by the tap\n");
        }
        Ok(PassOutput {
            pdf,
            writes: Auxiliary {
                files: self.writes.clone(),
                ..Default::default()
            },
        })
    }
}
fn converge(job: &Job, events: &[Meaning<'_>], writes: &[(&str, &str)]) -> Result<Converged> {
    let mut host = Host {
        events: events.to_vec(),
        writes: files(writes),
        drifts: false,
    };
    converge_job(job, &mut host, &mut fuel())
}

/// One painted mark. `x` and `w` are PDF points, and `units` overrides the tapped x.
#[derive(Clone)]
struct Paint {
    id: u64,
    x: f64,
    w: f64,
    text: String,
    alt: Option<String>,
    kind: PlacementKind,
    rule: bool,
    units: Option<i64>,
}
fn paint(id: u64, x: f64, w: f64, text: &str) -> Paint {
    Paint {
        id,
        x,
        w,
        text: text.into(),
        alt: None,
        kind: Content,
        rule: false,
        units: None,
    }
}
fn atom(i: usize, p: &Paint) -> pd::PageAtom {
    let atom_id = pd::AtomId::parse(&format!("a_{i}")).unwrap();
    let bbox_pt = pd::Bbox::new(p.x, 700., p.x + p.w, 710.).unwrap();
    if p.rule {
        return pd::PageAtom::VectorPath {
            atom_id,
            paint_order: i as u64,
            bbox_pt,
            clip_id: None,
            transform: None,
            paint_op: pd::PathPaintOp::FillNonZero,
            segment_count: 4,
            path_digest_sha256: pd::Sha256Hex::of_bytes(b"rule"),
            color_space: pd::VectorColorSpace::DeviceGray,
        };
    }
    pd::PageAtom::GlyphRun {
        atom_id,
        paint_order: i as u64,
        bbox_pt,
        clip_id: None,
        transform: None,
        text: p.text.clone(),
        font_id: pd::SingleLineIdentifier::parse("cmr10").unwrap(),
        font_size_pt: 10.,
        origin_pt: pd::Point2D::new(p.x, 700.).unwrap(),
        advance_pt: p.w,
        outline_digest_sha256: pd::Sha256Hex::of_bytes(p.text.as_bytes()),
        glyph_count: 1,
    }
}
struct Reader(Vec<Paint>, Vec<u64>);
impl PdfReader for Reader {
    fn read(&mut self, _: &[u8], _: &mut Fuel) -> Result<Vec<PdfPage>> {
        let marks = self.0.iter().enumerate().map(|(i, p)| PdfMark {
            atom: atom(i, p),
            logical: p.kind.has_owner().then_some(p.id),
            copy: None,
            kind: p.kind,
            order: p
                .kind
                .has_owner()
                .then(|| self.1.iter().position(|&id| id == p.id).unwrap_or(0) as u64),
            actual: p.text.clone(),
            alternative: p.alt.clone(),
        });
        Ok(vec![PdfPage {
            width_pt: 612.,
            height_pt: 792.,
            marks: marks.collect(),
        }])
    }
    fn render_owner(&mut self, _: &[u8], n: u64, _: &mut Fuel) -> pd::Result<pd::PageAtom> {
        Ok(atom(n as usize, &self.0[n as usize]))
    }
}
/// Ship every paint, converge and publish. `order` is the logical reading order.
fn publish_page(
    events: &[Meaning<'_>],
    paints: &[Paint],
    order: &[u64],
    lang: &str,
) -> Result<(Converged, Pair)> {
    let names: Vec<_> = (0..paints.len()).map(|i| format!("a_{i}")).collect();
    let unit = |v: f64| (v * SCALE as f64).round() as i64;
    let mut events = events.to_vec();
    events.extend(paints.iter().enumerate().map(|(i, p)| {
        Ship(
            p.kind.has_owner().then_some(p.id),
            1,
            Placement {
                atom_id: &names[i],
                x: p.units.unwrap_or(unit(p.x)),
                y: 700 * SCALE,
                w: unit(p.w),
                h: 10 * SCALE,
                transform: IDENTITY,
                sequence: i as u64,
                kind: p.kind,
                copy: None,
                text: &p.text,
            },
        )
    }));
    let mut host = Host {
        events,
        writes: Files::new(),
        drifts: false,
    };
    let run = converge_job(&job(), &mut host, &mut fuel())?;
    let off = tap_off(&job(), &run, &mut host, &mut fuel())?;
    let mut reader = Reader(paints.to_vec(), order.to_vec());
    let pair = publish(&run, options(lang), &off, &mut reader, &mut fuel())?;
    Ok((run, pair))
}
fn formula(node: &MathNode) -> Meaning<'_> {
    Formula(
        2,
        MathView::Executed {
            tree: node,
            source: None,
        },
        O,
    )
}
fn math(body: Vec<MathNode>) -> MathNode {
    MathNode::Math {
        display: Display::Inline,
        body,
    }
}
fn body(pair: &Pair) -> &str {
    pair.projection.html.split_once("<body>").unwrap().1
}
fn visible(html: &str) -> String {
    let mut inside = false;
    html.chars()
        .filter(|&c| match c {
            '<' => {
                inside = true;
                false
            }
            '>' => {
                inside = false;
                false
            }
            _ => !inside,
        })
        .collect()
}
fn bcf(keys: &[&str]) -> String {
    let keys: String = keys
        .iter()
        .map(|k| format!("<bcf:citekey>{k}</bcf:citekey>"))
        .collect();
    format!(
        r#"<bcf:controlfile xmlns:bcf="https://sourceforge.net/projects/biblatex"><bcf:bibdata section="0"><bcf:datasource>r.bib</bcf:datasource></bcf:bibdata><bcf:sortingtemplate name="nty"/><bcf:section number="0">{keys}</bcf:section></bcf:controlfile>"#
    )
}
fn bbl(key: &str, bib: &str) -> Result<weavon_bst::Output> {
    biblatex(&bcf(&[key]), &files(&[("r.bib", bib)]), &mut fuel())
}
const AUX: &str = r"\citation{ada}\bibstyle{plain}\bibdata{refs}";
const BIB: &str = "@book{ada,author={Ada Lovelace},title={Notes},publisher={Press},year={1843}}";

#[test]
fn control_the_harness_publishes_words_formulas_and_databases() {
    let x = math(vec![MathNode::mi("x")]);
    let words = [DOC, Word(3, "Body", O), Close(1)];
    publish_page(&words, &[paint(3, 10., 20., "Body")], &[3], "en").unwrap();
    let mut p = paint(2, 10., 5., &x.to_mathml());
    p.alt = Some("x".into());
    publish_page(&[DOC, formula(&x), Close(1)], &[p], &[2], "en").unwrap();
    let note = [
        DOC,
        Open(4, Role::Paragraph, O),
        Word(3, "w", O),
        Close(4),
        Open(5, Role::Footnote, O),
        Word(6, "n", O),
        Close(5),
        Close(1),
    ];
    publish_page(
        &note,
        &[paint(3, 10., 5., "w"), paint(6, 20., 5., "n")],
        &[3, 6],
        "en",
    )
    .unwrap();
    let mut j = job();
    j.files.insert("refs.bib".into(), BIB.into());
    assert_eq!(
        converge(&j, &[DOC, Close(1)], &[("article.aux", AUX)])
            .unwrap()
            .passes(),
        2
    );
    assert_eq!(
        bbl("a", "@book{a,author={Doe, Jane},title={T}}")
            .unwrap()
            .entries,
        1
    );
}

#[test]
fn f01_page_number_and_rule_publish_without_becoming_body_text() {
    let mut failures = vec![];
    let folio = [
        DOC,
        Word(3, "Body", O),
        Open(4, Role::Box, O),
        Word(5, "1", O),
        Close(4),
        Close(1),
    ];
    let discarded = [&folio[..5], &[Discard(4), Close(1)]].concat();
    let plain = [DOC, Word(3, "Body", O), Close(1)];
    let clean = [
        (&plain[..], Footer),
        (&plain, Header),
        (&folio, Content),
        (&folio, PaginationRepeat),
        (&folio, HyphenationPresentation),
        (&discarded, Content),
        (&discarded, PaginationRepeat),
    ]
    .into_iter()
    .any(|(events, kind)| {
        let number = Paint {
            kind,
            ..paint(5, 300., 5., "1")
        };
        publish_page(events, &[paint(3, 10., 20., "Body"), number], &[3, 5], "en")
            .is_ok_and(|(_, p)| visible(body(&p)) == "Body")
    });
    if !clean {
        failures.push("page number");
    }
    let rule = [Content, PaginationRepeat, HyphenationPresentation, Artifact]
        .into_iter()
        .any(|kind| {
            [1, 3].into_iter().any(|id| {
                let text = if kind == Artifact { "" } else { "Body" };
                let line = Paint {
                    kind,
                    rule: true,
                    ..paint(id, 10., 100., text)
                };
                publish_page(
                    &[DOC, Word(3, "Body", O), Close(1)],
                    &[paint(3, 10., 20., "Body"), line],
                    &[3],
                    "en",
                )
                .is_ok()
            })
        });
    if !rule {
        failures.push("rule");
    }
    assert!(failures.is_empty(), "no placement publishes: {failures:?}");
}

#[test]
fn f02_a_submission_that_ships_its_bbl_converges() {
    let mut j = job();
    j.files.insert(
        "article.bbl".into(),
        r"\begin{thebibliography}{1}\end{thebibliography}".into(),
    );
    assert_eq!(
        converge(&j, &[DOC, Close(1)], &[]).map(|r| r.passes()),
        Ok(1)
    );
}

#[test]
fn f03_html_text_has_no_space_that_the_pdf_does_not_have() {
    let x = math(vec![MathNode::mi("x")]);
    let events = [
        DOC,
        Word(3, "Let", O),
        formula(&x),
        Word(4, ",", O),
        Join(4),
        Close(1),
    ];
    let f = Paint {
        alt: Some("x".into()),
        ..paint(2, 30., 5., &x.to_mathml())
    };
    let paints = [paint(3, 10., 15., "Let"), f, paint(4, 35., 2., ",")];
    let (_, p) = publish_page(&events, &paints, &[3, 2, 4], "en").unwrap();
    assert_eq!(visible(body(&p)), "Let x,");
}

#[test]
fn f04_a_formula_painted_as_two_runs_publishes() {
    let f = math(vec![
        MathNode::mi("a"),
        MathNode::mo("="),
        MathNode::mi("b"),
    ]);
    let half = |s: &str, x| Paint {
        alt: Some("a equals b".into()),
        ..paint(2, x, 5., s)
    };
    let whole = f.to_mathml();
    let tries = [
        [whole.as_str(), &whole],
        ["a=", "b"],
        ["<mi>a</mi><mo>=</mo>", "<mi>b</mi>"],
    ];
    let got = tries.map(|[l, r]| {
        publish_page(
            &[DOC, formula(&f), Close(1)],
            &[half(l, 500.), half(r, 72.)],
            &[2],
            "en",
        )
        .map(|_| ())
    });
    assert!(got.iter().any(|r| r.is_ok()), "{got:?}");
}

#[test]
fn f05_a_three_decimal_pdf_coordinate_can_match_the_tap() {
    let near = (72.27 * SCALE as f64) as i64;
    let got: Vec<_> = (near - 2..=near + 2)
        .map(|n| {
            let p = Paint {
                units: Some(n),
                ..paint(3, 72.27, 20., "Body")
            };
            publish_page(&[DOC, Word(3, "Body", O), Close(1)], &[p], &[3], "en").map(|_| ())
        })
        .collect();
    assert!(got.iter().any(|r| r.is_ok()), "x = 72.27: {got:?}");
}

#[test]
fn f06_ordinary_latex_nesting_projects() {
    use Role::*;
    let x = math(vec![MathNode::mi("x")]);
    let note = [
        Word(3, "w", O),
        Open(5, Footnote, O),
        Word(6, "n", O),
        Close(5),
    ];
    let in_group = |role, inner: &[Meaning<'static>]| {
        [&[DOC, Open(4, role, O)], inner, &[Close(4), Close(1)]].concat()
    };
    let boxed = [
        Word(3, "w", O),
        Open(5, Role::Box, O),
        Word(6, "n", O),
        Close(5),
    ];
    let caption = [
        Open(5, Caption, O),
        Word(3, "w", O),
        Close(5),
        Open(7, Paragraph, O),
        Word(6, "n", O),
        Close(7),
    ];
    let equation = [
        DOC,
        Open(4, Paragraph, O),
        Word(3, "w", O),
        Open(5, Equation, O),
        formula(&x),
        Close(5),
        Close(4),
        Close(1),
    ];
    let words = [paint(3, 10., 5., "w"), paint(6, 20., 5., "n")];
    let shown = [
        paint(3, 10., 5., "w"),
        Paint {
            alt: Some("x".into()),
            ..paint(2, 20., 5., &x.to_mathml())
        },
    ];
    let refused: Vec<_> = [
        (
            "footnote in a paragraph",
            publish_page(&in_group(Paragraph, &note), &words, &[3, 6], "en"),
        ),
        (
            "thanks in an author",
            publish_page(&in_group(Author, &note), &words, &[3, 6], "en"),
        ),
        (
            "mbox in a paragraph",
            publish_page(&in_group(Paragraph, &boxed), &words, &[3, 6], "en"),
        ),
        (
            "caption in a float",
            publish_page(&in_group(Float, &caption), &words, &[3, 6], "en"),
        ),
        (
            "display equation in a paragraph",
            publish_page(&equation, &shown, &[3, 2], "en"),
        ),
    ]
    .into_iter()
    .filter_map(|(name, r)| r.err().map(|e| (name, e)))
    .collect();
    assert!(refused.is_empty(), "{refused:?}");
}

#[test]
fn f07_a_box_in_a_heading_stays_in_the_heading() {
    let events = [
        DOC,
        Open(4, Role::Section(1), O),
        Word(3, "The", O),
        Open(5, Role::Box, O),
        Word(6, "K-means", O),
        Close(5),
        Word(7, "method", O),
        Close(4),
        Close(1),
    ];
    let paints = [
        paint(3, 10., 5., "The"),
        paint(6, 20., 5., "K-means"),
        paint(7, 30., 5., "method"),
    ];
    let (_, p) = publish_page(&events, &paints, &[3, 6, 7], "en").unwrap();
    let owners = String::from_utf8(p.owner_inventory.clone()).unwrap();
    assert_eq!(owners.matches("\theading\n").count(), 3);
    let heading = body(&p)
        .split_once("<h1>")
        .unwrap()
        .1
        .split_once("</h1>")
        .unwrap()
        .0;
    assert_eq!(visible(heading), "The K-means method");
}

#[test]
fn f08_a_figure_has_visible_content() {
    let events = [
        DOC,
        Open(2, Role::Figure, O),
        FigureAlt(2, ALT, O),
        FigureImage(2, "square.png", PNG),
        Close(2),
        Close(1),
    ];
    let p = Paint {
        alt: Some(ALT.into()),
        rule: true,
        ..paint(2, 10., 36., ALT)
    };
    let (_, p) = publish_page(&events, &[p], &[2], "en").unwrap();
    let html = body(&p);
    assert!(
        ["<img", "<svg", "<object", "<picture"]
            .iter()
            .any(|t| html.contains(t))
            || !visible(html).is_empty(),
        "{html}"
    );
}

#[test]
fn f09_biblatex_reports_each_field_that_it_drops() {
    let silent: Vec<_> = [
        ("crossref parent", "@inproceedings{a,author={Doe, Jane},title={T},crossref={p}} @proceedings{p,title={Proc},year={2001}}", "2001"),
        ("date", "@online{a,title={T},date={2020-05-01}}", "2020"),
        ("journaltitle", "@article{a,title={T},journaltitle={Nature}}", "Nature"),
        ("url", "@online{a,title={T},url={https://example.org}}", "example.org"),
        ("undefined macro", "@article{a,title={T},journal=jacm}", "jacm"),
        ("second entry with one key", "@book{a,title={T}} @book{a,title={Other}}", "Other"),
    ]
    .into_iter()
    .filter(|(_, bib, value)| bbl("a", bib).is_ok_and(|o| !o.bbl.contains(value) && o.warnings.is_empty()))
    .map(|x| x.0)
    .collect();
    let people = bbl("a", "@book{a,author={Knuth, Donald and others},title={T}}")
        .unwrap()
        .bbl;
    assert!(
        silent.is_empty() && !people.contains("family={others}"),
        "dropped with no warning: {silent:?}\n{people}"
    );
}

struct Public(Vec<Vec<u8>>);
impl weavon_proof_check::Pins for Public {
    fn load(
        &mut self,
        role: &str,
        id: &str,
        digest: Digest32,
        f: &mut Fuel,
    ) -> weavon_proof_check::R<weavon_base::BoundedBuf> {
        let Some(bytes) = self.0.iter().find(|b| Sha256::digest(b) == digest) else {
            println!("no published bytes for {role}/{id}");
            return Err(weavon_proof_check::Error::Evidence);
        };
        let mut out = weavon_base::BoundedBuf::new();
        out.extend_from_slice(bytes, f)?;
        Ok(out)
    }
    fn observe(
        &mut self,
        _: &str,
        _: Digest32,
        f: &mut Fuel,
    ) -> weavon_proof_check::R<weavon_base::BoundedBuf> {
        let mut out = weavon_base::BoundedBuf::new();
        out.extend_from_slice(
            br#"[{"disposition":"covered","item_id":"word-3","owner_or_reason":"t3"}]"#,
            f,
        )?;
        Ok(out)
    }
}
#[test]
fn f10_the_published_files_replay_the_certificate() {
    let (run, p) = publish_page(
        &[DOC, Word(3, "Body", O), Close(1)],
        &[paint(3, 10., 20., "Body")],
        &[3],
        "en",
    )
    .unwrap();
    let (f, map) = (&mut fuel(), &p.projection.map);
    let mut known = vec![
        run.pdf().to_vec(),
        p.projection.html.clone().into_bytes(),
        p.projection.catalog_bytes(f).unwrap(),
        map.bytes(f).unwrap(),
        map.placement_bytes(f).unwrap(),
        p.manifest.bytes(f).unwrap(),
        p.page_diff.clone().into_bytes(),
        p.owner_inventory.clone(),
        p.word_population.clone(),
        p.formula_population.clone(),
        p.words.clone(),
        p.formulas.clone(),
        p.execution.clone(),
        p.sources.clone(),
        POLICY.to_vec(),
    ];
    known.extend(job().files.into_values().map(String::into_bytes));
    let got = weavon_proof_check::coverage::credit(&p.words, &mut Public(known), f);
    assert_eq!(got, Ok(weavon_proof_check::wire::CheckerResult::Verified));
}

#[test]
fn f11_an_origin_can_name_a_package_file_and_the_generated_bbl() {
    let data =
        br"\def\coloneqq{\vcentcolon\mathrel{\mkern-1.2mu}=} % padded past every job file".to_vec();
    let size = data.len() as u64;
    let mut j = job();
    j.resources.members.insert(
        "mathtools.sty".into(),
        Member {
            work: "mathtools".into(),
            version: "1".into(),
            origin: "CTAN".into(),
            notice: "n".into(),
            licence: Licence::Permissive,
            review: "r".into(),
            dependencies: Default::default(),
            digest: Sha256::digest(&data),
            data,
        },
    );
    j.resources.trusted_manifest = Some(j.resources.manifest(&mut fuel()).unwrap());
    let reach = |job: &Job, writes: &[(&str, &str)], hi| {
        (0..64).any(|file| {
            converge(
                job,
                &[
                    DOC,
                    Word(
                        3,
                        "x",
                        Origin {
                            file,
                            lo: 0,
                            hi,
                            caller: None,
                        },
                    ),
                    Close(1),
                ],
                writes,
            )
            .is_ok()
        })
    };
    let package = reach(&j, &[], size);
    let mut j = job();
    j.files.insert("refs.bib".into(), BIB.into());
    let writes = [("article.aux", AUX)];
    let size = converge(&j, &[DOC, Close(1)], &writes)
        .unwrap()
        .auxiliary()
        .files["article.bbl"]
        .len() as u64;
    let generated = reach(&j, &writes, size);
    assert_eq!(
        (package, generated),
        (true, true),
        "(package file, generated bbl)"
    );
}

#[test]
fn f12_publish_refuses_a_tap_that_changed_the_pdf() {
    let body = paint(3, 10., 20., "Body");
    let ship = Ship(
        Some(3),
        1,
        Placement {
            atom_id: "a_0",
            x: 10 * SCALE,
            y: 700 * SCALE,
            w: 20 * SCALE,
            h: 10 * SCALE,
            transform: IDENTITY,
            sequence: 0,
            kind: Content,
            copy: None,
            text: "Body",
        },
    );
    let mut host = Host {
        events: vec![DOC, Word(3, "Body", O), Close(1), ship],
        writes: Files::new(),
        drifts: true,
    };
    let run = converge_job(&job(), &mut host, &mut fuel()).unwrap();
    let off = tap_off(&job(), &run, &mut host, &mut fuel()).unwrap();
    assert_ne!(off.pdf(), run.pdf());
    let got = publish(
        &run,
        options("en"),
        &off,
        &mut Reader(vec![body], vec![3]),
        &mut fuel(),
    );
    assert!(got.is_err(), "certified a tap that moved the PDF");
}

#[test]
fn f13_a_backlink_is_valid_where_it_is_placed() {
    use Role::*;
    let link = [
        DOC,
        Open(4, Paragraph, O),
        Word(3, "1", O),
        Reference(3, "k"),
        Close(4),
    ];
    let item = [
        &link[..],
        &[
            Open(5, OrderedList, O),
            Open(6, ListItem, O),
            Label(6, "k"),
            Word(7, "i", O),
            Close(6),
            Close(5),
            Close(1),
        ],
    ]
    .concat();
    let caption = [
        &link[..],
        &[
            Open(5, Table, O),
            Open(6, Caption, O),
            Label(6, "k"),
            Word(7, "i", O),
            Close(6),
            Close(5),
            Close(1),
        ],
    ]
    .concat();
    let bad: Vec<_> = [("</li><a", item), ("</caption><a", caption)]
        .into_iter()
        .filter(|(bad, events)| {
            let (_, p) = publish_page(
                events,
                &[paint(3, 10., 5., "1"), paint(7, 20., 5., "i")],
                &[3, 7],
                "en",
            )
            .unwrap();
            body(&p).contains(bad)
        })
        .map(|x| x.0)
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn f14_english_speech_in_an_arabic_page_names_its_language() {
    let f = math(vec![MathNode::Msqrt(vec![MathNode::mi("x")])]);
    let p = Paint {
        alt: Some("square root of x".into()),
        ..paint(2, 10., 5., &f.to_mathml())
    };
    let (_, p) = publish_page(&[DOC, formula(&f), Close(1)], &[p], &[2], "ar").unwrap();
    let html = body(&p);
    assert!(
        !html.contains("aria-label=\"square root of x\"") || html.contains("lang=\"en\""),
        "{html}"
    );
}

#[test]
fn f15_a_database_written_by_the_job_is_found() {
    let got = converge(
        &job(),
        &[DOC, Close(1)],
        &[("article.aux", AUX), ("refs.bib", BIB)],
    )
    .map(|r| r.passes());
    assert_eq!(got, Ok(2));
}

#[test]
fn f16_a_toc_line_that_mentions_input_is_not_a_command() {
    let mut j = job();
    j.files.insert("refs.bib".into(), BIB.into());
    let aux = format!(
        "\\@writefile{{toc}}{{\\contentsline {{section}}{{The \\input primitive}}{{1}}{{}}}}\n{AUX}\n"
    );
    assert_eq!(
        weavon_bst::parse_aux(&aux, &mut fuel())
            .unwrap()
            .citations
            .len(),
        1
    );
    assert_eq!(
        converge(&j, &[DOC, Close(1)], &[("article.aux", &aux)]).map(|r| r.passes()),
        Ok(2)
    );
}

#[test]
fn f17_a_local_plain_bst_wins_over_the_built_in_style() {
    let style = r#"ENTRY{year}{}{} READ FUNCTION{e}{"LOCAL " cite$ * write$ newline$} ITERATE{e}"#;
    let render = |name: &str| {
        let aux = files(&[("a.aux", &AUX.replace("plain", name))]);
        let files = files(&[("refs.bib", BIB), (&format!("{name}.bst"), style)]);
        bibtex("a.aux", &aux, &files, &mut fuel())
            .unwrap()
            .unwrap()
            .bbl
    };
    assert_eq!(render("mine"), "LOCAL ada\n");
    assert_eq!(render("plain"), "LOCAL ada\n");
}

#[test]
fn f18_biblatex_accepts_ordinary_keys_and_literals() {
    let refused: Vec<_> = [
        ("doe_title_1999", "@book{doe_title_1999,title={T}}"),
        (
            "a",
            "@incollection{a,title={T},doi={10.1007/978-3-540-1_7}}",
        ),
        ("a", "@book{a,title={The {DNA} story}}"),
        ("a", r#"@book{a,title={T},author={G{\"o}del, Kurt}}"#),
    ]
    .into_iter()
    .filter(|(key, bib)| bbl(key, bib).is_err())
    .map(|x| x.1)
    .collect();
    assert!(refused.is_empty(), "{refused:#?}");
}

#[test]
fn f19_one_word_can_cite_two_entries() {
    use Role::*;
    let events = [
        DOC,
        Open(4, Paragraph, O),
        Word(3, "[1-3]", O),
        Citation(3, "a"),
        Citation(3, "b"),
        Close(4),
        Open(5, Bibliography, O),
        Open(6, BibItem, O),
        Label(6, "a"),
        Word(7, "A", O),
        Close(6),
        Open(8, BibItem, O),
        Label(8, "b"),
        Word(9, "B", O),
        Close(8),
        Close(5),
        Close(1),
    ];
    let paints = [
        paint(3, 10., 5., "[1-3]"),
        paint(7, 20., 5., "A"),
        paint(9, 30., 5., "B"),
    ];
    assert_eq!(
        publish_page(&events, &paints, &[3, 7, 9], "en").map(|_| ()),
        Ok(())
    );
}

#[test]
fn f20_a_discarded_word_takes_its_reference_and_origins_with_it() {
    let refused: Vec<_> = [Reference(5, "k"), AdditionalOrigin(5, O)]
        .into_iter()
        .filter_map(|bound| {
            let events = [
                DOC,
                Word(3, "Body", O),
                Word(5, "gone", O),
                bound,
                Discard(5),
                Close(1),
            ];
            publish_page(&events, &[paint(3, 10., 20., "Body")], &[3], "en")
                .err()
                .map(|e| (format!("{bound:?}"), e))
        })
        .collect();
    assert!(refused.is_empty(), "{refused:?}");
}
