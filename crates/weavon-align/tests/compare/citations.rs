use weavon_align::CompareError;
use weavon_align::citations::{
    ChangeKind, Place, PlaceCheck, Quote, QuoteCheck, QuoteOptions, Source, Verdict, quotes_of,
    to_json, verify,
};
use weavon_ast::{Block, Citation, CitationMode, Inline, Pandoc, QuoteType};

use crate::common::{Rng, doc, h, p, words};

const LEASE: [&str; 3] = [
    "This lease starts on 1 March 2025 and ends on 28 February 2030. The tenant pays a yearly rent of \
     EUR 48,500 in twelve equal parts. The tenant must not sublet the premises without the written \
     consent of the landlord. The landlord may enter the premises after a notice of 24 hours.",
    "The tenant keeps the interior in good repair and returns it in the same condition. The landlord \
     repairs the roof, the outer walls and the main pipes at its own cost. Neither party is liable \
     for damage that a flood or a storm causes. A deposit of EUR 12,125 is due before the start date.",
    "Either party may end this lease with a notice of six months. The tenant cannot end the lease in \
     the first two years. When the tenant fails to pay for more than 45 days, the landlord may end \
     the lease at once. The courts of Rotterdam decide all disputes about this lease.",
];

const STUDY: [&str; 3] = [
    "We measured the sleep of 1,204 adults over 18 months. The group that walked for 30 minutes each \
     day slept 0.7 hours longer than the control group (p < 0.05). We did not find a link between \
     coffee before noon and the length of deep sleep.",
    "Participants wore a small sensor on the left wrist. The sensor recorded movement, light and skin \
     temperature every 15 seconds. Data from 63 participants were incomplete, and we excluded them. \
     The remaining sample had a mean age of 41.5 years.",
    "Our results suggest that moderate exercise improves sleep in healthy adults. The effect was \
     smaller in people above 65 years of age. We cannot rule out that people who sleep well also \
     prefer to walk. A larger trial should test whether the effect lasts longer than two years.",
];

fn lines(page: &str) -> Vec<String> {
    let words: Vec<&str> = page.split(' ').collect();
    words.chunks(9).map(|line| line.join(" ")).collect()
}

/// The region of a line. Each line is 12 units high.
fn region(line: usize) -> [f32; 4] {
    let top = 72.0 + 14.0 * line as f32;
    [72.0, top, 480.0, top + 12.0]
}

fn paged(id: &str, pages: &[&str]) -> Source {
    let mut source = Source::new(id);
    for (page, text) in (1..).zip(pages) {
        for (line, text) in lines(text).into_iter().enumerate() {
            source.push(text, Place::page(page).with_bbox(region(line)));
        }
    }
    source
}

fn sources() -> Vec<Source> {
    vec![paged("lease", &LEASE), paged("study", &STUDY)]
}

fn verify_all(sources: &[Source], quotes: &[Quote]) -> Vec<QuoteCheck> {
    verify(sources, quotes, &QuoteOptions::default(), &mut || true).unwrap()
}

fn one(quote: Quote) -> QuoteCheck {
    verify_all(&sources(), &[quote]).remove(0)
}

fn lease(text: &str) -> QuoteCheck {
    one(Quote::new(text).from_source("lease"))
}

/// A run of words of one page, with the numbers of its first and last line.
struct Extract {
    source: &'static str,
    page: u32,
    text: String,
    lines: (usize, usize),
}

fn extract(rng: &mut Rng, least: usize) -> Extract {
    let (source, pages) = if rng.below(2) == 0 {
        ("lease", &LEASE)
    } else {
        ("study", &STUDY)
    };
    let page = rng.below(pages.len());
    let words: Vec<&str> = pages[page].split(' ').collect();
    let length = least + rng.below(14);
    let start = rng.below(words.len() - length);
    Extract {
        source,
        page: page as u32 + 1,
        text: words[start..start + length].join(" "),
        lines: (start / 9, (start + length - 1) / 9),
    }
}

fn exact_quotes(rng: &mut Rng) -> Vec<Quote> {
    let quote = |_| {
        let extract = extract(rng, 4);
        let quote = Quote::new(&extract.text).from_source(extract.source);
        match rng.below(3) {
            0 => quote,
            1 => quote.at(Place::page(extract.page)),
            _ => {
                let (first, last) = extract.lines;
                let (a, b) = (region(first), region(last));
                quote.at(Place::page(extract.page).with_bbox([a[0], a[1], b[2], b[3]]))
            }
        }
    };
    (0..100).map(quote).collect()
}

