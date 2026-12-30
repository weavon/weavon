use super::*;
use weavon_accessible_math::speech::EnglishSpeech;

fn furniture<'a>(kind: PlacementKind, y: f64, shape: Shape<'a>) -> Mark<'a> {
    Mark {
        owner: None,
        y,
        shape,
        actual: match shape {
            Shape::Text(s, _) => s,
            Shape::Fill(..) => "",
        },
        kind,
        ..text(0, 0, 72., "")
    }
}

#[test]
fn f01_furniture_has_a_page_role_and_stays_out_of_the_text() {
    let events = [DOC, Word(3, "Body", O), END];
    let marks = [
        furniture(Header, 750., Shape::Text("On sets", 10.)),
        text(3, 0, 72., "Body"),
        furniture(Artifact, 120., Shape::Fill(100., 0.4)),
        furniture(Footer, 40., Shape::Text("1", 10.)),
    ];
    let (_, pair) = publish_page(&events, &marks).unwrap();
    assert_eq!(
        body(&pair),
        "<article id=\"g1\"><span id=\"t3\">Body</span></article>"
    );
    assert_eq!(
        std::str::from_utf8(&pair.owner_inventory).unwrap(),
        "mark-0\t-\t1\ta_0\theader_footer\n\
         mark-1\t3\t1\ta_1\tbody_text\n\
         mark-2\t-\t1\ta_2\tartifact\n\
         mark-3\t-\t1\ta_3\theader_footer\n"
    );
    let report = pd::from_json_verified(pair.page_diff.as_bytes(), &mut fuel()).unwrap();
    assert_eq!(report.redraw_metrics.same_atoms, 4);
}

#[test]
fn f01_furniture_never_hides_or_replaces_a_token() {
    let events = [DOC, Word(3, "Body", O), END];
    let word = || text(3, 0, 72., "Body");
    let number = || furniture(Footer, 40., Shape::Text("1", 10.));
    let captured = |mark: Mark<'_>| {
        let mut host = Host {
            events: &events,
            marks: &[word(), mark],
            writes: Files::new(),
        };
        converge_job(&job(), &mut host, &mut fuel()).map(|_| ())
    };
    let changed = |change: fn(&mut Mark<'_>)| {
        let mut mark = number();
        change(&mut mark);
        mark
    };
    assert_eq!(captured(number()), Ok(()));
    for mark in [
        changed(|m| m.owner = Some((3, 0))),
        changed(|m| m.copy = Some(9)),
        changed(|m| m.kind = Content),
    ] {
        assert_eq!(captured(mark), Err(Error::Placement));
    }
    let rule = furniture(Artifact, 40., Shape::Fill(9., 1.));
    for mark in [
        Mark {
            actual: "1",
            ..rule
        },
        changed(|m| m.actual = "2"),
        changed(|m| m.alt = Some("one")),
    ] {
        assert_eq!(outcome(&events, &[word(), mark]), Err(Error::Placement));
    }
    let only_header = furniture(Header, 750., Shape::Text("Body", 10.));
    assert_eq!(outcome(&events, &[only_header]), Err(Error::Placement));
    assert_eq!(outcome(&events, &[word(), number()]), Ok(()));
}

#[test]
fn f03_each_space_in_the_text_is_a_gap_on_the_page() {
    let x = inline(vec![MathNode::mi("x")]);
    let (markup, speech) = (x.to_mathml(), EnglishSpeech.words(&x));
    let line = |joined: bool, comma: Mark<'_>| {
        let mut events = vec![DOC, Word(3, "Let", O), formula(2, &x), Word(4, ",", O)];
        if joined {
            events.push(Join(4));
        }
        events.push(END);
        let math = Mark {
            shape: Shape::Text("x", 10.),
            actual: &markup,
            alt: Some(&speech),
            ..text(2, 1, 100., "")
        };
        let marks = [text(3, 0, 72., "Let"), math, comma];
        publish_page(&events, &marks).map(|(_, p)| body(&p).contains("</math><span"))
    };
    let comma = |x: f64, y: f64| Mark {
        y,
        ..text(4, 2, x, ",")
    };
    assert_eq!(line(true, comma(106., 700.)), Ok(true));
    assert_eq!(line(false, comma(109.3, 700.)), Ok(false));
    assert_eq!(line(false, comma(106., 700.)), Err(Error::Alignment));
    assert_eq!(line(true, comma(109.3, 700.)), Err(Error::Alignment));
    assert_eq!(line(false, comma(72., 688.)), Ok(false));
    assert_eq!(line(true, comma(72., 688.)), Ok(true));
    let raised = Mark {
        shape: Shape::Text(",", 7.),
        ..comma(106., 704.)
    };
    assert_eq!(line(false, raised), Err(Error::Alignment));
}

