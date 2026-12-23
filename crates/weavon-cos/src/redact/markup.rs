//! The parts of XML that a reader does not show, and the text without them.

use std::borrow::Cow;

use super::pattern::xml_units;

enum Piece<'t> {
    /// The text, the tags and the references.
    Text(&'t str),
    /// The text of a character data section.
    Data(&'t str),
    /// A comment, a processing instruction or a document type declaration.
    Markup(&'t str),
}

/// The start and the end of each markup that can split a text (XML 1.0,
/// 2.5 to 2.8).
const DELIMITERS: [(&str, &str); 4] = [
    ("<!--", "-->"),
    ("<![CDATA[", "]]>"),
    ("<?", "?>"),
    ("<!DOCTYPE", ">"),
];
const DATA: usize = 1;
const DOCUMENT_TYPE: usize = 3;

fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut found = Vec::new();
    // A search that fails one time fails for the rest of the text.
    let mut has_end = [true; DELIMITERS.len()];
    let (mut start, mut at) = (0, 0);
    while let Some(next) = text[at..].find('<') {
        at += next;
        let rest = &text[at..];
        let kind = (0..DELIMITERS.len())
            .find(|&kind| has_end[kind] && rest.starts_with(DELIMITERS[kind].0));
        let Some(kind) = kind else {
            at += 1;
            continue;
        };
        let (open, close) = DELIMITERS[kind];
        let body = &rest[open.len()..];
        let subset = match kind {
            DOCUMENT_TYPE => subset_len(body),
            _ => 0,
        };
        let Some(len) = body[subset..].find(close) else {
            has_end[kind] = false;
            continue;
        };
        found.push(Piece::Text(&text[start..at]));
        let end = open.len() + subset + len + close.len();
        found.push(match kind {
            DATA => Piece::Data(&body[..len]),
            _ => Piece::Markup(&rest[..end]),
        });
        at += end;
        start = at;
    }
    found.push(Piece::Text(&text[start..]));
    found
}

/// The length up to the end of the internal subset, which can hold `>`.
fn subset_len(body: &str) -> usize {
    let open = body.find(['[', '>']);
    match open.filter(|&at| body[at..].starts_with('[')) {
        Some(at) => body[at..].find("]>").map_or(0, |len| at + len),
        None => 0,
    }
}

/// Returns `text` as a reader shows it. The references are read, and the
/// markup that can split a text is not in the result. The second value has
/// the markup.
pub(super) fn shown(text: &str) -> (Cow<'_, str>, Vec<&str>) {
    if !text.contains(['<', '&']) {
        return (Cow::Borrowed(text), Vec::new());
    }
    let mut out = String::with_capacity(text.len());
    let mut markup = Vec::new();
    for piece in pieces(text) {
        match piece {
            Piece::Text(text) => out.extend(xml_units(text).map(|(c, _)| c)),
            Piece::Data(text) => out.push_str(text),
            Piece::Markup(text) => markup.push(text),
        }
    }
    (Cow::Owned(out), markup)
}

/// An XMP packet without the markup that can split a text.
pub(super) struct Bare<'t> {
    pub(super) text: String,
    pub(super) removed: Vec<&'t str>,
}

/// Removes each comment and instruction of a packet, and writes a character
/// data section as text. The instructions around the root element stay when
/// `is_kept` permits them.
pub(super) fn bare<'t>(packet: &'t str, is_kept: &dyn Fn(&str) -> bool) -> Bare<'t> {
    let pieces = pieces(packet);
    let is_inside = |piece: &Piece<'_>| match piece {
        Piece::Text(text) => !text.trim_matches(['\u{FEFF}', '\0']).trim().is_empty(),
        _ => false,
    };
    let first = pieces.iter().position(is_inside).unwrap_or_default();
    let last = pieces.iter().rposition(is_inside).unwrap_or_default();
    let mut text = String::with_capacity(packet.len());
    let mut removed = Vec::new();
    for (index, piece) in pieces.into_iter().enumerate() {
        match piece {
            Piece::Text(raw) => text.push_str(raw),
            Piece::Data(raw) => {
                let raw = raw.replace('&', "&amp;").replace('<', "&lt;");
                text.push_str(&raw.replace('>', "&gt;"));
            }
            Piece::Markup(raw) => {
                let is_around = !(first..=last).contains(&index);
                let is_wrapper = raw.starts_with("<?xpacket") || raw.starts_with("<?xml ");
                if is_around && is_wrapper && is_kept(raw) {
                    text.push_str(raw);
                } else {
                    removed.push(raw);
                }
            }
        }
    }
    Bare { text, removed }
}

/// Returns `true` for data that starts as an XMP packet, also when no key of
/// the PDF says so.
pub(super) fn is_packet(text: &str) -> bool {
    let text = text.trim_start_matches(['\u{FEFF}', ' ', '\t', '\r', '\n']);
    let mut starts = ["<?xpacket", "<x:xmpmeta", "<rdf:RDF"].into_iter();
    starts.any(|start| text.starts_with(start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_text_has_no_markup_that_splits_a_word() {
        let (text, markup) = shown("a<!--x-->b<?y z?>&#99;<![CDATA[<d&]]><e f='g'/><!-- h");
        assert_eq!(text, "abc<d&<e f='g'/><!-- h");
        assert_eq!(markup, ["<!--x-->", "<?y z?>"]);
        let (text, markup) = shown("<!DOCTYPE a [<!ENTITY b \"c>\">]><a/>");
        assert_eq!(text, "<a/>");
        assert_eq!(markup.len(), 1);
    }

    #[test]
    fn a_bare_packet_keeps_the_instructions_around_the_root() {
        let packet = "\u{FEFF}<?xpacket begin=\"\"?>\n<a><?xpacket b?><![CDATA[<c>]]></a><?xpacket end=\"w\"?>";
        let found = bare(packet, &|_| true);
        assert_eq!(
            found.text,
            "\u{FEFF}<?xpacket begin=\"\"?>\n<a>&lt;c&gt;</a><?xpacket end=\"w\"?>"
        );
        assert_eq!(found.removed, ["<?xpacket b?>"]);
        assert!(!bare(packet, &|_| false).text.contains("xpacket"));
    }
}
