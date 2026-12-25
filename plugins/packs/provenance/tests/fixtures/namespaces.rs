//! PREMIS and METS files with many namespace declarations, in each encoding.

const PREMIS: &str = "http://www.loc.gov/premis/v3";
const METS: &str = "http://www.loc.gov/METS/";

fn utf16(text: &str, bytes: fn(u16) -> [u8; 2]) -> Vec<u8> {
    let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
    units.flat_map(bytes).collect()
}

/// Files with `count` declarations of different prefixes, on one element each or all on
/// the root element. The elements in the root element can use the first prefix.
fn texts(count: usize) -> Vec<(String, String)> {
    let mut texts = Vec::new();
    let event = "<event><eventType>fixity check</eventType></event>";
    let map = "<structMap><div TYPE=\"book\"/></structMap>";
    for (root, uri, part) in [("premis", PREMIS, event), ("mets", METS, map)] {
        let declare = |at: usize| format!(" xmlns:n{at}=\"u{at}\"");
        let elements: String = (0..count)
            .map(|at| format!("<x{}/>", declare(at)))
            .collect();
        let element = format!("<{root} xmlns=\"{uri}\">{elements}{part}</{root}>");
        texts.push((format!("{root}, {count} elements"), element));
        let declarations: String = (0..count).map(declare).collect();
        let uses = "<n0:x/><n1:x/>".repeat(3_000);
        let element = format!("<{root} xmlns=\"{uri}\"{declarations}>{uses}{part}</{root}>");
        texts.push((format!("{root}, {count} in the root"), element));
        let attributes: String = (0..6).map(|at| format!(" xml:a{at:05}=''")).collect();
        let elements = format!("<x{attributes}/>").repeat(count * 5 / 3);
        let element = format!("<{root} xmlns=\"{uri}\">{elements}{part}</{root}>");
        texts.push((format!("{root}, {count} times 10 attributes"), element));
    }
    texts
}

/// A PREMIS file with `body` before its event. The root element has the attributes
/// `attributes`, and `entities` are the declarations of the document type.
fn premis(entities: &str, attributes: &str, body: &str) -> String {
    let doctype = match entities {
        "" => String::new(),
        entities => format!("<!DOCTYPE premis [{entities}]>"),
    };
    format!(
        "{doctype}<premis xmlns=\"{PREMIS}\"{attributes}>{body}\
         <event><eventType>fixity check</eventType></event></premis>"
    )
}

/// Files that declare one prefix again and again. Each declaration has a new URI, and
/// the URIs have a long equal start and are in reverse order.
pub(crate) fn reused_prefix() -> Vec<(String, Vec<u8>)> {
    let uris = [
        ("http://ex.org/ns/0000/", [1_800, 2_000, 3_300, 27_000]),
        ("http://example.org/ns/0000/", [1_450, 1_600, 3_000, 26_000]),
    ];
    let files = uris.into_iter().flat_map(|(start, counts)| {
        counts.into_iter().flat_map(move |count: usize| {
            let element = |at| format!("<x xmlns:a=\"{start}{at:05}\"/>");
            let elements: String = (1..=count).rev().map(element).collect();
            let text = premis("", "", &elements);
            let name = format!("{count} URIs of {} bytes", start.len() + 5);
            [
                (format!("{name}, UTF-16LE"), utf16(&text, u16::to_le_bytes)),
                (format!("{name}, UTF-8"), text.into_bytes()),
            ]
        })
    });
    files.collect()
}

/// A tag with `count` attributes. The prefixes `a0`, `a1`, and so on to `prefixes` take
/// turns.
fn tag(count: usize, prefixes: usize) -> String {
    let attribute = |at| format!(" a{}:k{at:04}=\"\"", at % prefixes);
    let attributes: String = (0..count).rev().map(attribute).collect();
    format!("<x{attributes}/>")
}

/// Declarations of the prefixes of [`tag`]. The URIs have `len` bytes and a long equal
/// start.
fn declarations(prefixes: usize, len: usize) -> String {
    let start = "u".repeat(len - 2);
    let declare = |at| format!(" xmlns:a{at}=\"{start}{at:02}\"");
    (0..prefixes).map(declare).collect()
}

/// Files with many attributes that have a prefix. An entity gives the tags or the URI.
pub(crate) fn attributes() -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let sizes = [
        (200, 30),
        (500, 15),
        (1_000, 8),
        (2_000, 5),
        (2_000, 25),
        (4_000, 15),
    ];
    for (count, times) in sizes {
        let entity = format!("<!ENTITY e '{}'>", tag(count, 1));
        let text = premis(&entity, &declarations(1, 20), &"&e;".repeat(times));
        files.push((format!("{times} entities of {count} attributes"), text));
    }
    for (len, times) in [(36, 30), (36, 600), (1_000, 2), (1_000, 40)] {
        let entity = format!("<!ENTITY e '{}'>", tag(32, 32));
        let uris = declarations(32, len);
        let text = premis(&entity, &uris, &"&e;".repeat(times));
        files.push((format!("{times} entities, URIs of {len} bytes"), text));
        let text = premis("", &uris, &tag(32, 32).repeat(times));
        files.push((format!("{times} tags, URIs of {len} bytes"), text));
    }
    let uri = format!("<!ENTITY u '{}'>", "u".repeat(1_000));
    let root = " xmlns:a0=\"&u;&u;&u;&u;\"";
    for times in [1, 8] {
        let text = premis(&uri, root, &tag(400, 1).repeat(times));
        files.push((format!("{times} tags, a URI from an entity"), text));
        let entities = format!("{uri}<!ENTITY e '{}'>", tag(400, 1));
        let text = premis(&entities, root, &"&e;".repeat(times));
        files.push((format!("{times} entities, a URI from an entity"), text));
    }
    let files = files.into_iter();
    files
        .map(|(name, text)| (name, text.into_bytes()))
        .collect()
}

/// A PREMIS file whose entities give a text and an element with attributes.
pub(crate) fn small_entities() -> Vec<u8> {
    let entities = "<!ENTITY check 'fixity check'>\
                    <!ENTITY type '<eventType authority=\"local\" a0:type=\"simple\">&check;</eventType>'>";
    let event = "<event>&type;</event>".repeat(10);
    premis(entities, &declarations(1, 28), &event).into_bytes()
}

pub(crate) fn cases() -> Vec<(String, Vec<u8>)> {
    let texts = [800, 3_000, 10_000].into_iter().flat_map(texts);
    let cases = texts.flat_map(|(name, text)| {
        [
            (format!("{name}, UTF-8"), text.clone().into_bytes()),
            (format!("{name}, UTF-16LE"), utf16(&text, u16::to_le_bytes)),
            (format!("{name}, UTF-16BE"), utf16(&text, u16::to_be_bytes)),
        ]
    });
    cases.collect()
}
