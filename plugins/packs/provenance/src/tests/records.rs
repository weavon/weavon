use weavon_plugin_kit::xml::parse;
use weavon_plugin_sdk::Failure;

use super::fixtures::{METS, PREMIS, TRAIL, trail};
use super::{convert, fact, findings};
use crate::audit::Trail;
use crate::digest::Budget;
use crate::finding::{Level, MAX_FINDINGS};
use crate::preservation::mets::Mets;
use crate::preservation::premis::Premis;
use crate::spacing::{Fingerprint, trace};

#[test]
fn premis_file_gives_its_objects_events_and_agents() {
    let outline = convert(PREMIS);
    for row in [
        "td: `report-1` | file | report.txt | text/plain 1.0 | 3 | SHA-256 | `ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad`\n",
        "td: 2026-12-22T08:30:00Z | fixity check | failure | Digest compared | Weavon | report-1\n",
        "td: `weavon` | Weavon | software",
    ] {
        assert!(outline.contains(row), "{row}\n{outline}");
    }
    assert_eq!(
        findings(&outline),
        "Warning | event-1 | The event did not succeed."
    );
}

#[test]
fn premis_checks_name_each_broken_link() {
    let text = String::from_utf8_lossy(PREMIS);
    let cases = [
        (
            text.replacen(">weavon</premis:linking", ">other</premis:linking", 1),
            "Warning | event-1 | The file does not describe the agent other.",
        ),
        (
            text.replacen(">SHA-256<", ">SHA-1<", 1),
            "Error | report-1 | The SHA-1 digest is not valid.",
        ),
    ];
    for (file, expected) in cases {
        let found = findings(&convert(file.as_bytes()));
        assert!(found.contains(expected), "{found}");
    }
    let start = text.find("<premis:fixity>").expect("a digest");
    let end = text.find("</premis:fixity>").expect("a digest") + "</premis:fixity>".len();
    let found = findings(&convert(
        format!("{}{}", &text[..start], &text[end..]).as_bytes(),
    ));
    assert!(
        found.contains("report-1 | The file has no digest."),
        "{found}"
    );
}

#[test]
fn mets_file_gives_its_parts() {
    let outline = convert(METS);
    for text in [
        "term: Agent\n: plain: Example Archive, creator (organization)\n",
        "term: creator\n: plain: Zoë Müller\n",
        "td: `page1.tif` | master | image/tiff | 3 | SHA-1 | `a9993e364706816aba3e25717850c26c9cd0d89d`\n",
        "- - plain: Page 1 [i:page]\n- - - plain: `page1.tif`\n",
        "td: 2026-12-01T10:00:00Z | digitization",
    ] {
        assert!(outline.contains(text), "{text}\n{outline}");
    }
    assert_eq!(
        findings(&outline),
        "Error | page2.tif | The SHA-256 digest is not valid.\n\
         Error | F9 | The structural map names a file that does not exist."
    );
}

#[test]
fn preservation_writers_keep_each_field() {
    let document = parse(PREMIS, false).expect("the file reads");
    let premis = Premis::parse(document.root()).expect("the host has fuel");
    let written = premis.to_xml();
    let copy = parse(written.as_bytes(), false).expect("the copy reads");
    assert_eq!(Premis::parse(copy.root()), Ok(premis));

    let document = parse(METS, false).expect("the file reads");
    let mets = Mets::parse(document.root()).expect("the host has fuel");
    let written = mets.to_xml().expect("the file writes");
    let copy = parse(written.as_bytes(), false).expect("the copy reads");
    assert_eq!(Mets::parse(copy.root()), Ok(mets));
}

#[test]
fn mets_text_of_a_different_namespace_is_not_dublin_core() {
    let text = std::str::from_utf8(METS).expect("UTF-8");
    let mods = text.replace(
        "http://purl.org/dc/elements/1.1/",
        "http://www.loc.gov/mods/v3",
    );
    let outline = convert(mods.as_bytes());
    assert!(!outline.contains("Description"), "{outline}");
}

