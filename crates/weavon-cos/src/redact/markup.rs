//! The parts of XML that a reader does not show, and the text without them.

use std::borrow::Cow;

use super::pattern::xml_units;
use crate::syntax::is_one_of;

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
const DELIMITERS: &str = "<!-- -->\n<![CDATA[ ]]>\n<? ?>\n<!DOCTYPE >";
const DATA: &str = "<![CDATA[";
const DOCUMENT_TYPE: &str = "<!DOCTYPE";

fn cut(text: &str, at: usize) -> (&str, &str) {
    text.split_at_checked(at).unwrap_or((text, ""))
}

fn pieces(mut text: &str) -> Vec<Piece<'_>> {
    let mut found = Vec::new();
    let delimiters = DELIMITERS.lines().filter_map(|line| line.split_once(' '));
    let mut delimiters: Vec<_> = delimiters.collect();
    let mut from = 0;
    while let Some(next) = cut(text, from).1.find('<') {
        let at = from + next;
        let (before, rest) = cut(text, at);
        let mut starts = delimiters.iter();
        let Some(&(open, close)) = starts.find(|(open, _)| rest.starts_with(open)) else {
            from = at + 1;
            continue;
        };
        let body = cut(rest, open.len()).1;
        let subset = match open {
            DOCUMENT_TYPE => subset_len(body),
            _ => 0,
        };
        let Some(len) = cut(body, subset).1.find(close) else {
            // A search that fails one time fails for the rest of the text.
            delimiters.retain(|&(other, _)| other != open);
            from = at;
            continue;
        };
        let (markup, after) = cut(rest, open.len() + subset + len + close.len());
        found.push(Piece::Text(before));
        found.push(match open {
            DATA => Piece::Data(cut(body, len).0),
            _ => Piece::Markup(markup),
        });
        (text, from) = (after, 0);
    }
    found.push(Piece::Text(text));
    found
}

/// The length up to the end of the internal subset, which can hold `>`.
fn subset_len(body: &str) -> usize {
    let open = body.find(['[', '>']).unwrap_or_default();
    let subset = cut(body, open).1;
    let len = subset.starts_with('[').then(|| subset.find("]>"));
    len.flatten().map_or(0, |len| open + len)
}

/// The elements of a rich text that divide no words (ISO 32000-1, 12.7.3.4, and
/// the rich text of XFA).
const STYLES: &str = "a b em font i span strong sub sup u";

/// Cuts the first tag of [`STYLES`] from `text`. The result has the text before the
/// tag, the tag and the text after the tag.
fn cut_style(text: &str) -> Option<(&str, &str, &str)> {
    let is_style = |tag: &str| {
        let name = tag.strip_prefix('/').unwrap_or(tag);
        let mut parts = name.split(|c: char| c == '/' || c.is_whitespace());
        let name = parts.next().unwrap_or_default();
        let local = name.split_once(':').map_or(name, |(_, local)| local);
        !local.is_empty() && is_one_of(local.as_bytes(), STYLES)
    };
    let mut at = 0;
    loop {
        at += cut(text, at).1.find('<')?;
        at += cut(text, at).1.find('>')? + 1;
        let (before, after) = cut(text, at);
        // A `<` that starts no tag can come before the tag.
        let (before, tag) = cut(before, before.rfind('<')?);
        if is_style(tag.trim_matches(['<', '>'])) {
            return Some((before, tag, after));
        }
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
            Piece::Text(mut text) => {
                while let Some((before, tag, after)) = cut_style(text) {
                    out.extend(xml_units(before).map(|(c, _)| c));
                    markup.push(tag);
                    text = after;
                }
                out.extend(xml_units(text).map(|(c, _)| c));
            }
            Piece::Data(text) => out.push_str(text),
            Piece::Markup(text) => markup.push(text),
        }
    }
    (Cow::Owned(out), markup)
}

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
        let (text, markup) = shown("<!DOCTYPE d [<!ENTITY b \"c>\">]><d/>");
        assert_eq!(text, "<d/>");
        assert_eq!(markup.len(), 1);
    }

    #[test]
    fn the_shown_text_has_no_tag_of_a_style() {
        let (text, markup) = shown("<p>a<b>b</b><x:span\ny='1'>c</x:span><i/>d</p> 1<2 <b>e< b>");
        assert_eq!(text, "<p>abcd</p> 1<2 e< b>");
        assert_eq!(
            markup,
            ["<b>", "</b>", "<x:span\ny='1'>", "</x:span>", "<i/>", "<b>"]
        );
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
