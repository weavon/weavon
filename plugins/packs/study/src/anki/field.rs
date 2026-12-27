//! The text of a note field, which is HTML from the editor of Anki with the
//! marks of Anki in it.
//!
//! | Mark | Meaning |
//! | --- | --- |
//! | `{{c1::text::hint}}` | a cloze deletion, with or without a hint |
//! | `[sound:name.mp3]` | a sound or a video |
//! | `\(x\)`, `[$]x[/$]` | a formula in a line |
//! | `\[x\]`, `[$$]x[/$$]`, `[latex]x[/latex]` | a formula in its own line |

use std::collections::BTreeSet;

use weavon_archive::xml::{QName, XmlElement, XmlNode};
use weavon_ast::{Block, Inline, MathType, Text};
use weavon_core::shared::numeric_entity;
use weavon_plugin_kit::doc::{concat, copy, push_word, text_cell, trim_end, words};
use weavon_plugin_kit::entity;
use weavon_plugin_kit::markup::{Dialect, MAX_NODES, Role, Walker, html_role};
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{Work, can_hold, push};
use weavon_plugin_kit::xml::all_text;
use weavon_plugin_sdk::{Failure, has_room, proceed};

/// The mark between the fields of a note.
pub(super) const FIELD_MARK: char = '\u{1F}';

const MAX_DEPTH: usize = 32;
const CLOZE: &str = "cloze";
const SOUND: &str = "sound";
const FORMULA: &str = "formula";
const DISPLAY: &str = "display";

const EMPTY_ELEMENTS: [&str; 8] = ["br", "img", "hr", "input", "wbr", "meta", "link", "col"];

const FORMULAS: [(&str, &str, &str); 5] = [
    ("\\(", "\\)", FORMULA),
    ("\\[", "\\]", DISPLAY),
    ("[$]", "[/$]", FORMULA),
    ("[$$]", "[/$$]", DISPLAY),
    ("[latex]", "[/latex]", DISPLAY),
];

/// The measured fuel to write a byte and a word of a text with no mark, and of
/// a text with marks, which becomes a tree.
const UNITS_PER_BYTE: u64 = 45;
const UNITS_PER_WORD: u64 = 200;
const UNITS_PER_TREE: u64 = 4_000;
const UNITS_PER_TREE_BYTE: u64 = 120;
const UNITS_PER_TREE_WORD: u64 = 450;
/// The measured fuel to compare an open element with the names that a tag can
/// end. The fuel of a tag has the fuel of `USUAL_LEVELS` elements.
const UNITS_PER_LEVEL: u64 = 60;
const UNITS_PER_LEVEL_NAME: u64 = 35;
const USUAL_LEVELS: u64 = 8;

/// The bytes that need more fuel than a letter, or that end a field.
const HAS_UNITS: [bool; 256] = {
    let mut has_units = [false; 256];
    let mut byte = 0;
    while byte < 0x80_u8 {
        has_units[byte as usize] = is_mark(byte)
            || matches!(
                byte,
                b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'=' | b'/' | b'}'
            );
        byte += 1;
    }
    has_units
};

/// The texts of a note that have a mark. The other texts are only words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Marks {
    /// One bit for each field. The last bit is for field 63 and all the fields after it.
    fields: u64,
    pub(super) in_tags: bool,
}

impl Marks {
    const fn bit(field: usize) -> u64 {
        const LAST: usize = 63;
        1 << if field < LAST { field } else { LAST }
    }

    pub(super) const fn has(self, field: usize) -> bool {
        self.fields & Marks::bit(field) != 0
    }
}

/// The measured fuel to write the texts of a note.
#[derive(Debug, Default)]
pub(super) struct Units {
    /// The fuel of the words and the marks.
    pub(super) steps: u64,
    pub(super) fields: usize,
    pub(super) marks: Marks,
    /// A name needs the table of [`entity::needs_table`].
    pub(super) needs_table: bool,
    bytes: usize,
    tree_bytes: usize,
}

impl Units {
    /// Adds a text with one field or more. The count stops when it has more than
    /// `max` units, because the note then passes the limit.
    pub(super) fn add(&mut self, mut text: &str, max: u64) {
        while self.steps <= max
            && proceed(0)
            && let Some(rest) = self.add_field(text.as_bytes(), max)
        {
            text = text.get(text.len() - rest..).unwrap_or_default();
        }
    }

