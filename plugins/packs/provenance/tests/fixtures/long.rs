//! Files with one long text, with many parts in one block, or with many boxes, events, or
//! lines.

use super::archive::{FILE, tar_entry};
use super::credential::{self, Draft, actions};
use super::tampered::bag_tar;
use super::trail;

fn text_files(text: &str) -> [(&'static str, String); 8] {
    let premis = "<event><eventIdentifier><eventIdentifierType>local</eventIdentifierType>\
                  <eventIdentifierValue>1</eventIdentifierValue></eventIdentifier>\
                  <eventType>ingestion</eventType>\
                  <eventDateTime>2026-03-02T10:00:00Z</eventDateTime>\
                  <eventDetailInformation><eventDetail>";
    let mets = |division: &str| {
        format!(
            "<mets xmlns=\"http://www.loc.gov/METS/\"><structMap>\
             <div TYPE=\"book\"{division}</div></structMap></mets>"
        )
    };
    let page = "<div TYPE=\"page\" LABEL=\"Page 1\"/>";
    [
        (
            "Concordance",
            format!("þBEGBATESþ\u{14}þENDBATESþ\u{14}þTEXTþ\nþA1þ\u{14}þA1þ\u{14}þ{text}þ\n"),
        ),
        ("Opticon", format!("A1,VOL001,{text},Y,,,1\n")),
        (
            "EDRM",
            format!(
                "<Root><Batch><Documents><Document DocID=\"A1\" DocType=\"Message\"><Tags>\
                 <Tag TagName=\"#Subject\" TagDataType=\"Text\" TagValue=\"{text}\"/>\
                 </Tags></Document></Documents></Batch></Root>"
            ),
        ),
        (
            "PREMIS",
            format!(
                "<premis xmlns=\"http://www.loc.gov/premis/v3\" version=\"3.0\">{premis}{text}\
                 </eventDetail></eventDetailInformation></event></premis>"
            ),
        ),
        ("a METS label", mets(&format!(" LABEL=\"{text}\">"))),
        (
            "METS divisions",
            mets(&format!(">{}", page.repeat(text.len() / page.len()))),
        ),
        (
            "an audit trail",
            format!("{{\"action\":\"note\",\"detail\":\"{text}\"}}\n"),
        ),
        ("a manifest", format!("{}  {text}\n", "0a".repeat(32))),
    ]
}

fn unnamed_assertions(number: usize) -> Vec<u8> {
    let labels: Vec<String> = (0..number).map(|index| format!("org.a{index}")).collect();
    let other = labels.iter().map(|label| (label.as_str(), actions("a")));
    credential::store(&[Draft {
        label: "urn:c2pa:1",
        named: Vec::new(),
        other: other.collect(),
        removed: Vec::new(),
        claim: Vec::new(),
    }])
}

pub(crate) fn cases() -> Vec<(String, Vec<u8>)> {
    let mut cases = Vec::new();
    for len in [200_000, 1_000_000] {
        let files = text_files(&"a b ".repeat(len / 4));
        cases.extend(files.map(|(name, file)| (format!("{name}, {len} bytes"), file.into_bytes())));
    }
    for number in [3_206, 5_000, 38_000] {
        let name = format!("C2PA, {number} assertions");
        cases.push((name, unnamed_assertions(number)));
    }
    for number in [1_650, 2_200] {
        let lines = |line: &dyn Fn(usize) -> String| (0..number).map(line).collect::<String>();
        let missing = lines(&|at| format!("{at:064x}  data/file-{at}.txt\n"));
        let fetch = lines(&|at| format!("https://example.org/{at} 100 data/file-{at}.txt\n"));
        for (name, text) in [("manifest-sha256.txt", missing), ("fetch.txt", fetch)] {
            let entry = tar_entry(FILE, &format!("bag/{name}"), text.len(), text.as_bytes());
            cases.push((format!("{name} of {number} lines"), bag_tar(&[entry])));
        }
    }
    for number in [1_200, 16_000] {
        let name = format!("an audit trail, {number} events");
        cases.push((name, trail(number).into_bytes()));
    }
    cases
}
