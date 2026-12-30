//! The parts of XML that a reader does not show, and the text without them.

use crate::gather::Gather as _;
use std::borrow::Cow;
use std::ops::Range;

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
const DELIMITERS: &str = "<!-- -->\n<![CDATA[ ]]>\n<? ?>\n<!DOCTYPE >";
const DATA: &str = "<![CDATA[";
const DOCUMENT_TYPE: &str = "<!DOCTYPE";

fn cut(text: &str, at: usize) -> (&str, &str) {
    text.split_at_checked(at).unwrap_or((text, ""))
}

fn pieces(mut text: &str) -> Vec<Piece<'_>> {
    let mut found = Vec::new();
    let delimiters = DELIMITERS.lines().filter_map(|line| line.split_once(' '));
    let mut delimiters: Vec<_> = delimiters.gather();
    let mut from = 0;
    let mut can_close_subset = true;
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
            DOCUMENT_TYPE if can_close_subset => {
                let len = subset_len(body);
                can_close_subset = len.is_some();
                len.unwrap_or_default()
            }
            _ => 0,
        };
        let Some(len) = cut(body, subset).1.find(close) else {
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
fn subset_len(body: &str) -> Option<usize> {
    let open = body.find(['[', '>']).unwrap_or_default();
    let subset = cut(body, open).1;
    match subset.starts_with('[') {
        true => Some(open + subset.find("]>")?),
        false => Some(0),
    }
}

/// The elements in a line of text: the rich text of a PDF (ISO 32000-1, 12.7.3.4), the
/// rich text of XFA, and HTML.
const INLINE_ELEMENTS: &str = "a abbr acronym b bdi bdo big br cite code data del dfn em embed font i img \
    input ins kbd mark nobr q rb rp rt rtc ruby s samp small span strike strong sub sup time tt u \
    var wbr";

pub(crate) fn is_inline_element(local: &str) -> bool {
    let mut names = INLINE_ELEMENTS.split_ascii_whitespace();
    names.any(|known| known.eq_ignore_ascii_case(local))
}

pub(super) fn inline_tag_len(text: &str) -> Option<usize> {
    let tag = text.strip_prefix('<')?;
    let name = tag.strip_prefix('/').unwrap_or(tag);
    let end = name.find(|c: char| matches!(c, '/' | '<' | '>') || c.is_whitespace())?;
    let name = cut(name, end).0;
    let local = name.split_once(':').map_or(name, |(_, local)| local);
    if !is_inline_element(local) {
        return None;
    }
    let mut quote = None;
    let is_end = |(_, c): &(usize, char)| match quote {
        Some(open) => {
            quote = quote.filter(|_| *c != open);
            false
        }
        None => {
            quote = matches!(c, '"' | '\'').then_some(*c);
            matches!(c, '<' | '>')
        }
    };
    let closes = |(at, c): (usize, char)| (c == '>').then_some(at + 2);
    let end_after_quotes = tag.char_indices().find(is_end).and_then(closes);
    let first_end = || tag.char_indices().find(|(_, c)| matches!(c, '<' | '>'));
    end_after_quotes.or_else(|| closes(first_end()?))
}

/// Cuts the first tag of [`INLINE_ELEMENTS`] from `text`. The result has the text before the
/// tag, the tag and the text after the tag.
fn cut_inline_tag(text: &str) -> Option<(&str, &str, &str)> {
    let mut starts = text.match_indices('<').map(|(at, _)| at);
    let (at, len) = starts.find_map(|at| Some((at, inline_tag_len(cut(text, at).1)?)))?;
    let (before, rest) = cut(text, at);
    let (tag, after) = cut(rest, len);
    Some((before, tag, after))
}

pub(super) const MARKUP_DIVIDER: char = '\u{200B}';

/// An `@` is in no word, so a divider next to it shows no new word.
fn divides(before: Option<char>, after: Option<char>) -> bool {
    let is_in_no_word = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '@');
    let is_word_edge = |c: Option<char>| c.is_some_and(|c| !is_in_no_word(c));
    is_word_edge(before) && is_word_edge(after)
}

pub(super) struct Shown<'t> {
    pub(super) text: Cow<'t, str>,
    pub(super) markup: Vec<&'t str>,
}

pub(super) fn shown(text: &str) -> Shown<'_> {
    shown_with(text, false)
}

/// A string that is no XML shows a character reference as it is, so a word can end there. A
/// divider shows that end. A match can go across a markup and end at a reference. A string with
/// both thus comes as two texts.
pub(super) fn shown_in_string(text: &str) -> Vec<String> {
    let Shown { text: read, markup } = shown(text);
    let divided = shown_with(text, true).text;
    let mut texts = if divided != read && read.contains(MARKUP_DIVIDER) {
        vec![read.into_owned(), text.to_owned()]
    } else {
        let references = raw_references(text).map(str::to_owned);
        std::iter::once(divided.into_owned())
            .chain(references)
            .collect()
    };
    texts.extend(markup.into_iter().map(str::to_owned));
    texts
}

fn raw_references(text: &str) -> impl Iterator<Item = &str> {
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '&' | '#' | ';');
    let is_reference = |(_, unit): (char, &str)| unit.len() > 1 && unit.starts_with('&');
    text.split(move |c| !is_part(c))
        .filter(move |part| xml_units(part).any(is_reference))
}

