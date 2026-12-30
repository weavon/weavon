//! The distances between outlines, and what a glyph claim needs from its host.

use crate::fixtures::{
    Host, add_outlines, fuel, glyph_certificate, glyph_evidence, glyph_files, json::Json, outlines,
};
use weavon_base::Fuel;
use weavon_proof_check::{
    Buf, D, Error, R,
    coverage::{Pins, credit},
    glyph::{Files, distance, tally},
};

fn far(drawn: &str, reference: &str) -> R<[u64; 4]> {
    distance(drawn.as_bytes(), reference.as_bytes(), &mut fuel())
}

/// `tools/glyph_distance.py` computes the expected values with a different method.
#[test]
fn each_distance_equals_the_exact_search() {
    let all = outlines();
    let mut pairs = 0;
    for x in all.values() {
        let Json::Map(fields) = x else { panic!() };
        let Some(distances) = fields.get("distances") else {
            continue;
        };
        for (name, expected) in distances.clone().map() {
            let found = far(&x["outline"].write(), &all[name]["outline"].write());
            let found = match found {
                Ok(parts) => format!("{parts:?}").replace(' ', ""),
                Err(e) => {
                    assert_eq!(e, Error::Range);
                    "null".into()
                }
            };
            assert_eq!(found, expected.write(), "{} {name}", x["name"].text());
            pairs += 1;
        }
    }
    assert_eq!(pairs, 48);
}

fn square(at: i64, side: i64) -> String {
    let far = at + side;
    format!("[[[{at},{at}],[{at},{far}],[{far},{far}],[{far},{at}]]]")
}

#[test]
fn a_distance_ignores_place_and_size() {
    let ring = outlines()["ring"]["outline"].write();
    assert_eq!(far(&ring, &ring), Ok([0; 4]));
    let near = far(&square(0, 10), &ring);
    assert!(near.is_ok_and(|parts| parts != [0; 4]));
    for (at, side) in [(-7, 10), (0, 1), (-(1 << 20), 1 << 21)] {
        assert_eq!(far(&square(at, side), &ring), near);
        assert_eq!(far(&ring, &square(at, side)), far(&ring, &square(0, 10)));
    }
}

#[test]
fn an_outline_has_one_closed_form() {
    let square = square(0, 9);
    let refused = [
        ("{}", Error::Type),
        ("[[]]", Error::Syntax),
        ("[[[0,0],[1,2,3]]]", Error::Syntax),
        ("[[[0,0],[]]]", Error::Syntax),
        ("[[[0,0,1,1]]]", Error::Syntax),
        ("[[[0,0],[0.5,1]]]", Error::Type),
        ("[[[0,0],[0,1048577],[9,0]]]", Error::Range),
        ("[[[0,0],[-1048577,0],[9,1]]]", Error::Range),
        // No contour, a point, a line and a flat curve have no ink.
        ("[]", Error::Range),
        ("[[[4,4]]]", Error::Range),
        ("[[[0,0],[5,5],[9,9]]]", Error::Range),
        ("[[[0,0],[2,4,3,6],[1,2]]]", Error::Range),
    ];
    for (outline, error) in refused {
        assert_eq!(far(outline, &square), Err(error), "{outline}");
        assert_eq!(far(&square, outline), Err(error), "{outline}");
    }
}

#[test]
fn a_distance_stops_at_its_budget() {
    let ring = outlines()["ring"]["outline"].write();
    let run = |bytes, steps| {
        let mut f = Fuel::new(bytes, steps, 64);
        let parts = distance(ring.as_bytes(), square(0, 10).as_bytes(), &mut f);
        (parts, bytes - f.bytes_left(), steps - f.steps_left())
    };
    let (parts, bytes, steps) = run(1 << 28, 1 << 28);
    assert_eq!(run(bytes, steps).0, parts);
    for part in 0..16 {
        for (bytes, steps) in [(bytes * part / 16, steps), (bytes, steps * part / 16)] {
            assert!(matches!(run(bytes, steps).0, Err(Error::Budget(_))));
        }
    }
}

