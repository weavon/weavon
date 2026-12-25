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