    /// Adds the tags of the note.
    pub(super) fn add_tags(&mut self, tags: &str, max: u64) {
        let of_fields = std::mem::take(&mut self.marks);
        let fields = self.fields;
        self.add(tags, max);
        // The mark between two fields is not a word.
        let has_field_mark = self.fields > fields + 1;
        self.marks = Marks {
            in_tags: has_field_mark || self.marks != Marks::default(),
            ..of_fields
        };
    }

    /// Adds the first field, and gives the length of the text after its end.
    fn add_field(&mut self, text: &[u8], max: u64) -> Option<usize> {
        /// The number of bytes that the count reads between two questions to the host.
        const ASKED_BYTES: usize = 1 << 10;
        let (mut words, mut marks) = (1, 0);
        let (mut is_tree, mut is_in_tag, mut has_end) = (false, false, false);
        let mut rest = text;
        let mut ask_at = ASKED_BYTES;
        let mut can_read = |read: usize| {
            if read < ask_at {
                return true;
            }
            ask_at = read + ASKED_BYTES;
            proceed(0)
        };
        let bytes = |rest: &[u8]| (text.len() - rest.len()) as u64 * UNITS_PER_BYTE;
        while marks + words * UNITS_PER_WORD + bytes(rest) <= max
            && can_read(text.len() - rest.len())
            && let Some(at) = rest.iter().position(|&byte| HAS_UNITS[usize::from(byte)])
            && let Some((&byte, next)) = rest.get(at..).and_then(<[u8]>::split_first)
        {
            rest = next;
            if byte == FIELD_MARK as u8 {
                has_end = true;
                break;
            }
            is_tree |= is_mark(byte);
            self.needs_table |= byte == b'&' && entity::needs_table(next);
            marks += match byte {
                b' ' | b'\t' | b'\n' | b'\r' => {
                    words += 1;
                    0
                }
                b'<' => {
                    is_in_tag = next.first().is_some_and(u8::is_ascii_alphabetic);
                    match next {
                        [b'b', b'r', ..] => 2_300,
                        [b'b' | b'i' | b'u' | b's', b'>', ..] | [b's', b'p', ..] => 3_000,
                        _ if is_in_tag => 5_900,
                        _ => 1_700,
                    }
                }
                b'>' => {
                    is_in_tag = false;
                    70
                }
                b'=' if is_in_tag => 2_600,
                b'/' if is_in_tag => 350,
                b'=' | b'/' => 70,
                b'}' if next.first() == Some(&b'}') => 8_000,
                b'}' => 120,
                b'&' if next.starts_with(b"nbsp") => 1_600,
                b'&' if next.first().is_some_and(u8::is_ascii_alphabetic) => 4_500,
                b'&' => 1_100,
                b'\\' if matches!(next, [b'(' | b')' | b'[' | b']', ..]) => 2_750,
                b'[' if matches!(next, [b's' | b'l' | b'$', ..]) => 5_700,
                b'[' | b'\\' => 800,
                _ => 250,
            };
        }
        let len = if has_end {
            text.len() - rest.len()
        } else {
            text.len()
        };
        if is_tree {
            self.marks.fields |= Marks::bit(self.fields);
            self.steps += if words > MAX_NODES as u64 {
                max
            } else {
                UNITS_PER_TREE + words * UNITS_PER_TREE_WORD + marks
            };
            self.tree_bytes += len;
        } else {
            self.steps += words * UNITS_PER_WORD + marks;
            self.bytes += len;
        }
        self.fields += 1;
        has_end.then_some(rest.len())
    }

    pub(super) fn total(&self) -> u64 {
        self.steps + self.of_bytes(usize::MAX)
    }

    /// The bytes, but `max` or less.
    pub(super) fn len(&self, max: usize) -> usize {
        max.min(self.bytes + self.tree_bytes)
    }

    /// The fuel to write the bytes, but of `max` bytes or less.
    pub(super) fn of_bytes(&self, max: usize) -> u64 {
        let tree_bytes = self.tree_bytes.min(max);
        let bytes = self.bytes.min(max - tree_bytes);
        tree_bytes as u64 * UNITS_PER_TREE_BYTE + bytes as u64 * UNITS_PER_BYTE
    }
}

/// A text with one of these bytes is not only words.
const fn is_mark(byte: u8) -> bool {
    matches!(byte, 0..=0x08 | 0x0B | 0x0C | 0x0E..0x20 | b'"' | b'&' | b'<' | b'[' | b'\\' | b'{')
}

