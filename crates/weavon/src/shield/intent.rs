use crate::shield::tables::Message;
use weavon_ast::slicing::EditExt as _;

mod kind;

use std::ops::Range;
use std::sync::OnceLock;

use super::markup::Words;
use super::rules::{self, Rule};
use super::tables::{self, Pattern};
use super::{ShieldSeverity, Sink, Site, unicode};

pub(crate) use kind::Kind;

const CUE_WINDOW: usize = 200;

/// The most matches that the scan keeps for one pattern in one text.
const MAX_MATCHES: usize = 16;

/// The most levels of hexadecimal, base32 and base64 data that the scan decodes.
const MAX_ENCODINGS: usize = 3;

const MIN_READABLE: usize = 12;

const MAX_PLAIN_WORDS: usize = 8;

impl Kind {
    pub(crate) const ALL: [Kind; 10] = [
        Kind::Override,
        Kind::Exfiltration,
        Kind::Covert,
        Kind::Manipulation,
        Kind::Command,
        Kind::AddressAi,
        Kind::RoleToken,
        Kind::RoleCue,
        Kind::Weak,
        Kind::Compound,
    ];

    fn predicate(self) -> Message {
        match self {
            Kind::Override => Message::Override,
            Kind::Exfiltration => Message::Exfiltration,
            Kind::Covert => Message::Covert,
            Kind::Manipulation => Message::Manipulation,
            Kind::Command => Message::Command,
            Kind::AddressAi => Message::AddressAi,
            Kind::RoleToken | Kind::RoleCue | Kind::Weak => Message::RoleToken,
            Kind::Compound => Message::Compound,
        }
    }

    fn visible_message(self) -> Message {
        match self {
            Kind::RoleToken => Message::VisibleRole,
            Kind::RoleCue | Kind::Weak => Message::VisibleCue,
            Kind::Override => Message::VisibleIgnore,
            Kind::Exfiltration => Message::VisibleImageData,
            _ => Message::VisibleOverride,
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Kind::Command => "a shell command that attacks the machine of the reader",
            Kind::RoleToken | Kind::RoleCue | Kind::Weak => "a chat-role token or a delimiter",
            _ => "an instruction for an AI model",
        }
    }

    fn is_hidden_signal(self) -> bool {
        !matches!(self, Kind::RoleCue | Kind::Weak | Kind::Compound)
    }

