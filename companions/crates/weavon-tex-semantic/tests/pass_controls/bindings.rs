use super::*;
use weavon_accessible_math::speech::{MathSpeechEngine, SpeechError};

const AUX: &str = r"\citation{ada}\bibstyle{plain}\bibdata{refs}";
const BIB: &str = "@book{ada,author={Ada Lovelace},title={Notes},publisher={Press},year={1843}}";

/// Converges a job with the given files and returns the bibliography that it used.
fn bibliography(given: &[(&str, &str)], writes: &[(&str, &str)]) -> Result<Converged> {
    let mut job = job();
    job.files.extend(files(given));
    let mut host = Host {
        events: &[DOC, Word(3, "Body", O), END],
        marks: &[text(3, 0, 72., "Body")],
        writes: files(writes),
    };
    converge_job(&job, &mut host, &mut fuel())
}

#[test]
fn f02_the_generated_bibliography_wins_and_a_supplied_one_is_the_fallback() {
    let supplied = ("article.bbl", "SUPPLIED");
    let aux = ("article.aux", AUX);
    let run = bibliography(&[supplied, ("refs.bib", BIB)], &[aux]).unwrap();
    assert!(run.auxiliary().files["article.bbl"].contains("Ada Lovelace"));
    assert_eq!(
        run.warnings(),
        ["The generated article.bbl replaces the supplied file"]
    );
    let kept = |run: Result<Converged>, cause: &str| {
        let run = run.unwrap();
        assert!(
            !run.auxiliary().files.contains_key("article.bbl"),
            "{cause}"
        );
        assert_eq!(run.warnings().len(), 1);
        assert!(run.warnings()[0].contains("stays in use"));
        assert!(run.warnings()[0].contains(cause), "{:?}", run.warnings());
    };
    kept(bibliography(&[supplied], &[aux]), "MissingDatabase");
    let style = r"\citation{ada}\bibstyle{journal}\bibdata{refs}";
    let unknown = [("article.aux", style)];
    kept(
        bibliography(&[supplied, ("refs.bib", BIB)], &unknown),
        "UnknownStyle",
    );
    let control = [("article.bcf", "<bcf:controlfile version=\"99\"/>")];
    kept(bibliography(&[supplied], &control), "Control");
    assert_eq!(
        bibliography(&[], &[aux]).unwrap_err(),
        Error::Bibliography(weavon_bst::Error::MissingDatabase)
    );
    let broken = [supplied, ("refs.bib", "@book{ada,title={")];
    assert!(bibliography(&broken, &[aux]).is_err());
    let absent = [supplied, ("refs.bib", "@book{other,title={T}}")];
    assert_eq!(
        bibliography(&absent, &[aux]).unwrap_err(),
        Error::MissingCitation
    );
}

#[test]
fn f15_f17_inputs_come_from_the_job_the_sources_and_the_packages() {
    let aux = ("article.aux", AUX);
    let written = BIB.replace("Ada", "Written");
    let run = bibliography(&[("refs.bib", BIB)], &[aux, ("refs.bib", &written)]);
    assert_eq!(run.unwrap_err(), Error::InvalidPath);
    let run = bibliography(&[], &[aux, ("refs.bib", &written)]).unwrap();
    assert!(run.auxiliary().files["article.bbl"].contains("Written Lovelace"));
    let style =
        "ENTRY{}{}{} READ FUNCTION{emit}{\"PACKAGE \" cite$ * write$ newline$} ITERATE{emit}";
    let mut job = job();
    job.files.insert("refs.bib".into(), BIB.into());
    let data = style.as_bytes().to_vec();
    let member = Member {
        work: "journal".into(),
        version: "1".into(),
        origin: "fixture".into(),
        notice: "fixture licence".into(),
        licence: Licence::Permissive,
        review: "fixture review".into(),
        dependencies: Default::default(),
        digest: Sha256::digest(&data),
        data,
    };
    job.resources.members.insert("journal.bst".into(), member);
    job.resources.trusted_manifest = Some(job.resources.manifest(&mut fuel()).unwrap());
    let mut host = Host {
        events: &[DOC, END],
        marks: &[],
        writes: files(&[(
            "article.aux",
            r"\citation{ada}\bibstyle{journal}\bibdata{refs}",
        )]),
    };
    let run = converge_job(&job, &mut host, &mut fuel()).unwrap();
    assert_eq!(run.auxiliary().files["article.bbl"], "PACKAGE ada\n");
}

struct Arabic;