#[test]
fn f03_turned_text_has_its_gaps_along_the_page() {
    let turned = |id, order, y: f64, s| Mark {
        y,
        turned: true,
        ..text(id, order, 72., s)
    };
    let words = [DOC, Word(3, "ab", O), Word(4, "cd", O), END];
    let joined = [DOC, Word(3, "ab", O), Word(4, "cd", O), Join(4), END];
    let apart = [turned(3, 0, 100., "ab"), turned(4, 1, 115.3, "cd")];
    let touching = [turned(3, 0, 100., "ab"), turned(4, 1, 112., "cd")];
    assert_eq!(outcome(&words, &apart), Ok(()));
    assert_eq!(outcome(&joined, &touching), Ok(()));
    assert_eq!(outcome(&words, &touching), Err(Error::Alignment));
    assert_eq!(outcome(&joined, &apart), Err(Error::Alignment));
}

#[test]
fn f04_a_formula_needs_its_meaning_once_and_each_atom_as_painted() {
    let tree = inline(vec![
        MathNode::Msup {
            base: Box::new(MathNode::mi("x")),
            superscript: Box::new(MathNode::Mn("2".into())),
        },
        MathNode::mo("+"),
        MathNode::mi("y"),
    ]);
    let (markup, speech) = (tree.to_mathml(), EnglishSpeech.words(&tree));
    let events = [DOC, formula(2, &tree), END];
    let runs = |carrier: Option<usize>| {
        let run = |n, x, y, size, s| Mark {
            y,
            shape: Shape::Text(s, size),
            actual: if carrier == Some(n) { &markup } else { s },
            alt: (carrier == Some(n)).then_some(&speech[..]),
            ..text(2, 0, x, "")
        };
        [
            run(0, 72., 700., 10., "x"),
            run(1, 78., 703.6, 7., "2"),
            run(2, 84., 700., 10., "+y"),
        ]
    };
    for carrier in 0..3 {
        assert_eq!(outcome(&events, &runs(Some(carrier))), Ok(()));
    }
    assert_eq!(outcome(&events, &runs(None)), Err(Error::Placement));
    let refused = |case: &str, change: fn(usize, &mut PdfMark)| {
        let result = publish_with(&events, &runs(Some(0)), OPTIONS, &mut Altered(change));
        assert!(result.is_err(), "{case}");
    };
    refused("another glyph text", |n, m| {
        if let (1, pd::PageAtom::GlyphRun { text, .. }) = (n, &mut m.atom) {
            *text = "3".into();
        }
    });
    refused("another speech", |n, m| {
        if n == 0 {
            m.alternative = Some("x cubed plus y".into());
        }
    });
    refused("no reading order", |n, m| {
        if n == 2 {
            m.order = None;
        }
    });
    refused("another owner", |n, m| {
        if n == 2 {
            m.logical = Some(1);
        }
    });
    let other = inline(vec![MathNode::mi("y")]).to_mathml();
    let mut wrong = runs(Some(0));
    wrong[0].actual = &other;
    assert_eq!(outcome(&events, &wrong), Err(Error::Alignment));
    let mut unpainted = runs(Some(0));
    unpainted[1].actual = "3";
    assert_eq!(outcome(&events, &unpainted), Err(Error::Placement));
}

#[test]
fn f05_each_three_decimal_coordinate_publishes_and_the_next_unit_does_not() {
    let ids = 10..1010;
    let mut events = vec![DOC];
    events.extend(ids.clone().map(|id| Word(id, "w", O)));
    events.push(END);
    let marks: Vec<_> = ids
        .map(|id| Mark {
            y: if id % 2 == 0 { 700. } else { 100. },
            ..text(id, id - 10, 72. + (id - 10) as f64 / 1000., "w")
        })
        .collect();
    assert_eq!(outcome(&events, &marks), Ok(()));
    let one = [DOC, Word(3, "Body", O), END];
    let shifted = |units: f64| {
        let shift = units / SCALE as f64;
        let mut reader = Altered(move |_, m: &mut PdfMark| {
            if let pd::PageAtom::GlyphRun { bbox_pt: b, .. } = &mut m.atom {
                *b = pd::Bbox::new(b.x0() + shift, b.y0(), b.x1() + shift, b.y1()).unwrap();
            }
        });
        publish_with(&one, &[text(3, 0, 72., "Body")], OPTIONS, &mut reader).map(|_| ())
    };
    assert_eq!(shifted(0.6), Err(Error::Placement));
    assert_eq!(shifted(-1.), Err(Error::Placement));
}