#[test]
fn digest_with_an_unknown_algorithm_is_not_checked_and_not_lost() {
    let text = std::str::from_utf8(METS).expect("UTF-8");
    let changed = text.replace("\"SHA-1\"", "\"TIGER\"");
    let found = findings(&convert(changed.as_bytes()));
    let row = "Not checked | page1.tif | The plugin does not know the algorithm TIGER.";
    assert!(found.ends_with(row), "{found}");
    let document = parse(changed.as_bytes(), false).expect("the file reads");
    let mets = Mets::parse(document.root()).expect("the host has fuel");
    assert_eq!(mets.to_xml(), Err(Failure::Malformed));
}

#[test]
fn list_keeps_an_error_after_many_passed_checks() {
    let file = trail(MAX_FINDINGS + 2);
    let (rest, last) = file.trim_end().rsplit_once('\n').expect("two lines");
    let changed = [rest, &last.replace("\"prev\":\"", "\"prev\":\"0")].join("\n");
    let trail = Trail::parse(&changed).expect("the trail reads");
    let findings = trail.check(&mut Budget::unlimited());
    assert!(findings.count(Level::Passed) > MAX_FINDINGS);
    let levels: Vec<Level> = findings.list().iter().map(|found| found.level).collect();
    assert_eq!(levels, [Level::Error]);
    assert_eq!(findings.dropped(), 0);
}

#[test]
fn trail_shows_a_change_that_it_does_not_have() {
    let outline = convert(TRAIL);
    assert_eq!(
        findings(&outline),
        "Error | Event 3 | The time is before the time of an earlier event.\n\
         Error | Event 3 | The state of memo.docx before the event is not its state after the last event. A change is not in the trail.\n\
         Error | WVN0000006 | The entry of the privilege log has no description."
    );
    for text in [
        "meta title: Redaction of matter 12\n",
        "td: 2 | 2026-12-22T08:31:00Z | zoe | redact | `memo.docx` | pages = 2, 3 | `v1` | `v2`\n",
        "th: Basis | Documents\ntd: Attorney-client | 1\ntd: Work product | 1\n",
        "td: `WVN0000004` | 2026-03-02 | email | Ada Byron | Zoë Müller, Counsel | Attorney-client | Withheld |",
    ] {
        assert!(outline.contains(text), "{text}\n{outline}");
    }
}

#[test]
fn chain_shows_each_change_of_a_line() {
    let file = trail(4);
    let outline = convert(file.as_bytes());
    assert!(outline.contains("para: 4 checks passed.\n"), "{outline}");
    let windows = file.replace('\n', "\r\n");
    assert_eq!(convert(windows.as_bytes()), outline);

    let changed = findings(&convert(file.replacen("weavon", "nobody", 1).as_bytes()));
    assert_eq!(
        changed,
        "Error | Line 2 | The digest does not match the line before."
    );
    let lines: Vec<&str> = file.lines().collect();
    let without_second = [&lines[..1], &lines[2..]].concat().join("\n");
    let found = findings(&convert(without_second.as_bytes()));
    assert_eq!(
        found,
        "Error | Line 2 | The digest does not match the line before."
    );
    let without_first = findings(&convert(lines[1..].join("\n").as_bytes()));
    assert!(
        without_first.starts_with("Error | Line 1 | "),
        "{without_first}"
    );
}

