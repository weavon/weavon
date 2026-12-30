#[path = "../fixtures/article.rs"]
mod article;
#[path = "../fixtures/page.rs"]
mod page;
use article::{Article, fuel, job, options, pair};
use page::FixtureReader;
use weavon_page_diff as pd;
use weavon_proof_check::wire::{CheckerResult, replay_certificate};
use weavon_tex_semantic::{
    alignment::{PdfPage, PdfReader, publish, verify},
    html::{Direction, project},
    origins::{Licence, Member, Origin},
    tap::*,
    *,
};

#[test]
fn article_preserves_executed_order_maps_and_whole_output() {
    let mut f = fuel();
    let (run, _, p) = pair(true, &mut f).unwrap();
    assert_eq!(run.passes(), 2);
    assert!(run.warnings().is_empty());
    assert!(run.auxiliary().files["article.bbl"].contains(r"\bibitem{ada}"));
    assert_eq!(p.word_population,br#"["word-10","word-11","word-12","word-13","word-14","word-18","word-22","word-26","word-30","word-34","word-36","word-39"]"#);
    assert_eq!(
        p.formula_population,
        br#"["formula-15","formula-16","formula-17"]"#
    );
    let html = &p.projection.html;
    for expected in [
        "<html lang=\"en\" dir=\"ltr\">",
        "<h1><span id=\"t10\">A&amp;B</span></h1>",
        "column-count:2",
        "<ul ",
        "<li ",
        "<thead ",
        "<th id=\"g25\" scope=\"col\">",
        "<caption ",
        "<figcaption ",
        "<img id=\"t32\" src=\"square.svg\" alt=\"Blue &lt;square&gt; &amp; outline\"/>",
        "href=\"#g2\"",
        "href=\"#g38\"",
        "role=\"doc-footnote\"",
        "href=\"#t14\"",
        "<mfrac>",
        "<msqrt>",
        "<msup>",
        "<msub>",
        "<mover ",
        "<mo>arg max</mo>",
        "<mtable>",
        "<munderover>",
        "<mtext>",
        "aria-label=\"fraction with numerator square root of x squared",
        "display=\"inline\"",
        "display=\"block\"",
    ] {
        assert!(html.contains(expected), "{expected}");
    }
    assert!(!html.contains("provisional") && !html.contains("discarded"));
    assert_eq!(
        format!("{:x}", p.manifest.html.digest),
        "299ba82d8d92a8b9399c7040b9d81ad71f5dba22fa164ac404046fd656011802"
    );
    let map = &p.projection.map;
    assert_eq!(
        format!("{:x}", Sha256::digest(&map.bytes(&mut f).unwrap())),
        "76b6c53b70fbf1ea6bc8e7ddd4452dd95566fd35d52ef8f3053183cd39fd57b8"
    );
    assert_eq!(map.sources.frames.len(), 2);
    assert_eq!(map.tokens[&10].origins[0].caller, Some(0));
    assert_eq!(map.tokens[&11].origins.len(), 2);
    assert_eq!(map.tokens[&11].sequences, [2, 3, 4]);
    assert_eq!(map.tokens[&16].raw_math.as_deref(), Some(r"\opt"));
    assert_eq!(map.placements[1].logical, Some(32));
    assert_eq!(
        map.placements[3].kind,
        PlacementKind::HyphenationPresentation
    );
    assert_eq!(map.placements[18].copy, Some(500));
    assert_eq!(map.placements[19].kind, PlacementKind::PaginationRepeat);
    assert!(!map.tokens.contains_key(&41));
    for (&id, t) in &map.tokens {
        assert_eq!(map.by_node[&t.node], id);
        for origin in &t.origins {
            assert!(map.by_origin[origin].contains(&id));
        }
        for &n in &t.sequences {
            let mark = &map.placements[n as usize];
            assert_eq!(map.by_atom[&(mark.page, mark.atom_id.clone())], Some(id));
        }
    }
    assert_eq!(f.depth(), 0);
}

#[test]
fn both_ledgers_pin_the_same_manifest_and_replay() {
    let mut f = fuel();
    let (run, off, p) = pair(true, &mut f).unwrap();
    let digest = format!("{:x}", Sha256::digest(&p.manifest.bytes(&mut f).unwrap()));
    for bytes in [&p.words, &p.formulas] {
        assert_eq!(
            replay_certificate(bytes, &mut f),
            Ok(CheckerResult::Verified)
        );
        let json = std::str::from_utf8(bytes).unwrap();
        assert!(
            json.contains(&digest)
                && json.contains("tex_dual_output_aligned")
                && json.contains("tex_meaning_token")
        );
    }
    assert_eq!(run.pdf(), off.pdf());
    let doc = pd::from_json_verified(p.page_diff.as_bytes(), &mut f).unwrap();
    assert_eq!(doc.redraw_metrics.same_atoms, 20);
    assert_eq!(doc.redraw_metrics.max_shift_pt, 0.);
    assert_eq!(doc.semantic_scores.residual_input_atoms, 0);
    assert_eq!(doc.semantic_scores.residual_reference_atoms, 0);
    assert_eq!(doc.input.digest_sha256, pd::Sha256Hex::of_bytes(off.pdf()));
    assert_eq!(doc.reference.digest_sha256, doc.input.digest_sha256);
    assert_eq!(
        doc.owner_inventory.unwrap().inventory_digest_sha256,
        pd::Sha256Hex::of_bytes(&p.owner_inventory)
    );
    verify(&run, options(), &off, &mut FixtureReader, &p, &mut f).unwrap();
    assert_eq!(f.depth(), 0);
}

#[test]
fn empty_formula_has_no_coverage_credit() {
    let mut f = fuel();
    let (_, _, p) = pair(false, &mut f).unwrap();
    assert_eq!(
        replay_certificate(&p.formulas, &mut f),
        Ok(CheckerResult::Inapplicable)
    );
    assert_eq!(
        replay_certificate(&p.words, &mut f),
        Ok(CheckerResult::Verified)
    );
    assert_eq!(p.formula_population, b"[]");
    assert!(
        std::str::from_utf8(&p.formulas)
            .unwrap()
            .contains("empty_population")
    );
}

#[test]
fn refuses_altered_text_order_speech_mapping_and_certificate() {
    let (run, off, p) = pair(true, &mut fuel()).unwrap();
    for change in 0..10 {
        let mut q = p.clone();
        let html = &mut q.projection.html;
        match change {
            0 => *html = html.replace("office", "other"),
            1 => *html = html.replace("<msup>", "<msub>"),
            2 => {
                *html = html
                    .replace("t11", "tmp")
                    .replace("t12", "t11")
                    .replace("tmp", "t12")
            }
            3 => *html = html.replace("square root of", "cube root of"),
            4 => *html = html.replace("</body>", "<span>invented</span></body>"),
            5 => q.projection.map.placements[0].logical = Some(32),
            6 => q.formulas[20] ^= 1,
            7 => {
                q.words = String::from_utf8(q.words)
                    .unwrap()
                    .replace("\"covered\":12", "\"covered\":11")
                    .into_bytes()
            }
            8 => q.projection.mathml.clear(),
            _ => q.page_diff.push(' '),
        }
        let mut f = fuel();
        assert_eq!(
            verify(&run, options(), &off, &mut FixtureReader, &q, &mut f),
            Err(Error::Alignment)
        );
        if change == 7 {
            assert_eq!(
                replay_certificate(&q.words, &mut f),
                Ok(CheckerResult::Rejected)
            );
        }
        assert_eq!(f.depth(), 0);
    }
}

struct Altered(u8);
impl PdfReader for Altered {
    fn read(&mut self, pdf: &[u8], f: &mut Fuel) -> Result<Vec<PdfPage>> {
        let mut pages = FixtureReader.read(pdf, f)?;
        let m = &mut pages[0].marks;
        match self.0 {
            0 => m[8].actual = m[9].actual.clone(),
            1 => m[0].order = Some(1),
            2 => {
                m.pop();
            }
            3 => m[16].logical = Some(18),
            4 => m[1].alternative = None,
            5 => m[18].copy = None,
            6 => m.swap(2, 3),
            7 => m[9].alternative = Some("wrong".into()),
            8 => {
                if let pd::PageAtom::GlyphRun { text, .. } = &mut m[0].atom {
                    text.push('x');
                }
            }
            _ => {}
        }
        Ok(pages)
    }
    fn render_owner(
        &mut self,
        pdf: &[u8],
        sequence: u64,
        f: &mut Fuel,
    ) -> pd::Result<pd::PageAtom> {
        FixtureReader.render_owner(pdf, if self.0 == 9 { 0 } else { sequence }, f)
    }
}

#[test]
fn independently_reopened_paint_and_owners_must_match() {
    let (run, off, _) = pair(true, &mut fuel()).unwrap();
    for change in 0..10 {
        assert!(
            publish(&run, options(), &off, &mut Altered(change), &mut fuel()).is_err(),
            "mutation {change}"
        );
    }
    let mut article = Article { math: true };
    let mut shift = |job: &Job, previous: &Auxiliary, p: &mut Pass<'_>| {
        let mut output = article.run(job, previous, p)?;
        output.pdf.push(b' ');
        Ok(output)
    };
    let shifted = tap_off(&job(), &run, &mut Runner(&mut shift), &mut fuel()).unwrap();
    assert_eq!(
        publish(&run, options(), &shifted, &mut FixtureReader, &mut fuel()).unwrap_err(),
        Error::Drift
    );
}