#[test]
fn f08_an_image_is_pinned_visible_and_in_a_browser_format() {
    let svg = b"<?xml version=\"1.0\"?>\n<!-- a --><svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    let show = |images: &[(&str, &[u8])]| {
        let mut events = vec![DOC];
        for (n, (path, bytes)) in (0..).zip(images) {
            let id = 10 + n;
            events.push(Open(id, Role::Figure, O));
            events.push(FigureAlt(id, ALT, O));
            events.push(FigureImage(id, path, bytes));
            events.push(Close(id));
        }
        events.push(END);
        let marks: Vec<_> = (0..images.len() as u64)
            .map(|n| Mark {
                y: 600. - 50. * n as f64,
                shape: Shape::Fill(36., 36.),
                actual: ALT,
                alt: Some(ALT),
                ..text(10 + n, n, 72., "")
            })
            .collect();
        publish_page(&events, &marks)
    };
    for (bytes, media) in [
        (PNG, "image/png"),
        (b"\xff\xd8\xff\xe0", "image/jpeg"),
        (b"GIF89a", "image/gif"),
        (b"RIFF\0\0\0\0WEBP", "image/webp"),
        (b"\0\0\0\x20ftypavif", "image/avif"),
        (&svg[..], "image/svg+xml"),
    ] {
        let (run, pair) = show(&[("art/a=b,1.x", bytes)]).unwrap();
        assert!(body(&pair).contains(
            "<figure id=\"g10\"><img id=\"t10\" src=\"art/a%3Db%2C1.x\" alt=\"A blue square\"/></figure>"
        ));
        let pin = &pair.manifest.images["art/a=b,1.x"];
        assert_eq!(
            (pin.byte_size, pin.digest),
            (bytes.len() as u64, Sha256::digest(bytes))
        );
        let record = std::str::from_utf8(run.execution()).unwrap();
        assert!(
            record.contains(&format!("\"media_type\":\"{media}\"")),
            "{media}"
        );
    }
    for bytes in [
        &b"%PDF-1.7"[..],
        b"%!PS",
        b"",
        b"<html><svg></svg></html>",
        b"<svgx>",
    ] {
        assert_eq!(
            show(&[("a.pdf", bytes)]).unwrap_err(),
            Error::ImageFormat(10)
        );
    }
    for path in ["../a.png", "/a.png", "a//b.png", "javascript:a", ""] {
        assert_eq!(
            show(&[(path, PNG)]).unwrap_err(),
            Error::InvalidPath,
            "{path}"
        );
    }
    let shared = show(&[("a.png", PNG), ("a.png", PNG)]).unwrap().1;
    assert_eq!(shared.manifest.images.len(), 1);
    assert_eq!(
        show(&[("a.png", PNG), ("a.png", b"GIF89a")]).unwrap_err(),
        Error::Duplicate
    );
    let bare = [
        DOC,
        Open(2, Role::Figure, O),
        FigureAlt(2, ALT, O),
        Close(2),
        END,
    ];
    assert_eq!(outcome(&bare, &[]), Err(Error::MissingImage(2)));
}

#[test]
fn l8_l9_blank_formulas_are_silent_and_loose_cells_are_refused() {
    let space = inline(vec![MathNode::Mspace {
        width: "0.28em".into(),
    }]);
    let events = [
        DOC,
        Word(3, "a", O),
        formula(2, &space),
        Word(4, "b", O),
        END,
    ];
    let marks = [text(3, 0, 72., "a"), text(4, 2, 81., "b")];
    let (_, pair) = publish_page(&events, &marks).unwrap();
    assert!(body(&pair).contains("aria-hidden=\"true\""));
    assert!(!body(&pair).contains("aria-label"));
    let cell = MathNode::Mtd(vec![MathNode::mi("x")]);
    let row = MathNode::Mtr(vec![cell.clone()]);
    for loose in [
        vec![cell.clone()],
        vec![row.clone()],
        vec![MathNode::Mtable(vec![cell])],
        vec![MathNode::Mtable(vec![MathNode::Mtr(vec![row])])],
    ] {
        let tree = inline(loose);
        assert_eq!(
            outcome(&[DOC, formula(2, &tree), END], &[]),
            Err(Error::InvalidMath)
        );
    }
}