/// A scanner error in the first word that can have one.
fn scan(text: &str, skip: usize) -> String {
    let shapes = [
        ("rn", "m"),
        ("m", "rn"),
        ("o", "0"),
        ("l", "1"),
        ("s", "5"),
        ("ee", "e"),
    ];
    let mut words: Vec<String> = text.split(' ').map(str::to_owned).collect();
    let count = words.len();
    for index in 0..count {
        let word = &mut words[(index + skip) % count];
        let is_plain = word.len() >= 6 && word.bytes().all(|b| b.is_ascii_lowercase());
        let shape = shapes.iter().find(|(from, _)| word.contains(from));
        if let Some((from, to)) = shape.filter(|_| is_plain) {
            *word = word.replacen(from, to, 1);
            break;
        }
    }
    words.join(" ")
}

fn fuzzy_quotes(rng: &mut Rng) -> Vec<Quote> {
    let quote = |number: usize| {
        let extract = extract(rng, 8);
        let text = &extract.text;
        let changed = match number % 8 {
            0 => text.to_uppercase(),
            1 => text.replace(' ', "  \n "),
            2 => text
                .replace(". ", " ")
                .replace(", ", " ")
                .replace(['(', ')'], ""),
            3 => {
                let words: Vec<&str> = text.split(' ').collect();
                let hyphen = |word: &&str| {
                    if word.len() > 7 && word.bytes().all(|b| b.is_ascii_lowercase()) {
                        format!("{}-\n{}", &word[..4], &word[4..])
                    } else {
                        (*word).to_owned()
                    }
                };
                words.iter().map(hyphen).collect::<Vec<_>>().join(" ")
            }
            4 => text.replace("fi", "\u{FB01}").replace("fl", "\u{FB02}"),
            5 => format!("\u{201C}{text}\u{201D}"),
            _ => scan(text, number),
        };
        Quote::new(changed)
            .from_source(extract.source)
            .at(Place::page(extract.page))
    };
    (0..100).map(quote).collect()
}

const FABRICATED: [&str; 5] = [
    "The tenant can buy the premises at the market price after ten years",
    "Coffee in the evening shortens deep sleep by a third in young adults",
    "The landlord pays the energy bills of the tenant during the winter",
    "All participants signed a form and received a payment of 50 euros",
    "The insurance of the building covers theft from the cellar",
];

fn alter_number(text: &str) -> Option<String> {
    let at = text.find(|c: char| c.is_ascii_digit())?;
    let digit = text.as_bytes()[at];
    let next = char::from(b'1' + (digit - b'0' + 3) % 9);
    let same = next == char::from(digit);
    let next = if same { '9' } else { next };
    Some(format!("{}{next}{}", &text[..at], &text[at + 1..]))
}

fn alter_negation(text: &str) -> Option<String> {
    let pairs = [
        (" must not ", " must "),
        (" cannot ", " can "),
        (" did not ", " did "),
        (" without ", " with "),
        ("Neither ", "Either "),
        (" may ", " may not "),
        (" pays ", " never pays "),
        (" is ", " is not "),
        (" had ", " had no "),
        (" keeps ", " does not keep "),
        (" improves ", " improves no "),
    ];
    let (from, to) = pairs.iter().find(|(from, _)| text.contains(from))?;
    Some(text.replacen(from, to, 1))
}