struct Runner<F>(F);
impl<F: FnMut(&Job, &Auxiliary, &mut Pass<'_>) -> Result<PassOutput>> TeXPassRunner for Runner<F> {
    fn run(&mut self, job: &Job, previous: &Auxiliary, p: &mut Pass<'_>) -> Result<PassOutput> {
        (self.0)(job, previous, p)
    }
}

struct Script<F>(F);
impl<F: FnMut(&mut Pass<'_>, &Auxiliary) -> Result<Auxiliary>> TeXPassRunner for Script<F> {
    fn run(&mut self, _: &Job, previous: &Auxiliary, p: &mut Pass<'_>) -> Result<PassOutput> {
        Ok(PassOutput {
            pdf: b"%PDF-1.7\n".to_vec(),
            writes: (self.0)(p, previous)?,
        })
    }
}

fn scripted(events: &[Meaning<'_>], f: &mut Fuel) -> Result<Converged> {
    converge_job(
        &job(),
        &mut Script(|p: &mut Pass<'_>, _: &Auxiliary| {
            for e in events {
                p.emit(*e)?;
            }
            Ok(Auxiliary::default())
        }),
        f,
    )
}

fn untapped(run: &Converged) -> TapOff {
    let mut script = Script(|_: &mut Pass<'_>, _: &Auxiliary| Ok(Auxiliary::default()));
    tap_off(&job(), run, &mut script, &mut fuel()).unwrap()
}

const O: Origin = Origin {
    file: 0,
    lo: 0,
    hi: 1,
    caller: None,
};
use Meaning::*;

#[test]
fn mismatched_groups_abort_even_if_the_runner_swallows_the_error() {
    let mut f = fuel();
    let result = converge_job(
        &job(),
        &mut Script(|p: &mut Pass<'_>, _: &Auxiliary| {
            p.emit(Open(1, Role::Document, O))?;
            assert_eq!(p.emit(Close(2)), Err(TapError::UnbalancedGroup));
            assert_eq!(p.emit(Close(1)), Err(TapError::UnbalancedGroup));
            Ok(Auxiliary::default())
        }),
        &mut f,
    );
    assert_eq!(result.unwrap_err(), Error::UnbalancedGroup);
    assert_eq!(
        scripted(&[Open(1, Role::Document, O)], &mut f).unwrap_err(),
        Error::UnbalancedGroup
    );
    assert_eq!(f.depth(), 0);
}