#[test]
fn single_objects_are_a_trail_or_a_privilege_log() {
    let event = convert(
        br#"{"action": "convert", "actor": "weavon", "time": "2026-12-22T10:00:00+01:00"}"#,
    );
    assert_eq!(fact(&event, "Events"), Some("1"));
    assert_eq!(
        findings(&event),
        "Not checked | Event times | The plugin checks the order of UTC times only. Other times: 1."
    );
    let log = convert(br#"[{"control_number": "A1", "basis": ""}]"#);
    assert!(log.starts_with("meta title: Privilege log\n"), "{log}");
    assert!(findings(&log).contains("Error | A1 | The entry of the privilege log has no basis."));
}

const SPACE: f64 = 2.8;
const STEP: f64 = 0.05;
const LINES: u32 = 60;
const MAX_PROBABILITY: f64 = 1e-6;

/// The measured spaces of a copy with 9 to 13 spaces on each line. `noise` is
/// the largest error of a measurement.
fn copy_for(recipient: &Fingerprint, noise: f64) -> Vec<Vec<Option<f64>>> {
    let mut numbers = super::fixtures::damage::Numbers::new(7);
    let mut space = |step: i8| {
        let error = numbers.below(2_001) as f64 / 1_000.0 - 1.0;
        Some(SPACE + f64::from(step) * STEP + error * noise)
    };
    let lines = (0..LINES).map(|line| recipient.steps(line, 9 + line as usize % 5));
    lines
        .map(|steps| steps.into_iter().map(&mut space).collect())
        .collect()
}

fn recipients() -> Vec<Fingerprint> {
    let names = (0..20).map(|number| format!("recipient {number}"));
    names
        .map(|name| Fingerprint::new(&[3; 32], &name))
        .collect()
}

#[test]
fn fingerprint_does_not_change_the_width_of_a_line() {
    let recipient = &recipients()[0];
    for spaces in 0..700 {
        let steps = recipient.steps(5, spaces);
        assert_eq!(steps.len(), spaces);
        assert_eq!(steps.iter().map(|step| i32::from(*step)).sum::<i32>(), 0);
        let changed = steps.iter().filter(|step| **step != 0).count();
        assert_eq!(changed, spaces / 2 * 2);
    }
    assert_eq!(recipient.steps(5, 40), recipient.steps(5, 40));
    assert_ne!(recipient.steps(5, 40), recipient.steps(6, 40));
}

#[test]
fn each_recipient_is_found_from_a_copy_with_measurement_errors() {
    let recipients = recipients();
    for (index, recipient) in recipients.iter().enumerate() {
        let copy = copy_for(recipient, 0.06);
        let found = trace(&recipients, &copy, LINES, MAX_PROBABILITY).expect("a recipient");
        assert_eq!((found.recipient, found.first_line), (index, 0));
        assert!(found.matches < found.pairs, "the errors change some pairs");
    }
}

#[test]
fn excerpt_with_missing_spaces_gives_its_recipient_and_its_line() {
    let recipients = recipients();
    let mut copy = copy_for(&recipients[11], 0.0);
    let mut excerpt: Vec<_> = copy.drain(31..45).collect();
    excerpt[2] = vec![None; 11];
    excerpt[5][0] = None;
    let found = trace(&recipients, &excerpt, LINES, MAX_PROBABILITY).expect("a recipient");
    assert_eq!((found.recipient, found.first_line), (11, 31));
    assert_eq!(found.matches, found.pairs);
}

#[test]
fn copy_with_no_fingerprint_or_too_few_spaces_gives_no_recipient() {
    let recipients = recipients();
    let unknown = Fingerprint::new(&[4; 32], "recipient 0");
    let copy = copy_for(&unknown, 0.0);
    assert_eq!(trace(&recipients, &copy, LINES, MAX_PROBABILITY), None);
    let equal = vec![vec![Some(SPACE); 12]; 60];
    assert_eq!(trace(&recipients, &equal, LINES, MAX_PROBABILITY), None);
    let short = &copy_for(&recipients[0], 0.0)[..3];
    assert_eq!(trace(&recipients, short, LINES, MAX_PROBABILITY), None);
    assert_eq!(trace(&[], &copy, LINES, MAX_PROBABILITY), None);
}

#[test]
fn trace_of_a_copy_with_no_line_has_no_result() {
    let recipient = Fingerprint::new(&[7; 32], "Ada");
    assert_eq!(trace(&[recipient], &[], u32::MAX, 1.0), None);
}