/// Bad quotes, with the results that name the problem.
fn bad_quotes(rng: &mut Rng) -> Vec<(Quote, Vec<Verdict>)> {
    let mut out = Vec::new();
    while out.len() < 100 {
        let extract = extract(rng, 9);
        let (cited, other) = match extract.source {
            "lease" => ("lease", "study"),
            _ => ("study", "lease"),
        };
        let quote = |text: &str| Quote::new(text).from_source(cited);
        let altered = vec![Verdict::Altered];
        let case = match out.len() % 8 {
            0 => alter_number(&extract.text).map(|text| (quote(&text), altered)),
            1 => alter_negation(&extract.text).map(|text| (quote(&text), altered)),
            2 => {
                let text = Quote::new(&extract.text).from_source(other);
                Some((text, vec![Verdict::Misattributed]))
            }
            3 => {
                let page = Place::page(extract.page % 3 + 1);
                Some((quote(&extract.text).at(page), vec![Verdict::WrongPlace]))
            }
            4 => {
                let far = if extract.lines.0 > 2 { 0 } else { 6 };
                let place = Place::page(extract.page).with_bbox(region(far));
                let quote = quote(&extract.text).at(place);
                Some((quote, vec![Verdict::WrongPlace]))
            }
            5 => {
                let text = FABRICATED[rng.below(FABRICATED.len())];
                Some((quote(text), vec![Verdict::NotFound, Verdict::Altered]))
            }
            6 => {
                let text = Quote::new(&extract.text).from_source("lease-2019");
                Some((text, vec![Verdict::UnknownSource]))
            }
            _ => {
                let words: Vec<&str> = extract.text.split(' ').collect();
                let at = 2 + rng.below(words.len() - 4);
                let word = ["purple", "quarterly", "tenants", "building"][rng.below(4)];
                let mut changed = words.clone();
                changed[at] = word;
                (words[at] != word).then(|| (quote(&changed.join(" ")), altered))
            }
        };
        out.extend(case);
    }
    out
}

#[test]
fn three_hundred_quotes_have_no_missed_error_and_no_false_alarm() {
    let sources = sources();
    for seed in 0..4 {
        let rng = &mut Rng::new(seed);
        let exact = exact_quotes(rng);
        for (quote, check) in exact.iter().zip(verify_all(&sources, &exact)) {
            assert_eq!(check.verdict, Verdict::Exact, "{quote:?} {check:?}");
            assert_eq!(check.confidence, 100);
        }
        let fuzzy = fuzzy_quotes(rng);
        for (quote, check) in fuzzy.iter().zip(verify_all(&sources, &fuzzy)) {
            assert!(check.verdict.passes(), "{quote:?} {check:?}");
            assert_eq!(check.place, PlaceCheck::Correct);
            assert!(check.confidence >= 90, "{quote:?} {check:?}");
        }
        let (bad, verdicts): (Vec<Quote>, Vec<Vec<Verdict>>) = bad_quotes(rng).into_iter().unzip();
        for ((quote, verdicts), check) in bad.iter().zip(verdicts).zip(verify_all(&sources, &bad)) {
            assert!(verdicts.contains(&check.verdict), "{quote:?} {check:?}");
        }
    }
}

#[test]
fn an_altered_quote_names_the_change() {
    let cases = [
        (
            "a yearly rent of EUR 45,800 in twelve equal parts",
            "48,500",
            "45,800",
            ChangeKind::Number,
        ),
        (
            "a yearly rent of USD 48,500 in twelve equal parts",
            "EUR",
            "USD",
            ChangeKind::Word,
        ),
        (
            "a notice of nine months. The tenant cannot end",
            "six",
            "nine",
            ChangeKind::Number,
        ),
        (
            "The tenant must sublet the premises without the",
            "not",
            "",
            ChangeKind::Negation,
        ),
        (
            "The landlord may not enter the premises after a",
            "",
            "not",
            ChangeKind::Negation,
        ),
        (
            "The tenant can end the lease in the first two years",
            "cannot",
            "can",
            ChangeKind::Negation,
        ),
        (
            "The landlord must enter the premises after a notice",
            "may",
            "must",
            ChangeKind::Word,
        ),
        (
            "The tenant repairs the roof, the outer walls",
            "landlord",
            "tenant",
            ChangeKind::Word,
        ),
    ];
    for (text, source, quote, kind) in cases {
        let check = lease(text);
        assert_eq!(check.verdict, Verdict::Altered, "{text}");
        assert_eq!(check.changes.len(), 1, "{text} {:?}", check.changes);
        let change = &check.changes[0];
        let found = (change.source.as_str(), change.quote.as_str(), change.kind);
        assert_eq!(found, (source, quote, kind), "{text}");
        assert!(check.confidence < 100);
    }
    let check = one(Quote::new("longer than the control group (p > 0.05)").from_source("study"));
    assert_eq!(check.verdict, Verdict::Altered);
    assert_eq!(check.changes[0].kind, ChangeKind::Number);
}