#[test]
fn invalid_origins_and_duplicate_ids_fail_at_capture() {
    for o in [
        Origin { file: 5, ..O },
        Origin { hi: u64::MAX, ..O },
        Origin {
            caller: Some(0),
            ..O
        },
        Origin { lo: 3, ..O },
    ] {
        assert_eq!(
            scripted(&[Word(1, "x", o)], &mut fuel()).unwrap_err(),
            Error::Origin
        );
    }
    assert_eq!(
        scripted(&[Word(1, "x", O), Word(1, "y", O)], &mut fuel()).unwrap_err(),
        Error::Duplicate
    );
}

#[test]
fn refuses_missing_or_unauthorized_alt_and_preserves_unknown_math() {
    let root = Open(1, Role::Document, O);
    let figure = Open(2, Role::Figure, O);
    let run = scripted(&[root, figure, Close(2), Close(1)], &mut fuel()).unwrap();
    assert_eq!(
        project(&run, options(), &mut fuel()).unwrap_err(),
        Error::MissingAlt(2)
    );
    assert_eq!(
        scripted(&[root, figure, FigureAlt(2, "fake", O)], &mut fuel()).unwrap_err(),
        Error::MissingAlt(2)
    );
    let outline = Sha256::digest(b"exact outlines");
    let source = r"\unmapped{x} ";
    for v in [
        MathView::Unresolved {
            reason: "custom noad",
            source,
            outline,
        },
        MathView::Boxed {
            version: 2,
            display: Display::Inline,
            source,
            outline,
        },
    ] {
        let run = scripted(&[root, Formula(2, v, O), Close(1)], &mut fuel()).unwrap();
        assert!(
            matches!(publish(&run,options(),&untapped(&run),&mut FixtureReader,&mut fuel()),Err(Error::Unresolved{id:2,source:s,outline:d,..}) if s==source && d==outline)
        );
    }
}