/// A host that gives other bytes for one file or another answer to each question.
struct Edited {
    host: Host,
    file: (&'static str, String),
    answer: (&'static str, &'static str),
}

fn edit(bytes: Buf, change: impl Fn(String) -> String, f: &mut Fuel) -> R<Buf> {
    let mut out = Buf::new();
    let text = change(String::from_utf8(bytes.to_vec()).unwrap());
    out.extend_from_slice(text.as_bytes(), f)?;
    Ok(out)
}

impl Pins for Edited {
    fn load(&mut self, role: &str, id: &str, digest: D, f: &mut Fuel) -> R<Buf> {
        let bytes = self.host.load(role, id, digest, f)?;
        if format!("{role} {id}") != self.file.0 {
            return Ok(bytes);
        }
        if self.file.1.is_empty() {
            return Err(Error::Evidence);
        }
        edit(bytes, |_| self.file.1.clone(), f)
    }
    fn observe(&mut self, profile: &str, request: D, f: &mut Fuel) -> R<Buf> {
        let bytes = self.host.observe(profile, request, f)?;
        edit(bytes, |x| x.replace(self.answer.0, self.answer.1), f)
    }
}

#[test]
fn credit_draws_each_outline() {
    let run = |evidence: &str, file: (&'static str, String), answer| {
        let (certificate, mut host) = glyph_certificate(evidence, (2, 3));
        add_outlines(&mut host);
        let mut host = Edited { host, file, answer };
        credit(certificate.as_bytes(), &mut host, &mut fuel()).map(|_| ())
    };
    let evidence = glyph_evidence();
    let text = evidence.write();
    let same = ("", "");
    assert_eq!(run(&text, ("", String::new()), same), Ok(()));
    for name in [
        "glyph_outline p1.t1.g1",
        "glyph_outline p1.t1.g2",
        "reference_outline mono.A",
        "reference_outline serif.C",
    ] {
        let missing = run(&text, (name, String::new()), same);
        assert_eq!(missing, Err(Error::Evidence), "{name}");
        let other = run(&text, (name, square(0, 9)), same);
        assert_eq!(other, Err(Error::Mismatch), "{name}");
    }
    // The document shows an outline for the glyph that claims to have none.
    let shown = (
        "\"unavailable\":\"type3_font\"",
        "\"outline_sha256\":\"00\"",
    );
    let answer = run(&text, ("", String::new()), shown);
    assert_eq!(answer, Err(Error::Mismatch));
    // One thousandth changes no decision, and the drawing still refuses it.
    for (glyph, reference) in [(0, 0), (0, 5), (1, 0), (1, 5)] {
        for part in 0..4 {
            let mut evidence = evidence.clone();
            let slot = &mut evidence["glyphs"][glyph]["distances"][reference][part];
            let n: i64 = slot.text().parse().unwrap();
            *slot = if n == 1000 { 999 } else { n + 1 }.into();
            let answer = run(&evidence.write(), ("", String::new()), same);
            assert_eq!(answer, Err(Error::Mismatch), "{glyph} {reference} {part}");
        }
    }
}

/// Each decision reads each reference a fixed number of times.
#[test]
fn many_classes_need_no_quadratic_search() {
    let count = 2_000;
    let hex = |n: usize| format!("{n:064x}");
    let reference = |n: usize| {
        let text = if n == 0 { "A" } else { "B" };
        format!(
            r#"{{"class":"c{n:04}","family":"f","outline_sha256":"{}","reference_id":"r{n:04}","text":"{text}"}}"#,
            hex(n)
        )
    };
    let list = |each: &dyn Fn(usize) -> String| {
        format!("[{}]", (0..count).map(each).collect::<Vec<_>>().join(","))
    };
    let references = list(&reference);
    let inventory = list(&|n| format!(r#"{{"code":"41","occurrence_id":"o{n:04}","text":"A"}}"#));
    let occurrences = list(&|n| format!(r#"{{"glyph":0,"occurrence_id":"o{n:04}"}}"#));
    let distances = list(&|n| {
        if n == 0 {
            "[0,0,0,0]"
        } else {
            "[900,900,900,900]"
        }
        .into()
    });
    let files = glyph_files();
    let mut evidence = glyph_evidence();
    evidence["occurrences"] = Json::parse(&occurrences);
    evidence["glyphs"] = Json::parse(&format!(
        r#"[{{"distances":{distances},"outline_sha256":"{}"}}]"#,
        hex(1)
    ));
    let files = Files {
        inventory: inventory.as_bytes(),
        references: references.as_bytes(),
        normalization: files[3].1.as_bytes(),
    };
    let mut f = Fuel::new(1 << 26, 1 << 26, 64);
    let counts = tally(evidence.write().as_bytes(), files, &mut f);
    assert_eq!(counts, Ok((count as u64, count as u64)));
}