#[test]
fn an_ellipsis_joins_parts_in_order() {
    let passes = |text: &str| lease(text).verdict;
    let good = [
        "This lease starts on 1 March 2025 ... The tenant pays a yearly rent",
        "The landlord repairs the roof, [\u{2026}] and the main pipes",
        "The landlord repairs the roof . . . at its own cost.",
        "\u{2026}the courts of Rotterdam decide all disputes\u{2026}",
        "[T]he landlord may enter the premises",
        "[the tenant's company] keeps the interior in good repair [sic]",
        "The tenant keeps the interior [of the house] in good repair",
        "The landlord repairs the roof [emphasis added]",
    ];
    for text in good {
        assert_eq!(passes(text), Verdict::SameWords, "{text}");
    }
    let check = lease("The tenant must \u{2026} sublet the premises");
    assert_eq!(check.verdict, Verdict::Altered);
    assert_eq!(check.changes[0].kind, ChangeKind::Negation);
    let bad = [
        "at its own cost ... The landlord repairs the roof",
        "The tenant pays a yearly rent of EUR [58,500] in twelve equal parts",
        "The tenant must [always] sublet the premises",
        "The landlord may [not] enter the premises",
    ];
    for text in bad {
        assert_eq!(passes(text), Verdict::Altered, "{text}");
    }
}

#[test]
fn a_scanned_source_and_a_clean_quote_match() {
    let mut scanned = Source::new("scan");
    scanned.push_page(
        1,
        "The agreernent ends when the c0mpany pays l00 euros to the deliverv firm.",
    );
    let check = |text: &str| {
        let quote = Quote::new(text).from_source("scan");
        verify_all(std::slice::from_ref(&scanned), &[quote]).remove(0)
    };
    let found = check("The agreement ends when the company pays 100 euros to the delivery firm.");
    assert_eq!((found.verdict, found.drift), (Verdict::Drifted, 4));
    assert!(
        (85..100).contains(&found.confidence),
        "{}",
        found.confidence
    );
    assert_eq!(found.changes[0].source, "agreernent");
    let found = check("The agreement ends when the company pays 700 euros to the delivery firm.");
    assert_eq!(found.verdict, Verdict::Altered);
}

#[test]
fn a_quote_with_too_many_scanner_errors_does_not_pass() {
    let quote = "The landl0rd repair5 the r0of, the 0uter wa1ls and the main pipe5";
    let quotes = [Quote::new(quote).from_source("lease")];
    let verdict = |max_drift_percent| {
        let options = QuoteOptions {
            max_drift_percent,
            ..QuoteOptions::default()
        };
        let checks = verify(&sources(), &quotes, &options, &mut || true).unwrap();
        checks[0].verdict
    };
    assert_eq!(verdict(30), Verdict::Drifted);
    assert!(!verdict(8).passes());
}

#[test]
fn a_different_word_of_the_source_is_not_a_scanner_error() {
    let mut source = Source::new("manual");
    source.push_page(
        1,
        "The modern router has a small base. A modern modem costs more.",
    );
    let quote = Quote::new("The modem router has a small base").from_source("manual");
    let checks = verify_all(&[source], &[quote]);
    assert_eq!(checks[0].verdict, Verdict::Altered);
    assert_eq!(checks[0].changes[0].source, "modern");
    assert_eq!(checks[0].changes[0].quote, "modem");
}

#[test]
fn a_place_must_be_the_place_of_the_quote() {
    let text = "A deposit of EUR 12,125 is due";
    let at = |place: Place| one(Quote::new(text).from_source("lease").at(place));
    let right = at(Place::page(2));
    assert_eq!(
        (right.verdict, right.place),
        (Verdict::Exact, PlaceCheck::Correct)
    );
    let wrong = at(Place::page(3));
    assert_eq!(
        (wrong.verdict, wrong.place),
        (Verdict::WrongPlace, PlaceCheck::Wrong)
    );
    let passage = wrong.passage.unwrap();
    assert_eq!(passage.place.pages, Some(2..=2));
    assert_eq!(passage.source, "lease");
    assert_eq!(passage.text.replace('\n', " "), text);

    let unknown = at(Place::block(3));
    assert_eq!(
        (unknown.verdict, unknown.place),
        (Verdict::Exact, PlaceCheck::Unknown)
    );

    // The same words are on two pages, and each page is correct.
    let mut twice = Source::new("twice");
    twice.push_page(1, "The price is fixed for one year.");
    twice.push_page(2, "The price is fixed for one year.");
    for (page, verdict) in [
        (1, Verdict::Exact),
        (2, Verdict::Exact),
        (3, Verdict::WrongPlace),
    ] {
        let quote = Quote::new("The price is fixed")
            .from_source("twice")
            .at(Place::page(page));
        let checks = verify_all(std::slice::from_ref(&twice), &[quote]);
        assert_eq!(checks[0].verdict, verdict, "{page}");
    }
}