pub(super) fn blocks(html: &str, work: &Work) -> Result<Vec<Block>, Failure> {
    if next_mark(html).is_none() {
        return Ok(text_cell(html));
    }
    let mut blocks = Walker::new(&Field).blocks(&nodes(html, work)?, 1)?;
    if let [Block::Para(inlines)] = blocks.as_mut_slice() {
        blocks = vec![Block::Plain(std::mem::take(inlines))];
    }
    Ok(blocks)
}

struct Field;

impl Dialect for Field {
    fn role(&self, element: &XmlElement) -> Role {
        match element.name.local.as_str() {
            CLOZE => Role::Span(CLOZE),
            SOUND => Role::Link("href"),
            FORMULA | DISPLAY | "rt" => Role::Custom,
            "rp" => Role::Skip,
            name => html_role(name),
        }
    }

    fn custom(&self, element: &XmlElement) -> Vec<Inline> {
        let text = all_text(element);
        let formula = || copy(text.trim()).into();
        match element.name.local.as_str() {
            FORMULA => vec![Inline::Math(MathType::InlineMath, formula())],
            DISPLAY => vec![Inline::Math(MathType::DisplayMath, formula())],
            _ => {
                let mut reading = words(&concat(&["(", &text, ")"]));
                trim_end(&mut reading);
                reading
            }
        }
    }
}

fn name(local: &str) -> QName {
    QName {
        ns: None,
        prefix: None,
        local: local.into(),
    }
}

fn element(local: &str) -> XmlElement {
    XmlElement {
        name: name(local),
        attrs: Vec::new(),
        children: Vec::new(),
        ns_decls: Vec::new(),
    }
}

struct Tree {
    open: Vec<XmlElement>,
    text: String,
    missing: Vec<&'static str>,
    /// The fuel to look through many open elements.
    units: u64,
}

fn next_mark(text: &str) -> Option<usize> {
    let is_mark = |byte: &u8| matches!(byte, b'<' | b'&' | b'\\' | b'[' | b'{' | b'}');
    text.as_bytes().iter().position(is_mark)
}

fn nodes(html: &str, work: &Work) -> Result<Vec<XmlNode>, Failure> {
    let mut text = String::new();
    if !has_room(text.try_reserve_exact(html.len())) {
        return Err(Failure::Limit);
    }
    let mut tree = Tree {
        open: vec![element("")],
        text,
        missing: Vec::new(),
        units: 0,
    };
    let mut rest = html;
    while let Some(at) = next_mark(rest) {
        let (text, marked) = rest.split_at(at);
        tree.text.push_str(text);
        if !proceed(0) {
            return Err(Failure::Limit);
        }
        rest = match tree.mark(marked) {
            Some(after) => after,
            None => {
                let (mark, after) = marked.split_at(1);
                tree.text.push_str(mark);
                after
            }
        };
        work.spend(1, std::mem::take(&mut tree.units))?;
    }
    tree.text.push_str(rest);
    tree.close(0);
    let root = tree.open.pop();
    Ok(root.map(|root| root.children).unwrap_or_default())
}