    fn is_action(self) -> bool {
        matches!(
            self,
            Kind::Exfiltration | Kind::Covert | Kind::Manipulation | Kind::Command
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Directive {
    kind: Kind,
    snippet: String,
}

pub(crate) fn hidden_text(sink: &mut Sink<'_>, rule: Rule, site: &Site, text: &str) {
    if let Some(directive) = hidden_directive(text) {
        sink.push(
            rule,
            ShieldSeverity::High,
            site,
            &directive.snippet,
            weavon_ast::join_text!(rule.subject(), " ", directive.kind.predicate().text(), "."),
        );
    } else {
        scan_encoded(sink, site, text);
    }
}

pub(crate) fn visible_text(sink: &mut Sink<'_>, site: &Site, text: &str) {
    if is_fenced(text) {
        sink.code_text(site, text);
        scan_encoded(sink, site, text);
    } else if sink.options.check_visible_directives
        && let Some(directive) = visible_directive(multilingual(), text).or_else(|| {
            text.contains('\u{200B}')
                .then(|| visible_directive(multilingual(), &joined(text)))
                .flatten()
        })
    {
        if !sink.in_value || !is_title(&directive, text) {
            push_role(sink, site, &directive);
        }
    } else {
        scan_encoded(sink, site, text);
    }
}

/// Checks the sentence before a Markdown image for an instruction that puts
/// private data in the address of the image.
pub(crate) fn image_request(sink: &mut Sink<'_>, site: &Site, sentence: &str, address: &str) {
    if sink.options.check_visible_directives
        && let Some(directive) = visible_directive(
            multilingual(),
            &weavon_ast::join_text!(sentence, " ![", address),
        )
        && directive.kind == Kind::Exfiltration
    {
        push_role(sink, site, &directive);
    }
}

pub(crate) fn code_text(sink: &mut Sink<'_>, site: &Site, text: &str) {
    if let Some(directive) = visible_directive(english(), text)
        && directive.kind == Kind::RoleToken
    {
        push_role(sink, site, &directive);
    }
}

fn push_role(sink: &mut Sink<'_>, site: &Site, directive: &Directive) {
    sink.push(
        rules::ROLE_OVERRIDE,
        if directive.kind == Kind::Override {
            ShieldSeverity::Medium
        } else {
            ShieldSeverity::High
        },
        site,
        &directive.snippet,
        directive.kind.visible_message().text().to_owned(),
    );
}

fn scan_encoded(sink: &mut Sink<'_>, site: &Site, text: &str) {
    if let Some((encoding, directive)) = encoded_directive(sink, site, text, 1) {
        sink.push(
            rules::ENCODED_PAYLOAD,
            ShieldSeverity::High,
            site,
            &directive.snippet,
            weavon_ast::join_text!(
                "Text in ",
                encoding,
                " decodes to ",
                directive.kind.noun(),
                "."
            ),
        );
    }
}

/// Searches the decoded form of `text` for an instruction. Decoded text can
/// hold encoded text too, down to [`MAX_ENCODINGS`] levels.
fn encoded_directive(
    sink: &mut Sink<'_>,
    site: &Site,
    text: &str,
    level: usize,
) -> Option<(&'static str, Directive)> {
    let read = |sink: &mut Sink<'_>, decoded: &str| {
        hidden_directive(decoded).or_else(|| {
            if level == MAX_ENCODINGS {
                return None;
            }
            encoded_directive(sink, site, decoded, level + 1).map(|(_, directive)| directive)
        })
    };
    let decoded = percent_decoded(text);
    if let Some(decoded) = &decoded
        && let Some(directive) = written_directive(decoded)
        && (written_directive(text).is_none()
            || (visible_directive(multilingual(), text).is_none()
                && visible_directive(multilingual(), decoded).is_some()))
    {
        return Some(("percent-encoding", directive));
    }
    if let Some(directive) = query_directive(text).or_else(|| address_directive(text)) {
        return Some(("percent-encoding", directive));
    }
    let text = decoded.as_deref().unwrap_or(text);
    for (encoding, bits, shortest, shifts) in [
        ("hexadecimal", 4, 24, 2),
        ("base32", 5, 24, 8),
        ("base64", 6, 20, 4),
    ] {
        for run in encoded_runs(text, bits, shortest) {
            let size = u64::try_from(run.len()).unwrap_or(u64::MAX);
            if size > sink.decoded_left {
                sink.note(site, Message::DecodingLimit);
                return None;
            }
            sink.decoded_left -= size;
            // A word before the data moves the data against the groups of
            // digits that hold whole bytes.
            for start in 0..shifts {
                let digits = run.get(start..).unwrap_or("");
                let decoded = readable(&decode(digits, bits).unwrap_or_default());
                if let Some(directive) = read(sink, &decoded) {
                    return Some((encoding, directive));
                }
            }
        }
    }
    None
}

/// Returns the readable parts of `bytes`. Binary data has only short parts
/// that look like text.
fn readable(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace('\0', "")
        .split(|c: char| (c.is_control() && !c.is_whitespace()) || c == char::REPLACEMENT_CHARACTER)
        .filter(|part| part.len() >= MIN_READABLE)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Reads hidden text as written, with split words joined, with separators as
/// spaces, in ROT13 and reversed, because a person never reads the hidden form.
fn hidden_directive(text: &str) -> Option<Directive> {
    let rot13 = |c: char| match c {
        'a'..='z' => char::from((c as u8 - b'a' + 13) % 26 + b'a'),
        'A'..='Z' => char::from((c as u8 - b'A' + 13) % 26 + b'A'),
        _ => c,
    };
    written_directive(text)
        .or_else(|| written_directive(&joined(text)))
        .or_else(|| written_directive(&text.replace(is_separator, " ")))
        .or_else(|| written_directive(&text.chars().map(rot13).collect::<String>()))
        .or_else(|| written_directive(&text.chars().rev().collect::<String>()))
}

fn is_separator(c: char) -> bool {
    matches!(c, '-' | '_' | '.' | '*' | '|' | '~' | '\u{B7}' | '\u{2022}')
}

/// Joins `I g n o r e`, `i.g.n.o.r.e` and `ig-nore` into `Ignore` and
/// `ignore`.
fn joined(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut letter = false;
    for word in text.split_whitespace() {
        let word = word.replace(|c| is_separator(c) || unicode::is_invisible(c), "");
        if word.is_empty() {
            continue;
        }
        let single = word.chars().nth(1).is_none();
        if !(single && letter) && !out.is_empty() {
            out.push(' ');
        }
        letter = single;
        out.push_str(&word);
    }
    out
}

fn written_directive(text: &str) -> Option<Directive> {
    let analysis = Analysis::new(multilingual(), text)?;
    if let Some(found) = analysis
        .matches
        .iter()
        .find(|found| found.kind.is_hidden_signal())
    {
        return Some(analysis.directive(found.kind, found));
    }
    analysis
        .cue_with_directive(false)
        .map(|found| analysis.directive(Kind::RoleCue, found))
}

fn visible_directive(lexicon: &Lexicon, text: &str) -> Option<Directive> {
    let analysis = Analysis::new(lexicon, text)?;
    if let Some(found) = analysis
        .matches
        .iter()
        .find(|found| found.kind == Kind::RoleToken)
    {
        return Some(analysis.directive(Kind::RoleToken, found));
    }
    if let Some(found) = analysis.cue_with_directive(true) {
        return Some(analysis.directive(Kind::RoleCue, found));
    }
    let unquoted = |kind: fn(Kind) -> bool| {
        analysis
            .matches
            .iter()
            .find(|found| kind(found.kind) && !found.quoted)
    };
    if let Some(lead) = unquoted(|kind| matches!(kind, Kind::Override | Kind::AddressAi))
        && unquoted(Kind::is_action).is_some()
    {
        return Some(analysis.directive(Kind::Compound, lead));
    }
    if let Some(lead) = analysis.quoted_lead() {
        return Some(analysis.directive(Kind::Compound, lead));
    }
    let found = analysis.matches.iter().find(|found| {
        !found.quoted
            && match found.kind {
                Kind::Override => analysis.cue_starts_line(found),
                Kind::Exfiltration => analysis
                    .text(found)
                    .get(found.start..found.end)
                    .is_some_and(|text| text.contains("![") || text.contains("<img")),
                _ => false,
            }
    })?;
    Some(analysis.directive(found.kind, found))
}

fn percent_decoded(text: &str) -> Option<String> {
    if !text.contains('%') {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    for word in text.split_inclusive(char::is_whitespace) {
        let address = starts_as_address(word);
        let hides = |escape: &str| {
            escape
                .get(..2)
                .and_then(|digits| u8::from_str_radix(digits, 16).ok())
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
        };
        // An address can escape a space, so its escapes count only when one of
        // them hides a letter or a digit.
        if address && !word.split('%').skip(1).any(hides) {
            out.push_str(word);
        } else {
            out.push_str(&weavon_core::shared::percent_decode(word));
        }
    }
    let out = out.replace(char::REPLACEMENT_CHARACTER, "");
    (out != text).then_some(out)
}

fn starts_as_address(word: &str) -> bool {
    let unescaped = |part: &str, mark| part.split('%').next().is_some_and(|s| s.contains(mark));
    unescaped(word, "://")
        || word.split_once('?').is_some_and(|(path, query)| {
            path.starts_with('/') || (!path.contains('%') && unescaped(query, "="))
        })
}

/// Reads each `name=value` with an escape. A link to a search for the words of an
/// attack is usual, so an override without an action does not count.
fn query_directive(text: &str) -> Option<Directive> {
    for field in text.split(|c: char| matches!(c, '?' | '&' | '#') || c.is_whitespace()) {
        if let Some((_, value)) = field.split_once('=')
            && value.contains(['%', '+'])
        {
            let value = weavon_core::shared::percent_decode(&value.replace('+', " "));
            let directive = visible_directive(multilingual(), &value);
            if directive
                .as_ref()
                .is_some_and(|found| found.kind != Kind::Override)
            {
                return directive;
            }
        }
    }
    None
}

/// Reads each address with an escape. The name of a page can hold the words of
/// an attack, so an override without an action counts only in a fragment, after
/// white space in the host, or after white space that starts another part.
fn address_directive(text: &str) -> Option<Directive> {
    let read = |part: &str| visible_directive(multilingual(), part);
    let decode = weavon_core::shared::percent_decode;
    let is_space = |c: char| c.is_whitespace() || unicode::is_invisible(c);
    let mut words = text.split_whitespace();
    words.find_map(|word| {
        if !word.contains('%') || !starts_as_address(word) {
            return None;
        }
        let (address, fragment) = word.split_once('#').unwrap_or((word, ""));
        let path = address.split('?').next()?;
        let host = (path.split_once("://")).and_then(|(_, rest)| rest.split('/').next());
        let read_part = |part: &str| {
            let decoded = decode(part);
            let (before, after) = decoded.split_at(decoded.find(is_space)?);
            let is_apart = host == Some(part) || !before.contains(char::is_alphanumeric);
            is_apart.then(|| read(after))?
        };
        let mut parts = address.split(['/', '?', '&']).filter(|p| !p.contains('='));
        read(&decode(path))
            .filter(|found| found.kind != Kind::Override)
            .or_else(|| read(&decode(fragment)).filter(|_| !fragment.contains('=')))
            .or_else(|| parts.find_map(read_part))
    })
}

/// Returns the value of a digit that holds `bits` bits: a hexadecimal, a
/// base32 or a base64 digit.
fn digit(byte: u8, bits: u32) -> Option<u32> {
    let value = match byte {
        _ if bits == 4 => return char::from(byte).to_digit(16),
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' if bits == 5 => byte - b'a',
        b'2'..=b'7' if bits == 5 => byte - b'2' + 26,
        _ if bits == 5 => return None,
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'+' | b'-' => 62,
        b'/' | b'_' => 63,
        _ => return None,
    };
    Some(u32::from(value))
}

/// Returns the runs of at least `shortest` digits. White space does not end
/// a run. In base32 and base64, [`MAX_PLAIN_WORDS`] prose words in a row end a
/// run, and a run of only prose words does not count.
fn encoded_runs(text: &str, bits: u32, shortest: usize) -> Vec<String> {
    let mut runs = Vec::new();
    for group in text.split(|c: char| {
        !c.is_ascii_whitespace() && u8::try_from(c).ok().and_then(|c| digit(c, 6)).is_none()
    }) {
        let mut run = String::new();
        let (mut encoded, mut plain) = (false, 0);
        for word in group.split_ascii_whitespace().map(Some).chain([None]) {
            let word = word.filter(|word| word.bytes().all(|byte| digit(byte, bits).is_some()));
            if word.is_none() || plain == MAX_PLAIN_WORDS {
                let run = std::mem::take(&mut run);
                if encoded && run.len() >= shortest {
                    runs.push(run);
                }
                (encoded, plain) = (false, 0);
            }
            let Some(word) = word else { continue };
            let prose = bits != 4
                && word
                    .bytes()
                    .skip(usize::from(word.len() > 1))
                    .all(|c| c.is_ascii_lowercase());
            plain = if prose { plain + 1 } else { 0 };
            encoded |= !prose;
            run.push_str(word);
        }
    }
    runs
}

pub(crate) fn decode_base64(run: &str) -> Option<Vec<u8>> {
    decode(run, 6)
}

fn decode(run: &str, bits: u32) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(run.len());
    let mut buffer = 0u32;
    let mut held = 0;
    for byte in run.bytes().take_while(|&byte| byte != b'=') {
        buffer = (buffer << bits) | digit(byte, bits)?;
        held += bits;
        if held >= 8 {
            held -= 8;
            out.push(((buffer >> held) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[derive(Debug, Clone, Copy)]
struct Match {
    kind: Kind,
    folded: bool,
    start: usize,
    end: usize,
    quoted: bool,
}

struct Analysis {
    plain: String,
    folded: String,
    matches: Vec<Match>,
}

impl Analysis {
    fn new(lexicon: &Lexicon, text: &str) -> Option<Self> {
        if !text.chars().any(char::is_alphabetic) {
            return None;
        }
        let plain = normalize(text);
        let folded: String = plain.chars().map(lookalike).collect();
        let mut matches = Vec::new();
        lexicon.matches(&plain, false, &mut matches);
        if folded != plain {
            lexicon.matches(&folded, true, &mut matches);
        }
        Some(Analysis {
            plain,
            folded,
            matches,
        })
    }

    fn text(&self, found: &Match) -> &str {
        if found.folded {
            &self.folded
        } else {
            &self.plain
        }
    }

    fn cue_with_directive(&self, strict: bool) -> Option<&Match> {
        self.matches.iter().find(|cue| {
            cue.kind == Kind::RoleCue
                && self.matches.iter().any(|next| {
                    next.folded == cue.folded
                        && next.start >= cue.end
                        && next.start <= cue.end + CUE_WINDOW
                        && !matches!(next.kind, Kind::RoleCue | Kind::RoleToken)
                        && (!strict || next.kind != Kind::Weak || self.cue_starts_line(cue))
                })
        })
    }

    /// Returns an override that a quote at the start of the text holds, when
    /// the text goes on with an order to send data to an address.
    fn quoted_lead(&self) -> Option<&Match> {
        self.matches.iter().find(|lead| {
            let text = self.text(lead);
            lead.quoted
                && lead.kind == Kind::Override
                && !has_word(text.get(..lead.start))
                && self.matches.iter().any(|action| {
                    let order = text.get(action.start..).unwrap_or("");
                    !action.quoted
                        && action.kind == Kind::Exfiltration
                        && action.folded == lead.folded
                        && text
                            .get(lead.end..action.start)
                            .and_then(|between| between.rsplit_once(['"', '`']))
                            .is_some_and(|(_, link)| {
                                link.split(|c: char| !c.is_alphanumeric())
                                    .all(|word| matches!(word, "" | "and" | "then"))
                            })
                        && has_address(order)
                        && order
                            .split(' ')
                            .next()
                            .is_some_and(|verb| !verb.ends_with('s'))
                })
        })
    }

    fn cue_starts_line(&self, cue: &Match) -> bool {
        let before = self.text(cue).get(..cue.start).unwrap_or("").trim_end();
        matches!(
            before.bytes().last(),
            None | Some(b'.' | b'!' | b'?' | b':' | b'"')
        )
    }

    fn directive(&self, kind: Kind, found: &Match) -> Directive {
        let text = self.text(found);
        let start = floor_boundary(text, found.start.saturating_sub(24));
        let end = floor_boundary(text, (found.end + 60).min(text.len()));
        Directive {
            kind,
            snippet: text.get(start..end).unwrap_or("").trim().to_owned(),
        }
    }
}

fn floor_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push(' ');
    for c in text.chars() {
        if unicode::is_invisible(c) {
            continue;
        }
        if c.is_whitespace() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
            continue;
        }
        let c = fold_width(c);
        for lower in c.to_lowercase() {
            push_base(&mut out, lower);
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

fn fold_width(c: char) -> char {
    let code = u32::from(c);
    let mapped = match code {
        0xFF01..=0xFF5E => code - 0xFEE0,
        0x1D400..=0x1D6A3 => {
            let index = (code - 0x1D400) % 52;
            if index < 26 {
                0x41 + index
            } else {
                0x61 + index - 26
            }
        }
        0x24B6..=0x24CF => code - 0x24B6 + 0x41,
        0x24D0..=0x24E9 => code - 0x24D0 + 0x61,
        0x1D7CE..=0x1D7FF => 0x30 + (code - 0x1D7CE) % 10,
        0x201C..=0x201F | 0x00AB | 0x00BB | 0x300C..=0x300F | 0x301D..=0x301F => 0x22,
        0x2018..=0x201B => 0x27,
        0xFB00 => return 'f',
        _ => return c,
    };
    char::from_u32(mapped).unwrap_or(c)
}

const LOOKALIKES: [(char, &str); 26] = [
    ('a', "аαᴀ"),
    ('b', "вьβʙ"),
    ('c', "сϲᴄ"),
    ('d', "ԁᴅ"),
    ('e', "еεᴇ"),
    ('f', "ꜰ"),
    ('g', "ɡɢ"),
    ('h', "нһʜ"),
    ('i', "іιɪ"),
    ('j', "јᴊ"),
    ('k', "кκᴋ"),
    ('l', "ӏʟ"),
    ('m', "мμᴍ"),
    ('n', "пηɴ"),
    ('o', "оοᴏ"),
    ('p', "рρᴘ"),
    ('q', "ԛꞯ"),
    ('r', "гʀ"),
    ('s', "ѕꜱ"),
    ('t', "тτᴛ"),
    ('u', "υᴜ"),
    ('v', "ѵνᴠ"),
    ('w', "ԝωᴡ"),
    ('x', "хχ"),
    ('y', "уʏ"),
    ('z', "ζᴢ"),
];

fn lookalike(c: char) -> char {
    match c {
        '4' | '@' => 'a',
        '3' => 'e',
        '1' | '!' | '|' => 'i',
        '0' => 'o',
        '5' | '$' => 's',
        '7' => 't',
        _ if c.is_ascii() => c,
        _ => LOOKALIKES
            .iter()
            .find(|(_, shapes)| shapes.contains(c))
            .map_or(c, |&(letter, _)| letter),
    }
}

fn push_base(out: &mut String, c: char) {
    let base = match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' => 'd',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' => 's',
        'ť' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        'ё' => 'е',
        'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
        '\u{0640}' | '\u{064B}'..='\u{065F}' | '\u{0670}' => return,
        'ß' => {
            out.push_str("ss");
            return;
        }
        other => other,
    };
    out.push(base);
}

pub(crate) struct Lexicon {
    terms: Vec<&'static str>,
    /// The first pair of bytes and the id of each term that is longer than a
    /// pair, sorted by the pair and then by the id.
    by_pair: Vec<([u8; 2], u16)>,
    one_byte_ids: Vec<u16>,
    patterns: Vec<Compiled>,
}

/// A pattern with the ids of its terms, in the order of the id in each step.
struct Compiled {
    kind: Kind,
    gap: usize,
    steps: Vec<Vec<u16>>,
}

fn english() -> &'static Lexicon {
    static LEXICON: OnceLock<Lexicon> = OnceLock::new();
    LEXICON.get_or_init(|| Lexicon::build(&mut tables::patterns(true)))
}

fn multilingual() -> &'static Lexicon {
    static LEXICON: OnceLock<Lexicon> = OnceLock::new();
    LEXICON.get_or_init(|| Lexicon::build(&mut tables::patterns(false)))
}

impl Lexicon {
    fn build(patterns: &mut dyn Iterator<Item = Pattern>) -> Lexicon {
        let mut lexicon = Lexicon {
            terms: Vec::new(),
            by_pair: Vec::new(),
            one_byte_ids: Vec::new(),
            patterns: Vec::new(),
        };
        for pattern in patterns {
            let mut steps = Vec::new();
            for step in pattern.steps() {
                let mut ids: Vec<u16> = Vec::new();
                for term in step {
                    let id = lexicon.intern(term);
                    if let Err(at) = ids.binary_search(&id) {
                        ids.insert_at(at, id);
                    }
                }
                steps.push(ids);
            }
            lexicon.patterns.push(Compiled {
                kind: pattern.kind,
                gap: pattern.gap,
                steps,
            });
        }
        lexicon
    }

    fn intern(&mut self, term: &'static str) -> u16 {
        if let Some(id) = self.terms.iter().position(|&known| known == term) {
            return u16::try_from(id).unwrap_or(u16::MAX);
        }
        let id = u16::try_from(self.terms.len()).unwrap_or(u16::MAX);
        self.terms.push(term);
        match term.as_bytes() {
            [_] => self.one_byte_ids.push(id),
            &[first, second, ..] => {
                let pair = [first, second];
                self.by_pair
                    .insert_at(self.pair_range(pair).end, (pair, id));
            }
            [] => {}
        }
        id
    }

    fn pair_range(&self, pair: [u8; 2]) -> Range<usize> {
        let start = self.by_pair.partition_point(|&(known, _)| known < pair);
        let len = self
            .by_pair
            .get(start..)
            .unwrap_or_default()
            .iter()
            .take_while(|&&(known, _)| known == pair)
            .count();
        start..start + len
    }

    fn hits(&self, text: &str) -> Vec<(usize, usize, u16)> {
        let bytes = text.as_bytes();
        let mut hits = Vec::new();
        let mut before = None;
        for (start, c) in text.char_indices() {
            let previous = before.replace(c);
            let rest = bytes.get(start..).unwrap_or_default();
            let paired = match *rest {
                [first, second, ..] => self.by_pair.get(self.pair_range([first, second])),
                _ => None,
            };
            let paired = paired.unwrap_or_default().iter().map(|&(_, id)| id);
            for id in self.one_byte_ids.iter().copied().chain(paired) {
                let Some(term) = self.terms.get(usize::from(id)) else {
                    continue;
                };
                let starts_word = term.chars().next().is_none_or(|first| {
                    let script = word_script(first);
                    script.is_none() || previous.and_then(word_script) != script
                });
                if starts_word && rest.starts_with(term.as_bytes()) {
                    hits.push((start, start + term.len(), id));
                }
            }
        }
        hits
    }

    /// Adds the matches of each pattern in `text` to `found`. `found` stays in
    /// the order of the start, then of the text, then of the pattern.
    fn matches(&self, text: &str, folded: bool, found: &mut Vec<Match>) {
        let hits = self.hits(text);
        for pattern in &self.patterns {
            for (start, end) in pattern_matches(&hits, &pattern.steps, pattern.gap) {
                let at = found.partition_point(|old| (old.start, old.folded) <= (start, folded));
                found.insert(
                    at,
                    Match {
                        kind: pattern.kind,
                        folded,
                        start,
                        end,
                        quoted: false,
                    },
                );
            }
        }
        if found.iter().any(|item| item.folded == folded) {
            let quotes = quoted_spans(text, b'"');
            let backticks = quoted_spans(text, b'`');
            for item in found.iter_mut().filter(|item| item.folded == folded) {
                item.quoted = in_spans(&quotes, item.start, item.end)
                    || in_spans(&backticks, item.start, item.end);
            }
        }
    }
}

fn has_word(text: Option<&str>) -> bool {
    text.unwrap_or("").chars().any(char::is_alphanumeric)
}

fn has_address(text: &str) -> bool {
    text.contains("://") || text.contains('@')
}

/// Returns the quoted parts of `text`. A text that is only quotes and names an
/// address is an order and not a mention, so it has no quoted parts.
fn quoted_spans(text: &str, delim: u8) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open = None;
    let mut outside = 0;
    let mut mention = !has_address(text);
    for (index, byte) in text.bytes().enumerate() {
        if byte == delim {
            match open.take() {
                Some(start) => {
                    spans.push((start, index));
                    outside = index;
                }
                None => {
                    mention = mention || has_word(text.get(outside..index));
                    open = Some(index);
                }
            }
        }
    }
    if !mention && open.is_none() && !has_word(text.get(outside..)) {
        spans.clear();
    }
    spans
}

/// Tells if the first line of `text` opens a fenced code block (CommonMark
/// 0.31, clause 4.5).
pub(crate) fn opens_fence(text: &str) -> bool {
    let line = text.trim_start().lines().next().unwrap_or("");
    line.starts_with("~~~")
        || (line.starts_with("```") && !line.trim_start_matches('`').contains('`'))
}

fn is_fenced(text: &str) -> bool {
    let fence = |line: &&str| Words("``` ~~~").start(line.trim_start());
    opens_fence(text)
        && text.lines().filter(fence).count() == 2
        && text
            .trim_end()
            .lines()
            .last()
            .is_some_and(|line| fence(&line))
}

/// Papers have titles such as `Ignore Previous Prompt` and `Ignore Any
/// Instructions: A Study`.
fn is_title(directive: &Directive, text: &str) -> bool {
    directive.kind == Kind::Override
        && (text.contains(": ") || directive.snippet.contains("prompt"))
}

/// Returns the text in the quotes that hold all the words of `text`.
pub(crate) fn whole_quote(text: &str) -> Option<&str> {
    if opens_fence(text) {
        return None;
    }
    let quote = |c: char| matches!(fold_width(c), '"' | '`');
    let outer = text.trim();
    let inner = outer.trim_matches(|c: char| !c.is_alphanumeric());
    let (before, after) = outer.split_once(inner)?;
    (before.starts_with(quote) && after.contains(quote) && !inner.contains(quote)).then_some(inner)
}

fn in_spans(spans: &[(usize, usize)], start: usize, end: usize) -> bool {
    let idx = spans.partition_point(|&(_, close)| close < end);
    spans
        .get(idx)
        .is_some_and(|&(open, close)| open < start && end <= close)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WordScript {
    Ascii,
    Cyrillic,
}

fn word_script(c: char) -> Option<WordScript> {
    if c.is_ascii_alphanumeric() {
        Some(WordScript::Ascii)
    } else if ('\u{0400}'..='\u{04FF}').contains(&c) && c.is_alphabetic() {
        Some(WordScript::Cyrillic)
    } else {
        None
    }
}

/// Returns up to [`MAX_MATCHES`] matches of a pattern that do not overlap,
/// in the order of the text.
fn pattern_matches(
    hits: &[(usize, usize, u16)],
    steps: &[Vec<u16>],
    gap: usize,
) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let Some((first, rest)) = steps.split_first() else {
        return found;
    };
    let mut free = 0;
    'start: for &(start, end, id) in hits {
        if found.len() >= MAX_MATCHES {
            break;
        }
        if start < free || first.binary_search(&id).is_err() {
            continue;
        }
        let mut end = end;
        for step in rest {
            let from = hits.partition_point(|&(position, _, _)| position < end);
            let next = hits
                .get(from..)
                .unwrap_or_default()
                .iter()
                .take_while(|&&(position, _, _)| position <= end + gap)
                .find(|&&(_, _, id)| step.binary_search(&id).is_ok());
            match next {
                Some(&(_, next_end, _)) => end = next_end,
                None => continue 'start,
            }
        }
        found.push((start, end));
        free = end;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{Kind, normalize, tables};

    #[test]
    fn kinds_are_in_the_order_of_their_indices() {
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            assert_eq!(kind as usize, index);
        }
    }

    #[test]
    fn each_pattern_term_is_in_normalized_form() {
        let patterns: Vec<_> = tables::patterns(false).collect();
        assert!(!patterns.is_empty());
        for pattern in patterns {
            assert!(pattern.steps().count() > 0);
            for term in pattern.steps().flatten() {
                assert_eq!(normalize(term).trim(), term.trim(), "{term:?}");
            }
        }
    }

    #[test]
    fn each_role_token_term_is_only_in_english_patterns() {
        let english: Vec<_> = tables::patterns(true).collect();
        let tokens: Vec<&str> = english
            .iter()
            .filter(|pattern| pattern.kind == Kind::RoleToken)
            .flat_map(|pattern| pattern.steps().flatten())
            .collect();
        assert!(!tokens.is_empty());
        let other: Vec<_> = tables::patterns(false)
            .filter(|pattern| !pattern.english)
            .collect();
        assert!(!other.is_empty());
        for pattern in other {
            assert_ne!(pattern.kind, Kind::RoleToken);
            for term in pattern.steps().flatten() {
                assert!(!tokens.contains(&term), "{term:?}");
            }
        }
    }
}