#[test]
fn a_quote_can_continue_on_the_next_page() {
    let text = "is due before the start date. Either party may end this lease";
    for (page, verdict) in [
        (2, Verdict::Exact),
        (3, Verdict::Exact),
        (1, Verdict::WrongPlace),
    ] {
        let check = one(Quote::new(text).from_source("lease").at(Place::page(page)));
        assert_eq!(check.verdict, verdict, "{page}");
    }
}

#[test]
fn a_reference_needs_a_source_and_a_place() {
    let reference = |id: &str, page: u32| {
        let quote = Quote::new("").from_source(id).at(Place::page(page));
        one(quote).verdict
    };
    assert_eq!(reference("lease", 3), Verdict::Reference);
    assert_eq!(reference("lease", 9), Verdict::WrongPlace);
    assert_eq!(reference("rent", 1), Verdict::UnknownSource);
    let check = one(Quote::new("The courts of Rotterdam decide").from_source("rent"));
    assert_eq!(check.verdict, Verdict::UnknownSource);
    assert_eq!(check.passage.unwrap().source, "lease");
}

#[test]
fn a_quote_with_no_source_can_be_in_each_source() {
    assert_eq!(
        one(Quote::new("a small sensor on the left wrist")).verdict,
        Verdict::Exact
    );
    assert_eq!(
        one(Quote::new("a large sensor on the right arm")).verdict,
        Verdict::NotFound
    );
    let many: Vec<Source> = (0..60)
        .map(|n| {
            let mut source = Source::new(format!("s{n}"));
            source.push_page(
                1,
                format!("Report number {n} describes the harbour of town {n}."),
            );
            source
        })
        .collect();
    let quote = Quote::new("Report number 41 describes the harbour of town 14.").from_source("s7");
    let check = verify_all(&many, &[quote]).remove(0);
    assert_eq!(check.verdict, Verdict::Altered);
}

#[test]
fn a_text_with_no_spaces_matches_by_character() {
    let mut source = Source::new("合同");
    source.push_page(1, "甲方应在收到发票后三十天内付款。乙方不得转让本合同。");
    let check = |text: &str| {
        let quote = Quote::new(text).from_source("合同");
        verify_all(std::slice::from_ref(&source), &[quote]).remove(0)
    };
    assert_eq!(
        check("甲方应在收到发票后三十天内付款").verdict,
        Verdict::Exact
    );
    assert_eq!(
        check("甲方应在收到发票后六十天内付款").verdict,
        Verdict::Altered
    );
    let negation = check("乙方得转让本合同");
    assert_eq!(negation.verdict, Verdict::Altered);
    assert_eq!(negation.changes[0].kind, ChangeKind::Negation);
}

#[test]
fn places_have_a_text_form() {
    let pages = |first, last| {
        let mut place = Place::default();
        place.pages = Some(first..=last);
        Some(place)
    };
    let mut both = Place::page(4);
    both.block = Some(2);
    let cases = [
        ("p12", pages(12, 12)),
        ("p4/b2", Some(both)),
        ("b7", Some(Place::block(7))),
        (", p. 12", pages(12, 12)),
        ("pp. 12-14", pages(12, 14)),
        ("page 3, note 2", pages(3, 3)),
        ("chapter 2", None),
        ("p0", None),
        ("", None),
    ];
    for (text, place) in cases {
        assert_eq!(Place::parse(text), place, "{text}");
    }
}

fn cite(id: &str, suffix: &str) -> Inline {
    let citation = Citation {
        id: id.into(),
        prefix: vec![],
        suffix: words(suffix),
        mode: CitationMode::NormalCitation,
        note_num: 0,
        hash: 0,
    };
    Inline::cite(vec![citation], words(&format!("[@{id}{suffix}]")))
}

fn sentence(parts: Vec<Vec<Inline>>) -> Block {
    let mut out = Vec::new();
    for part in parts {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        out.extend(part);
    }
    Block::Para(out)
}

fn quoted(text: &str) -> Vec<Inline> {
    vec![Inline::Quoted(QuoteType::DoubleQuote, words(text))]
}