fn ship(id: u64, sequence: u64, kind: PlacementKind) -> Meaning<'static> {
    Ship(
        Some(id),
        1,
        Placement {
            atom_id: "a_1",
            x: 0,
            y: 0,
            w: SCALE,
            h: SCALE,
            transform: IDENTITY,
            sequence,
            kind,
            copy: None,
            text: "x",
        },
    )
}

#[test]
fn discarded_and_repeat_only_tokens_never_gain_credit() {
    let root = Open(1, Role::Document, O);
    let w = Word(2, "x", O);
    let mark = ship(2, 0, PlacementKind::Content);
    assert_eq!(
        scripted(&[root, w, Discard(2), mark], &mut fuel()).unwrap_err(),
        Error::Placement
    );
    for events in [
        vec![root, w, mark, Discard(2), Close(1)],
        vec![
            root,
            w,
            ship(2, 0, PlacementKind::PaginationRepeat),
            Close(1),
        ],
        vec![root, w, Close(1)],
        vec![
            root,
            Open(3, Role::Box, O),
            w,
            Close(3),
            Discard(3),
            Close(1),
            mark,
        ],
    ] {
        let run = scripted(&events, &mut fuel()).unwrap();
        assert_eq!(
            project(&run, options(), &mut fuel()).unwrap_err(),
            Error::Placement
        );
    }
}

#[test]
fn repeated_nonstable_state_and_pass_cap_refuse_the_job() {
    let mut f = fuel();
    for cycle in [true, false] {
        let mut n = 0;
        let mut script = Script(|_: &mut Pass<'_>, _: &Auxiliary| {
            n += 1;
            let value = if cycle { n % 2 } else { n };
            Ok(Auxiliary {
                page_refs: [("x".into(), value.to_string())].into(),
                ..Default::default()
            })
        });
        assert_eq!(
            converge_job(&job(), &mut script, &mut f).unwrap_err(),
            if cycle {
                Error::Cycle
            } else {
                Error::NonConvergent
            }
        );
        assert_eq!(n, if cycle { 3 } else { 4 });
        assert_eq!(f.depth(), 0);
    }
}

#[test]
fn bcf_regenerates_virtual_bbl_without_a_vm_pass() {
    let mut job = job();
    job.files.insert(
        "references.bib".into(),
        include_str!("../fixtures/references.bib").into(),
    );
    let mut script = Script(|_: &mut Pass<'_>, previous: &Auxiliary| {
        if let Some(bbl) = previous.files.get("article.bbl") {
            assert_eq!(bbl, include_str!("../fixtures/references.bbl"));
        }
        Ok(Auxiliary {
            files: [
                (
                    "article.bcf".into(),
                    include_str!("../fixtures/references.bcf").into(),
                ),
                ("article.aux".into(), r"\bibstyle{invalid}".into()),
            ]
            .into(),
            ..Default::default()
        })
    });
    let run = converge_job(&job, &mut script, &mut fuel()).unwrap();
    assert_eq!(run.passes(), 2);
    assert_eq!(
        run.auxiliary().files["article.bbl"],
        include_str!("../fixtures/references.bbl")
    );
}