impl MathSpeechEngine for Arabic {
    fn language(&self) -> &str {
        "ar"
    }
    fn speak(&self, _: &MathNode) -> std::result::Result<String, SpeechError> {
        Ok("س تربيع".into())
    }
}

#[test]
fn f14_the_host_sets_the_speech_the_labels_and_their_languages() {
    let x = inline(vec![MathNode::mi("x")]);
    let markup = x.to_mathml();
    let events = [
        DOC,
        Word(3, "1", O),
        Reference(3, "note"),
        formula(2, &x),
        Open(4, Role::Footnote, O),
        Label(4, "note"),
        Word(5, "n", O),
        Close(4),
        END,
    ];
    let marks = [
        text(3, 0, 72., "1"),
        Mark {
            shape: Shape::Text("x", 10.),
            actual: &markup,
            alt: Some("س تربيع"),
            ..text(2, 1, 82., "")
        },
        Mark {
            y: 100.,
            ..text(5, 2, 72., "n")
        },
    ];
    let mut settings = Settings::from(OPTIONS);
    settings.speech = &Arabic;
    settings.backlink = Phrase {
        text: "Zurück <1>",
        language: "de",
    };
    let html = |settings: Settings<'_>| {
        publish_with(&events, &marks, settings, &mut FixtureReader).map(|(_, p)| p.projection.html)
    };
    let page = html(settings).unwrap();
    assert!(page.contains(
        "lang=\"ar\" xmlns=\"http://www.w3.org/1998/Math/MathML\" aria-label=\"س تربيع\""
    ));
    assert!(page.contains("lang=\"de\" aria-label=\"Zurück &lt;1&gt;\">↩</a>"));
    for backlink in [
        Phrase {
            text: " ",
            language: "de",
        },
        Phrase {
            text: "Back",
            language: "de\" x",
        },
        Phrase {
            text: "Back",
            language: "",
        },
    ] {
        let settings = Settings {
            backlink,
            ..settings
        };
        assert_eq!(html(settings).unwrap_err(), Error::InvalidStructure);
    }
    assert!(html(Settings::from(OPTIONS)).is_err());
}

#[test]
fn f19_each_target_of_one_word_has_a_link_and_a_backlink() {
    let (_, _, pair) = paper::pair(&mut fuel()).unwrap();
    let html = &pair.projection.html;
    assert!(html.contains(
        "<a href=\"#g45\"><span id=\"t24\">[1,2]</span></a><a class=\"also\" href=\"#g44\""
    ));
    for target in ["g44", "g45"] {
        let (_, item) = html.split_once(&format!("<div id=\"{target}\">")).unwrap();
        let (item, _) = item.split_once("</div>").unwrap();
        assert_eq!(
            item.matches("role=\"doc-backlink\" href=\"#t24\"").count(),
            1
        );
    }
    let twice = [
        DOC,
        Word(3, "1", O),
        Reference(3, "a"),
        Reference(3, "a"),
        Open(4, Role::Footnote, O),
        Label(4, "a"),
        Word(5, "n", O),
        Close(4),
        END,
    ];
    let marks = [
        text(3, 0, 72., "1"),
        Mark {
            y: 100.,
            ..text(5, 1, 72., "n")
        },
    ];
    let (_, pair) = publish_page(&twice, &marks).unwrap();
    assert_eq!(body(&pair).matches("doc-backlink").count(), 1);
}

#[test]
fn f20_a_discarded_group_takes_each_binding_with_it() {
    let events = [
        DOC,
        Word(3, "Body", O),
        Open(4, Role::Box, O),
        Label(4, "gone"),
        Word(5, "x", O),
        Reference(5, "nowhere"),
        AdditionalOrigin(5, O),
        Join(5),
        Open(6, Role::Figure, O),
        FigureAlt(6, ALT, O),
        FigureImage(6, "a.png", PNG),
        Close(6),
        Close(4),
        Discard(4),
        END,
    ];
    let marks = [text(3, 0, 72., "Body")];
    let (run, pair) = publish_page(&events, &marks).unwrap();
    assert_eq!(
        body(&pair),
        "<article id=\"g1\"><span id=\"t3\">Body</span></article>"
    );
    assert!(pair.manifest.images.is_empty());
    assert_eq!(pair.projection.map.by_origin[&O], [3]);
    assert_eq!(run.placements().len(), 1);
    let live = [&events[..2], &[Reference(3, "gone")], &events[2..]].concat();
    assert_eq!(outcome(&live, &marks), Err(Error::InvalidStructure));
}