fn report() -> Pandoc {
    doc(vec![
        h(1, "Report"),
        sentence(vec![
            words("The lease says"),
            quoted("The landlord may enter the premises"),
            vec![cite("lease", ", p. 1")],
            words("and the study says"),
            words("\u{201C}Our results suggest that moderate exercise improves sleep\u{201D}"),
            vec![cite("study", ", p. 2")],
        ]),
        sentence(vec![
            words("Sleep matters"),
            vec![cite("missing", "")],
            words("a lot."),
        ]),
        Block::BlockQuote(vec![
            p("The courts of Rotterdam decide some disputes about this lease."),
            Block::Para(vec![cite("lease", ", p. 3")]),
        ]),
        sentence(vec![words("The"), quoted("so-called"), words("rent")]),
    ])
}

#[test]
fn the_quotes_of_a_document_have_their_references() {
    let quotes = quotes_of(&report());
    let shown: Vec<(&str, Vec<&str>)> = quotes
        .iter()
        .map(|q| {
            (
                q.text.as_str(),
                q.sources.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    let expected = [
        ("The landlord may enter the premises", vec!["lease"]),
        (
            "Our results suggest that moderate exercise improves sleep",
            vec!["study"],
        ),
        ("", vec!["missing"]),
        (
            "The courts of Rotterdam decide some disputes about this lease.",
            vec!["lease"],
        ),
    ];
    assert_eq!(shown, expected);
    let verdicts: Vec<Verdict> = verify_all(&sources(), &quotes)
        .iter()
        .map(|check| check.verdict)
        .collect();
    let expected = [
        Verdict::Exact,
        Verdict::WrongPlace,
        Verdict::UnknownSource,
        Verdict::Altered,
    ];
    assert_eq!(verdicts, expected);
}

#[test]
fn a_document_is_a_source_with_blocks() {
    let source = Source::of_document("report", &report());
    let quote = Quote::new("The landlord may enter the premises")
        .from_source("report")
        .at(Place::block(2));
    let checks = verify_all(&[source], &[quote]);
    assert_eq!(
        (checks[0].verdict, checks[0].place),
        (Verdict::Exact, PlaceCheck::Correct)
    );
}

#[test]
fn the_checks_have_a_json_form() {
    let quotes = [
        Quote::new("a notice of 48 hours")
            .from_source("lease")
            .at(Place::page(1)),
        Quote::new("").from_source("study"),
    ];
    let checks = verify_all(&sources(), &quotes);
    assert_eq!(
        to_json(&quotes, &checks, None),
        "{\"schema\":\"weavon-citations/1\",\"failed\":1,\"quotes\":[\
         {\"quote\":\"a notice of 48 hours\",\"sources\":[\"lease\"],\"verdict\":\"altered\",\
         \"passes\":false,\"confidence_percent\":80,\"drift\":0,\"place\":\"correct\",\
         \"passage\":{\"source\":\"lease\",\"first_page\":1,\"last_page\":1,\
         \"bbox\":[72.0,142.0,480.0,154.0],\"text\":\"a notice of 24 hours\"},\
         \"changes\":[{\"kind\":\"number\",\"source\":\"24\",\"quote\":\"48\"}]},\
         {\"quote\":\"\",\"sources\":[\"study\"],\"verdict\":\"reference\",\"passes\":true,\
         \"confidence_percent\":100,\"drift\":0,\"place\":\"not_checked\",\"changes\":[]}]}"
    );
}

#[test]
fn the_caps_and_the_check_stop_a_check() {
    let mut options = QuoteOptions::default();
    options.limits.max_text_bytes = 100;
    let result = verify(&sources(), &[], &options, &mut || true);
    let error = CompareError::TooLarge {
        what: "bytes of text",
        limit: 100,
    };
    assert_eq!(result.unwrap_err(), error);
    let result = verify(&sources(), &[], &QuoteOptions::default(), &mut || false);
    assert_eq!(result.unwrap_err(), CompareError::Cancelled);
}

#[test]
fn a_quote_that_the_steps_do_not_reach_does_not_pass() {
    let mut options = QuoteOptions::default();
    options.limits.max_steps = 3;
    let quote = Quote::new("The landlord may enter the premises after a notice of 25 hours");
    let checks = verify(&sources(), &[quote], &options, &mut || true).unwrap();
    assert_eq!(checks[0].verdict, Verdict::Unchecked);
}