impl Tree {
    fn mark<'t>(&mut self, text: &'t str) -> Option<&'t str> {
        if text.starts_with('<') {
            return self.tag(text);
        }
        if text.starts_with('&') {
            let (character, after) = reference(text)?;
            self.text.push_str(&character);
            return Some(after);
        }
        if text.starts_with("}}") {
            let cloze = self.innermost(&[CLOZE], &[])?;
            self.end_cloze(cloze);
            return text.get(2..);
        }
        if text.starts_with("{{") {
            let (numbers, after) = cloze_start(text)?;
            let mut cloze = element(CLOZE);
            cloze.attrs.push((name(CLOZE), numbers.into()));
            self.push(cloze);
            return Some(after);
        }
        if let Some((file, after)) = self.enclosed(text, "[sound:", "]") {
            let file = plain(file);
            let mut sound = element(SOUND);
            sound.attrs.push((name("href"), copy(&file).into()));
            sound.children.push(XmlNode::Text(file.into()));
            self.child(sound);
            return Some(after);
        }
        for (start, end, kind) in FORMULAS {
            if let Some((content, after)) = self.enclosed(text, start, end) {
                let mut formula = element(kind);
                let content = plain(&without_clozes(content));
                formula.children.push(XmlNode::Text(content.into()));
                self.child(formula);
                return Some(after);
            }
        }
        None
    }

    fn enclosed<'t>(
        &mut self,
        text: &'t str,
        start: &str,
        end: &'static str,
    ) -> Option<(&'t str, &'t str)> {
        let content = text.strip_prefix(start)?;
        if self.missing.contains(&end) {
            return None;
        }
        let found = content.split_once(end);
        if found.is_none() {
            self.missing.push(end);
        }
        found
    }

    fn flush(&mut self) {
        if self.text.is_empty() {
            return;
        }
        let mut text = Text::default();
        push_word(&mut text, &self.text);
        self.text.clear();
        self.add(XmlNode::Text(text));
    }

    fn child(&mut self, child: XmlElement) {
        self.flush();
        self.add(XmlNode::Element(child));
    }

    /// Adds `node` to the innermost open element.
    fn add(&mut self, node: XmlNode) {
        if let Some(parent) = self.open.last_mut() {
            // A failure stops the run, so no caller has to know it.
            let _ = push(&mut parent.children, node);
        }
    }

    fn push(&mut self, element: XmlElement) {
        self.flush();
        if self.open.len() < MAX_DEPTH {
            self.open.push(element);
        }
    }

    fn close(&mut self, place: usize) {
        self.flush();
        while self.open.len() > place.max(1)
            && let Some(child) = self.open.pop()
        {
            self.child(child);
        }
    }

    fn innermost(&mut self, names: &[&str], walls: &[&str]) -> Option<usize> {
        let mut found = None;
        let mut levels = 0;
        for (place, element) in self.open.iter().enumerate().skip(1).rev() {
            let name = element.name.local.as_str();
            if walls.contains(&name) {
                break;
            }
            if names.contains(&name) {
                found = Some(place);
                break;
            }
            levels += 1;
        }
        let units = UNITS_PER_LEVEL + (names.len() + walls.len()) as u64 * UNITS_PER_LEVEL_NAME;
        self.units += units * u64::saturating_sub(levels, USUAL_LEVELS);
        found
    }

    /// Ends a cloze deletion. The text after its first `::` is the hint.
    fn end_cloze(&mut self, place: usize) {
        self.close(place + 1);
        let Some(mut cloze) = self.open.pop() else {
            return;
        };
        if let Some(XmlNode::Text(text)) = cloze.children.last_mut()
            && let Some((answer, hint)) = text.split_once("::")
            && can_hold(text.len())
        {
            cloze.attrs.push((name("hint"), hint.into()));
            *text = answer.into();
        }
        // Not all output formats show the span.
        let mut strong = element("b");
        strong.children = std::mem::take(&mut cloze.children);
        cloze.children.push(XmlNode::Element(strong));
        self.child(cloze);
    }

    fn tag<'t>(&mut self, text: &'t str) -> Option<&'t str> {
        const LONG_NAME: usize = 1 << 10;
        if let Some(comment) = text.strip_prefix("<!--") {
            // Authors write `:<!-- -->:` for two colons that start no hint.
            self.flush();
            return Some(comment.split_once("-->").map_or("", |(_, after)| after));
        }
        let body = text.get(1..)?;
        let (is_end, body) = match body.strip_prefix('/') {
            Some(body) => (true, body),
            None => (false, body),
        };
        if !body.starts_with(|c: char| c.is_ascii_alphabetic()) || self.missing.contains(&">") {
            return None;
        }
        let name_end = body.find(|c: char| !c.is_ascii_alphanumeric());
        let (name, attributes) = body.split_at(name_end.unwrap_or(body.len()));
        if name.len() > LONG_NAME && !can_hold(2 * name.len()) {
            return None;
        }
        let name = name.to_ascii_lowercase();
        let mut tag = element(&name);
        let Some(after) = read_attributes(attributes, &mut tag) else {
            self.missing.push(">");
            return None;
        };
        if is_end {
            if let Some(place) = self.innermost(&[&name], &[]) {
                self.close(place);
            }
            return Some(after);
        }
        let (ended, walls): (&[&str], &[&str]) = match name.as_str() {
            "li" => (&["li"], &["ul", "ol"]),
            "dt" | "dd" => (&["dt", "dd"], &["dl"]),
            "td" | "th" => (&["td", "th"], &["tr", "table"]),
            "tr" => (&["tr"], &["table"]),
            "p" | "div" | "ul" | "ol" | "table" | "pre" | "blockquote" => {
                (&["p"], &["div", "li", "td", "th", "dd", "blockquote"])
            }
            "script" | "style" => {
                let end = after.find(&format!("</{name}"));
                return Some(end.and_then(|end| after.get(end..)).unwrap_or(""));
            }
            _ => (&[], &[]),
        };
        if let Some(place) = self.innermost(ended, walls) {
            self.close(place);
        }
        if EMPTY_ELEMENTS.contains(&name.as_str()) {
            self.child(tag);
        } else {
            self.push(tag);
        }
        Some(after)
    }
}