fn shown_with(text: &str, divides_at_references: bool) -> Shown<'_> {
    let mut markup = Vec::new();
    if !text.contains(['<', '&']) {
        return Shown {
            text: Cow::Borrowed(text),
            markup,
        };
    }
    let mut out = String::with_capacity(text.len());
    let continues = |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | '_' | '+');
    let mut add = |units: &mut dyn Iterator<Item = (char, &str)>| {
        let mut is_edge = true;
        for (c, unit) in units {
            let joins = divides_at_references && unit.len() > c.len_utf8() && continues(c);
            if (is_edge || joins) && divides(out.chars().next_back(), Some(c)) {
                out.push(MARKUP_DIVIDER);
            }
            out.push(c);
            is_edge = joins;
        }
    };
    for piece in pieces(text) {
        match piece {
            Piece::Text(mut text) => {
                while let Some((before, tag, after)) = cut_inline_tag(text) {
                    add(&mut xml_units(before));
                    markup.push(tag);
                    text = after;
                }
                add(&mut xml_units(text));
            }
            Piece::Data(text) => add(&mut text.chars().map(|c| (c, ""))),
            Piece::Markup(text) => markup.push(text),
        }
    }
    Shown {
        text: Cow::Owned(out),
        markup,
    }
}

fn push_after_markup(text: &mut String, new: &str, markup_divider: &str) {
    if divides(text.chars().next_back(), new.chars().next()) {
        text.push_str(markup_divider);
    }
    text.push_str(new);
}

/// The places must be in the order of the text and must not overlap.
pub(super) fn without(text: &str, places: &[Range<usize>], markup_divider: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for place in places {
        let before = text.get(at..place.start).unwrap_or_default();
        push_after_markup(&mut out, before, markup_divider);
        at = place.end;
    }
    push_after_markup(&mut out, text.get(at..).unwrap_or_default(), markup_divider);
    out
}

pub(super) struct Bare<'t> {
    pub(super) text: String,
    pub(super) removed: Vec<&'t str>,
}

/// Removes each comment and instruction of a packet, and writes a character
/// data section as text. The instructions around the root element stay when
/// `is_kept` permits them.
pub(super) fn bare<'t>(
    packet: &'t str,
    markup_divider: &str,
    is_kept: &dyn Fn(&str) -> bool,
) -> Bare<'t> {
    let pieces = pieces(packet);
    let is_inside = |piece: &Piece<'_>| match piece {
        Piece::Text(text) => !text.trim_matches(['\u{FEFF}', '\0']).trim().is_empty(),
        _ => false,
    };
    let first = pieces.iter().position(is_inside).unwrap_or_default();
    let last = pieces.iter().rposition(is_inside).unwrap_or_default();
    let mut text = String::with_capacity(packet.len());
    let mut removed = Vec::new();
    let add = |text: &mut String, new: &str| push_after_markup(text, new, markup_divider);
    for (index, piece) in pieces.into_iter().enumerate() {
        match piece {
            Piece::Text(raw) => add(&mut text, raw),
            Piece::Data(raw) => {
                let raw = raw.replace('&', "&amp;").replace('<', "&lt;");
                add(&mut text, &raw.replace('>', "&gt;"));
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
        let found = shown("a<!--x-->b<?y z?>&#99;<![CDATA[<d&]]><e f='g'/><!-- h");
        assert_eq!(found.text, "a\u{200B}b\u{200B}c<d&<e f='g'/><!-- h");
        assert_eq!(found.markup, ["<!--x-->", "<?y z?>"]);
        let found = shown("<!DOCTYPE d [<!ENTITY b \"c>\">]><d/>");
        assert_eq!(found.text, "<d/>");
        assert_eq!(found.markup.len(), 1);
    }

    #[test]
    fn the_shown_text_has_no_tag_of_a_style() {
        let found = shown("<p>a<b>b</b><x:span\ny='1'>c</x:span><i/>d</p> 1<2 <b>e< b>");
        assert_eq!(found.text, "<p>a\u{200B}b\u{200B}c\u{200B}d</p> 1<2 e< b>");
        assert_eq!(
            found.markup,
            ["<b>", "</b>", "<x:span\ny='1'>", "</x:span>", "<i/>", "<b>"]
        );
    }

    #[test]
    fn a_quoted_value_ends_no_tag() {
        for tag in [
            "<SPAN title=\"a>b\">",
            "<Mark a='\">' b=\"'>\">",
            "<b a=\">",
            "<code/>",
        ] {
            let text = format!("a{tag}b");
            let found = shown(&text);
            assert_eq!(
                (&*found.text, &found.markup[..]),
                ("a\u{200B}b", &[tag][..])
            );
        }
        assert_eq!(shown("a<b \"<c>d").text, "a<b \"<c>d");
    }

    #[test]
    fn a_divider_stands_only_between_two_characters_of_a_text() {
        let found = shown("<p>one <b>two</b> three</p><p>a<!--x--><i>b</i>, c&amp;d</p>e");
        assert_eq!(
            found.text,
            "<p>one two three</p><p>a\u{200B}b\u{200B}, c&d</p>e"
        );
    }

    #[test]
    fn a_bare_packet_keeps_the_instructions_around_the_root() {
        let packet = "\u{FEFF}<?xpacket begin=\"\"?>\n<a><?xpacket b?><![CDATA[<c>]]></a><?xpacket end=\"w\"?>";
        let found = bare(packet, "", &|_| true);
        assert_eq!(
            found.text,
            "\u{FEFF}<?xpacket begin=\"\"?>\n<a>&lt;c&gt;</a><?xpacket end=\"w\"?>"
        );
        assert_eq!(found.removed, ["<?xpacket b?>"]);
        assert!(!bare(packet, "", &|_| false).text.contains("xpacket"));
        let found = bare("<a>b<!--x-->c<!--x--><d/></a>", "|", &|_| true);
        assert_eq!(found.text, "<a>b|c<d/></a>");
    }
}