#[test]
fn pinned_resources_reject_unreviewed_absent_changed_and_unlicensed_data() {
    for licence in [Licence::Permissive, Licence::ReviewedLppl13c] {
        let mut job = job();
        let pack = &mut job.resources;
        pack.required_works.insert("example".into());
        assert_eq!(pack.validate(&mut fuel()), Err(Error::Resource));
        let data = b"fixture".to_vec();
        pack.members.insert(
            "example.sty".into(),
            Member {
                work: "example".into(),
                version: "1".into(),
                origin: "fixture".into(),
                notice: "licence text".into(),
                licence,
                review: "review receipt".into(),
                dependencies: Default::default(),
                digest: Sha256::digest(&data),
                data,
            },
        );
        assert_eq!(pack.validate(&mut fuel()), Err(Error::Resource));
        pack.trusted_manifest = Some(pack.manifest(&mut fuel()).unwrap());
        pack.validate(&mut fuel()).unwrap();
        pack.members.get_mut("example.sty").unwrap().data.push(0);
        assert_eq!(pack.validate(&mut fuel()), Err(Error::Resource));
        let m = pack.members.get_mut("example.sty").unwrap();
        m.data.pop();
        m.dependencies.insert("absent".into());
        pack.trusted_manifest = Some(pack.manifest(&mut fuel()).unwrap());
        assert_eq!(pack.validate(&mut fuel()), Err(Error::Resource));
        pack.members.get_mut("example.sty").unwrap().notice.clear();
        assert_eq!(
            converge_job(&job, &mut Article { math: true }, &mut fuel()).unwrap_err(),
            Error::Resource
        );
    }
}

#[test]
fn low_budgets_restore_the_callers_depth() {
    let (run, off, _) = pair(true, &mut fuel()).unwrap();
    for (b, s, d) in [
        (0, 100_000, 12),
        (65536, 0, 12),
        (1 << 28, 100_000_000, 3),
        (2_000_000, 2_000_000, 128),
    ] {
        let mut f = Fuel::new(b, s, d);
        f.enter().unwrap();
        assert!(matches!(
            publish(&run, options(), &off, &mut FixtureReader, &mut f),
            Err(Error::Budget(_))
        ));
        assert_eq!(f.depth(), 1);
    }
    let mut f = Fuel::new(10_000_000, 10_000_000, 4);
    assert_eq!(
        converge_job(&job(), &mut Article { math: true }, &mut f).unwrap_err(),
        Error::Budget(BudgetError::DepthExceeded)
    );
    assert_eq!(f.depth(), 0);
}

#[test]
fn nested_headings_direction_and_non_text_input_controls() {
    let run = scripted(
        &[
            Open(1, Role::Document, O),
            Open(2, Role::Section(1), O),
            Open(3, Role::Section(2), O),
            Close(3),
            Close(2),
            Close(1),
        ],
        &mut fuel(),
    )
    .unwrap();
    let mut opts = options();
    opts.language = "ar";
    opts.direction = Direction::Rtl;
    let html = project(&run, opts, &mut fuel()).unwrap().html;
    assert!(html.contains("lang=\"ar\" dir=\"rtl\""));
    assert!(html.contains("<h1></h1><section id=\"g3\"><h2></h2>"));
    opts.language = "en\" bad";
    assert!(project(&run, opts, &mut fuel()).is_err());
}

#[test]
fn a_copy_cannot_reuse_a_discarded_box_id() {
    let Ship(_, _, mut placement) = ship(2, 1, PlacementKind::Content) else {
        unreachable!()
    };
    placement.copy = Some(3);
    placement.atom_id = "a_2";
    let events = [
        Open(1, Role::Document, O),
        Word(2, "x", O),
        Open(3, Role::Box, O),
        Close(3),
        Discard(3),
        Close(1),
        ship(2, 0, PlacementKind::Content),
        Ship(Some(2), 1, placement),
    ];
    let check = scripted(&events, &mut fuel())
        .and_then(|run| project(&run, options(), &mut fuel()).map(|_| ()));
    assert_eq!(check, Err(Error::Placement));
}

#[test]
fn article_math_origins_select_the_exact_source_bytes() {
    let (_, _, p) = pair(true, &mut fuel()).unwrap();
    let j = job();
    for id in [15, 16, 17] {
        let token = &p.projection.map.tokens[&id];
        let o = token.origins[0];
        let source = &j.files[&p.projection.map.sources.files[&o.file].path];
        assert_eq!(
            Some(&source[o.lo as usize..o.hi as usize]),
            token.raw_math.as_deref()
        );
    }
}