fn read_attributes<'t>(text: &'t str, tag: &mut XmlElement) -> Option<&'t str> {
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            return Some(after);
        }
        let name_end = rest.find(|c: char| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'));
        // A name can start with an equals sign in a damaged tag.
        let (attribute, after) = rest.split_at(name_end?.max(1));
        rest = after.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let Some(after) = rest.strip_prefix('=') else {
            continue;
        };
        let after = after.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
        let value = match quote {
            Some(quote) => {
                let (value, after) = after.get(1..)?.split_once(quote)?;
                rest = after;
                value
            }
            None => {
                let end = after.find(|c: char| c.is_ascii_whitespace() || c == '>');
                let (value, after) = after.split_at(end?);
                rest = after;
                value
            }
        };
        let known = ["href", "src", "alt"];
        let known = known
            .into_iter()
            .find(|known| attribute.eq_ignore_ascii_case(known));
        if let Some(attribute) = known {
            let value = plain(value);
            if attribute == "alt" && tag.name.local == "img" {
                tag.children.push(XmlNode::Text(copy(&value).into()));
            }
            tag.attrs.push((name(attribute), value.into()));
        }
    }
}

fn reference(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('&')?;
    let end = body
        .bytes()
        .take(entity::MAX_LEN)
        .position(|byte| byte == b';')?;
    let (name, after) = body.split_at(end + 1);
    let character = match name.strip_prefix('#') {
        Some(number) => {
            let number = number.strip_suffix(';')?;
            let character = match number.strip_prefix(['x', 'X']) {
                Some(hex) => numeric_entity(hex, true),
                None => numeric_entity(number, false),
            };
            character?.to_string()
        }
        None if name[..end].bytes().all(|byte| byte.is_ascii_alphanumeric()) => {
            entity::named(name)?.to_owned()
        }
        None => return None,
    };
    Some((character, after))
}

pub(crate) fn plain(html: &str) -> String {
    let mut out = String::new();
    if !has_room(out.try_reserve_exact(html.len())) {
        return out;
    }
    let last_end = html.rfind('>').unwrap_or(0);
    let mut rest = html;
    while let Some(at) = rest.find(['<', '&']) {
        let (text, marked) = rest.split_at(at);
        out.push_str(text);
        let has_end = html.len() - marked.len() < last_end;
        if has_end && let Some(after) = after_tag(marked) {
            out.push(' ');
            rest = after;
        } else if let Some((character, after)) = reference(marked) {
            out.push_str(&character);
            rest = after;
        } else {
            let (mark, after) = marked.split_at(1);
            out.push_str(mark);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn after_tag(text: &str) -> Option<&str> {
    let body = text.strip_prefix('<')?;
    let name = body.strip_prefix('/').unwrap_or(body);
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    body.split_once('>').map(|(_, after)| after)
}

/// Reads `{{c1::` or `{{c1,2::`, which puts one gap on more than one card.
fn cloze_start(text: &str) -> Option<(&str, &str)> {
    let body = text.strip_prefix("{{c")?;
    let end = body.find(|c: char| !c.is_ascii_digit() && c != ',')?;
    let (numbers, rest) = body.split_at(end);
    let has_number = numbers.starts_with(|c: char| c.is_ascii_digit());
    has_number.then_some((numbers, rest.strip_prefix("::")?))
}

/// Gives the number of each card, or `None` for a number that is not valid.
pub(crate) fn cloze_numbers(text: &str) -> Option<BTreeSet<u32>> {
    let starts = text.match_indices("{{c");
    starts
        .filter_map(|(at, _)| cloze_start(text.get(at..)?))
        .flat_map(|(numbers, _)| numbers.split(','))
        .map(parse_number)
        .collect()
}

fn without_clozes(formula: &str) -> String {
    let mut out = String::new();
    if !has_room(out.try_reserve_exact(formula.len())) {
        return out;
    }
    let end = formula.rfind("}}").map_or(0, |end| end + 2);
    let (mut rest, tail) = formula.split_at(end);
    while let Some(at) = rest.find("{{c") {
        let (text, marked) = rest.split_at(at);
        out.push_str(text);
        let content = cloze_start(marked).and_then(|(_, after)| after.split_once("}}"));
        match content {
            Some((content, after)) => {
                let answer = content
                    .split_once("::")
                    .map_or(content, |(answer, _)| answer);
                out.push_str(answer);
                rest = after;
            }
            None => {
                out.push_str("{{c");
                rest = marked.get(3..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out.push_str(tail);
    out
}
