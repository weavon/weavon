//! XML files whose entities have many references or give many elements, and files with
//! many expensive parts.

const EVENT: &str = "<event><eventType>fixity check</eventType></event>";
const PREMIS: &str = "premis xmlns=\"http://www.loc.gov/premis/v3\"";

/// A file with the root element `root`, the entity declarations `entities`, and `body`.
fn file(root: &str, entities: &str, body: &str) -> String {
    let (name, _) = root.split_once(' ').unwrap_or((root, ""));
    let doctype = match entities {
        "" => String::new(),
        entities => format!("<!DOCTYPE {name} [{entities}]>"),
    };
    format!("{doctype}<{root}>{body}</{name}>")
}

fn premis(entities: &str, body: &str) -> String {
    file(PREMIS, entities, &format!("{body}{EVENT}"))
}

/// Declarations of `count` entities with no text.
fn unused(count: usize) -> String {
    let declare = |at| format!("<!ENTITY d{at:03} \"\">");
    (0..count).map(declare).collect()
}

/// A PREMIS file that declares `count` entities it does not use. It uses `times` times an
/// entity that has 500 references to an entity with no text.
pub(crate) fn nested_references(count: usize, times: usize) -> Vec<u8> {
    let references = "&m;".repeat(500);
    let entities = format!(
        "{}<!ENTITY m \"\"><!ENTITY e \"{references}\">",
        unused(count)
    );
    premis(&entities, &"&e;".repeat(times)).into_bytes()
}

/// Files with many references to entities, in a document that declares many entities or
/// long names.
pub(crate) fn references() -> Vec<(String, Vec<u8>)> {
    let nested = [20, 30, 350].into_iter().map(|times| {
        let name = format!("{times} times 500 references");
        (name, nested_references(500, times))
    });
    let mut files: Vec<_> = nested.collect();
    for times in [10_000, 20_000, 300_000] {
        let entities = format!("{}<!ENTITY m \"\">", unused(500));
        let references = "&m;".repeat(times);
        let attribute = format!("<x y=\"{references}\"/>");
        for (place, body) in [("the root", references), ("an attribute", attribute)] {
            let name = format!("{times} references in {place}");
            files.push((name, premis(&entities, &body).into_bytes()));
        }
    }
    let levels = "&c;".repeat(50);
    let levels = format!("<!ENTITY c \"\"><!ENTITY b \"{levels}\">");
    let entity = format!("<!ENTITY a \"{}\">", "&b;".repeat(50));
    let entities = [unused(500), levels, entity].concat();
    let text = premis(&entities, &"&a;".repeat(200));
    files.push(("three levels of references".to_owned(), text.into_bytes()));
    for (prefix, times) in [("c", 500), ("c", 5_000), (&"p".repeat(300), 50)] {
        let declare = |at| format!("<!ENTITY {prefix}{at} \"&{prefix}{};\">", at - 1);
        let chain: String = (11..70).map(declare).collect();
        let entities = format!("<!ENTITY {prefix}10 \"\">{chain}");
        let text = premis(&entities, &format!("&{prefix}69;").repeat(times));
        let name = format!("{times} chains of names with {} bytes", prefix.len() + 2);
        files.push((name, text.into_bytes()));
    }
    let start = "p".repeat(30);
    let declare = |at| format!("<!ENTITY {start}{at:03} \"\">");
    let entities: String = (0..1_000).map(declare).collect();
    let text = premis(&entities, "").into_bytes();
    files.push(("1000 long names".to_owned(), text));
    files
}

/// A PREMIS file with `count` events, which one entity gives.
pub(crate) fn events(count: usize) -> Vec<u8> {
    let entity = format!("<!ENTITY e '{}'>", "<event/>".repeat(500));
    premis(&entity, &"&e;".repeat(count / 500)).into_bytes()
}

/// The first part of a body, an element, the last part, and the numbers of the element.
type Stream = (&'static str, &'static str, &'static str, &'static [usize]);

/// Files with the root element `root` that have an element of `streams` many times. An
/// entity gives the elements, or the file has them.
fn elements(root: &str, streams: &[Stream]) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    for &(start, element, end, counts) in streams {
        let entity = format!("<!ENTITY e '{}'>", element.repeat(500));
        for &count in counts {
            let bodies = [
                ("an entity", entity.as_str(), "&e;".repeat(count / 500)),
                ("the file", "", element.repeat(count)),
            ];
            for (source, entities, body) in bodies {
                let text = file(root, entities, &format!("{start}{body}{end}"));
                let name = format!("{count} times {start}{element} from {source}");
                files.push((name, text.into_bytes()));
            }
        }
    }
    files
}

/// PREMIS files with many equal elements.
pub(crate) fn premis_streams() -> Vec<(String, Vec<u8>)> {
    let streams: [Stream; 4] = [
        ("", "<event/>", EVENT, &[3_500, 7_500, 75_000]),
        ("", "<object/>", EVENT, &[5_500, 15_000, 75_000]),
        ("", "<agent/>", EVENT, &[7_500, 15_000]),
        (
            "<event>",
            "<linkingObjectIdentifier/>",
            "</event>",
            &[4_000, 8_000],
        ),
    ];
    elements(PREMIS, &streams)
}

/// METS files and EDRM load files with many equal elements.
pub(crate) fn mets_and_edrm_streams() -> Vec<(String, Vec<u8>)> {
    let mets: [Stream; 4] = [
        (
            "<fileSec>",
            "<file/>",
            "</fileSec><structMap><div/></structMap>",
            &[3_500, 4_000, 7_500, 75_000],
        ),
        (
            "<fileSec>",
            "<file ID=\"a\"/>",
            "</fileSec><structMap><div/></structMap>",
            &[55_000],
        ),
        (
            "<metsHdr>",
            "<agent/>",
            "</metsHdr><structMap><div/></structMap>",
            &[5_500, 15_000, 65_000],
        ),
        (
            "<amdSec><xmlData>",
            "<event/>",
            "</xmlData></amdSec><structMap><div/></structMap>",
            &[3_500, 7_500, 75_000],
        ),
    ];
    let mut files = elements("mets xmlns=\"http://www.loc.gov/METS/\"", &mets);
    let folders: Stream = (
        "<Batch><Folders>",
        "<Folder/>",
        "</Folders></Batch>",
        &[15_000],
    );
    files.extend(elements("Root", &[folders]));
    files
}

/// PREMIS files with many names or references that need much fuel, and a file with many
/// findings that have the same long name.
pub(crate) fn expensive_parts() -> Vec<(String, Vec<u8>)> {
    let zeros = format!("<x>&#x{}41;</x>", "0".repeat(150));
    let element = format!("<{}/>", "é".repeat(150));
    let attribute = format!("<x {}=\"\"/>", "é".repeat(24));
    let parts = [
        ("character references", zeros, 1_200),
        ("long element names", element, 500),
        ("long attribute names", attribute, 1_770),
    ];
    let files = parts.map(|(name, part, count)| (name, premis("", &part.repeat(count))));
    let name = "u".repeat(80_000);
    let links = "<linkingAgentIdentifier/>".repeat(700);
    let event = format!("<event><eventType>{name}</eventType>{links}</event>");
    let findings = ("findings of one event", premis("", &event));
    let files = files.into_iter().chain([findings]);
    files
        .map(|(name, text)| (name.to_owned(), text.into_bytes()))
        .collect()
}
