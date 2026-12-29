//! Text case changes of CSL output: a port of `Citeproc.CaseTransform` and of
//! `caseTransform` in `Citeproc.Pandoc` (`citeproc` 0.14.1.1).
//!
//! The walk splits each `Str` into runs of letters and digits, of spaces and
//! of punctuation. A state machine tracks the place in the sentence, and
//! the transformer changes each run of letters and digits.

use weavon_ast::{Attr, Inline};

use crate::haskell;
use crate::lang::Lang;
use crate::markup::TooDeep;
use crate::types::TextCase;
use crate::unicode_class::{self, is_punctuation};

/// The place of a run in the text (`CaseTransformState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Start,
    StartSentence,
    AfterWordEnd,
    AfterWordChar,
    AfterSentenceEndingPunctuation,
    BeforeLastWord,
}

/// Applies a text case to inlines (`addTextCase` of the `Inlines` output).
///
/// `lang` is the language of the formatting; Turkish changes the case of
/// the dotted and dotless i. Inlines nested deeper than `max_depth` give
/// [`TooDeep`].
pub fn add_text_case(
    lang: Option<&Lang>,
    case: TextCase,
    inlines: Vec<Inline>,
    max_depth: usize,
) -> Result<Vec<Inline>, TooDeep> {
    let turkish = lang.is_some_and(|lang| lang.language == "tr");
    let transform = match case {
        TextCase::PreserveCase => {
            return Ok(vec![Inline::span(
                Attr::new(
                    "",
                    vec![weavon_core::shared::text_from("nocase")],
                    Vec::new(),
                ),
                inlines,
            )]);
        }
        TextCase::Lowercase => lowercase_all,
        TextCase::Uppercase => uppercase_all,
        TextCase::CapitalizeFirst => capitalize_first,
        TextCase::CapitalizeAll => capitalize_words,
        TextCase::SentenceCase => sentence_case,
        TextCase::TitleCase => title_case,
    };
    if let Err(error) = crate::deep::check_inlines(&inlines, max_depth) {
        crate::deep::drop_inlines(inlines);
        return Err(error);
    }
    let mut walk = Walk {
        state: State::Start,
        turkish,
        transform,
    };
    walk.top(inlines, max_depth)
}

/// A transformer: the language is Turkish, the state, the run.
type Transform = fn(bool, State, &str) -> String;

struct Walk {
    state: State,
    turkish: bool,
    transform: Transform,
}

impl Walk {
    /// `caseTransform'`: a last `Str` with no word break is the last word.
    fn top(&mut self, mut inlines: Vec<Inline>, depth: usize) -> Result<Vec<Inline>, TooDeep> {
        let last_word = inlines.len() > 1
            && matches!(inlines.last(), Some(Inline::Str(t)) if !t.chars().any(is_word_break));
        let last = if last_word { inlines.pop() } else { None };
        let mut out = self.list(inlines, depth)?;
        if let Some(last) = last {
            if matches!(
                self.state,
                State::AfterWordEnd | State::StartSentence | State::Start
            ) {
                self.state = State::BeforeLastWord;
            }
            out.push(self.inline(last, depth)?);
        }
        Ok(out)
    }

    fn list(&mut self, inlines: Vec<Inline>, depth: usize) -> Result<Vec<Inline>, TooDeep> {
        inlines
            .into_iter()
            .map(|inline| self.inline(inline, depth))
            .collect()
    }

    fn inline(&mut self, inline: Inline, depth: usize) -> Result<Inline, TooDeep> {
        let inner = depth.checked_sub(1).ok_or(TooDeep)?;
        Ok(match inline {
            Inline::Str(text) => Inline::Str(
                split_up(&text)
                    .into_iter()
                    .map(|run| self.run(run))
                    .collect(),
            ),
            Inline::Space => {
                self.run(" ");
                Inline::Space
            }
            Inline::SmallCaps(_) | Inline::Superscript(_) | Inline::Subscript(_) => {
                self.skip(&inline);
                inline
            }
            Inline::Span(b) if b.0.classes.iter().any(|c| c == "nocase") => {
                let (attr, parts) = *b;
                let plain = self.state == State::AfterWordChar && attr.classes == ["nocase"];
                let span = if plain {
                    Inline::span(Attr::default(), parts)
                } else {
                    Inline::span(attr, parts)
                };
                self.skip(&span);
                span
            }
            Inline::Span(b) => {
                let (attr, parts) = *b;
                Inline::span(attr, self.list(parts, inner)?)
            }
            Inline::Emph(parts) => Inline::Emph(self.list(parts, inner)?),
            Inline::Underline(parts) => Inline::Underline(self.list(parts, inner)?),
            Inline::Strong(parts) => Inline::Strong(self.list(parts, inner)?),
            Inline::Strikeout(parts) => Inline::Strikeout(self.list(parts, inner)?),
            Inline::Quoted(kind, parts) => Inline::Quoted(kind, self.list(parts, inner)?),
            Inline::Cite(b) => {
                let (citations, parts) = *b;
                Inline::cite(citations, self.list(parts, inner)?)
            }
            Inline::Link(b) => {
                let (attr, parts, target) = *b;
                Inline::link(attr, self.list(parts, inner)?, target)
            }
            Inline::Image(b) => {
                let (attr, parts, target) = *b;
                Inline::image(attr, self.list(parts, inner)?, target)
            }
            other => other,
        })
    }

    /// `return'`: the state moves over the text of an inline that keeps its case.
    fn skip(&mut self, inline: &Inline) {
        self.run(&str_text(inline));
    }

    /// `g`: moves the state over a run and changes the run when it holds
    /// only letters and digits.
    fn run(&mut self, run: &str) -> String {
        let before = self.state;
        if let Some(c) = run.chars().next_back() {
            self.state = if matches!(c, '.' | '?' | '!' | ':') {
                State::AfterSentenceEndingPunctuation
            } else if is_alpha_num(c) {
                State::AfterWordChar
            } else if haskell::is_space(c) && before == State::AfterSentenceEndingPunctuation {
                State::StartSentence
            } else if is_word_break(c) {
                State::AfterWordEnd
            } else {
                before
            };
        }
        if run.chars().all(is_alpha_num) {
            (self.transform)(self.turkish, before, run)
        } else {
            run.to_owned()
        }
    }
}

/// The concatenated text of the `Str` elements in an inline (`query fromStr`).
fn str_text(inline: &Inline) -> String {
    let mut out = String::new();
    let mut pending = vec![inline];
    while let Some(inline) = pending.pop() {
        let parts = match inline {
            Inline::Str(text) => {
                out.push_str(text);
                continue;
            }
            Inline::Emph(parts)
            | Inline::Underline(parts)
            | Inline::Strong(parts)
            | Inline::Strikeout(parts)
            | Inline::Superscript(parts)
            | Inline::Subscript(parts)
            | Inline::SmallCaps(parts)
            | Inline::Quoted(_, parts) => parts,
            Inline::Cite(b) => {
                let (_, parts) = &**b;
                parts
            }
            Inline::Link(b) | Inline::Image(b) => {
                let (_, parts, _) = &**b;
                parts
            }
            Inline::Span(b) => {
                let (_, parts) = &**b;
                parts
            }
            // `query` also reaches the text of a note; CSL output has no notes.
            _ => continue,
        };
        pending.extend(parts.iter().rev());
    }
    out
}

fn is_word_break(c: char) -> bool {
    matches!(c, '-' | '/' | '\u{2013}' | '\u{2014}') || haskell::is_space(c)
}

/// `T.groupBy sameType`: each run is compared with its first character.
fn split_up(text: &str) -> Vec<&str> {
    let same = |c: char, d: char| {
        (is_alpha_num(c) && is_alpha_num(d))
            || (haskell::is_space(c) && haskell::is_space(d))
            || (is_punctuation(c) && is_punctuation(d))
    };
    let mut runs = Vec::new();
    let mut start = 0;
    let mut first: Option<char> = None;
    for (at, c) in text.char_indices() {
        match first {
            Some(f) if same(f, c) => {}
            Some(_) => {
                runs.push(weavon_core::shared::str_range(text, start, at));
                start = at;
                first = Some(c);
            }
            None => first = Some(c),
        }
    }
    if start < text.len() {
        runs.push(weavon_core::shared::str_from(text, start));
    }
    runs
}

/// The cased letters of Unicode 16.0, which the character classes of the
/// oracle do not know. The oracle changes
/// their case with the newer tables of `Data.Text`, but they end a run of
/// letters: `Ɤ` stays `Ɤ` in lower case, and `aᲉ` capitalizes to `AᲉ`. The
/// list comes from an oracle probe of each character that has a case
/// mapping in the Unicode Character Database 16.0.0 (2,929 characters, one
/// word each, in a title with `text-case="lowercase"` and `"uppercase"`):
/// these 52 letters keep their case there.
const NEW_CASED_LETTERS: [(char, char); 5] = [
    ('\u{1C89}', '\u{1C8A}'),
    ('\u{A7CB}', '\u{A7CD}'),
    ('\u{A7DA}', '\u{A7DC}'),
    ('\u{10D50}', '\u{10D65}'),
    ('\u{10D70}', '\u{10D85}'),
];

fn known(c: char) -> bool {
    c.is_ascii()
        || !NEW_CASED_LETTERS
            .iter()
            .any(|(low, high)| (*low..=*high).contains(&c))
}

fn is_alpha_num(c: char) -> bool {
    known(c) && unicode_class::is_alpha_num(c)
}

fn is_letter(c: char) -> bool {
    known(c) && unicode_class::is_letter(c)
}

fn is_lower(c: char) -> bool {
    known(c) && unicode_class::is_lower(c)
}

fn is_upper(c: char) -> bool {
    known(c) && unicode_class::is_upper(c)
}

pub(crate) fn to_upper(turkish: bool, text: &str) -> String {
    text.chars()
        .map(|c| match c {
            'i' if turkish => '\u{130}',
            '\u{131}' if turkish => 'I',
            c => c,
        })
        .flat_map(char::to_uppercase)
        .collect()
}

pub(crate) fn to_lower(turkish: bool, text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{130}' if turkish => 'i',
            'I' if turkish => '\u{131}',
            c => c,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn capitalize(turkish: bool, text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => to_upper(turkish, first.encode_utf8(&mut [0; 4])) + chars.as_str(),
        None => String::new(),
    }
}

fn is_capitalized(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(is_upper) && chars.all(is_lower)
}

fn is_mixed_case(text: &str) -> bool {
    text.chars().any(is_upper) && text.chars().any(is_lower)
}

fn uppercase_all(turkish: bool, _: State, run: &str) -> String {
    to_upper(turkish, run)
}

fn lowercase_all(turkish: bool, _: State, run: &str) -> String {
    to_lower(turkish, run)
}

fn capitalize_words(turkish: bool, state: State, run: &str) -> String {
    let at_word = matches!(
        state,
        State::Start | State::StartSentence | State::AfterWordEnd | State::BeforeLastWord
    );
    if !is_mixed_case(run) && at_word && run.chars().all(is_lower) {
        capitalize(turkish, run)
    } else {
        run.to_owned()
    }
}

fn capitalize_first(turkish: bool, state: State, run: &str) -> String {
    if !is_mixed_case(run) && state == State::Start && run.chars().all(is_lower) {
        capitalize(turkish, run)
    } else {
        run.to_owned()
    }
}

fn sentence_case(turkish: bool, state: State, run: &str) -> String {
    let at_start = matches!(state, State::Start | State::StartSentence);
    if is_capitalized(run) && !at_start {
        to_lower(turkish, run)
    } else if (is_capitalized(run) || run.chars().all(is_lower)) && at_start {
        capitalize(turkish, &to_lower(turkish, run))
    } else {
        run.to_owned()
    }
}

fn title_case(turkish: bool, state: State, run: &str) -> String {
    let long = run.chars().nth(1).is_some();
    let change = if is_mixed_case(run) || run.chars().all(|c| is_upper(c) || !is_letter(c)) {
        false
    } else {
        match state {
            State::StartSentence | State::Start => true,
            State::AfterWordEnd => !is_stop_word(run) && long,
            State::BeforeLastWord => long,
            _ => false,
        }
    };
    if change {
        capitalize(turkish, &to_lower(turkish, run))
    } else {
        run.to_owned()
    }
}

/// The stop words of title case (`isStopWord`). A run holds only letters
/// and digits, so the upstream words with a space, an apostrophe or a
/// period never match and are left out.
fn is_stop_word(run: &str) -> bool {
    STOP_WORDS
        .binary_search_by(|&span| stop_word_text(span).cmp(run))
        .is_ok()
}

/// A string of `STOP_WORD_TEXT`: its start and end byte offsets.
type Span = (u16, u16);

fn stop_word_text((start, end): Span) -> &'static str {
    STOP_WORD_TEXT
        .get(usize::from(start)..usize::from(end))
        .unwrap_or_default()
}

/// The text of `STOP_WORDS`.
const STOP_WORD_TEXT: &str = concat!(
    "notwithstandingthroughoutunderneathalongsideforenenstagainstamongstaproposastrideathwart",
    "barringbeneathbesidesbetweendespitethruouttowardswithoutacrossamidstanenstaroundbeforebe",
    "hindbeyondduringexceptinsidemoduloversuswithinaboutaforeafterasidebelowcircagivensinceun",
    "tilapudatopdownfromintolestlikenearnextontoplussansthantilluntouponbutnoroffperquathevan",
    "viavonyetbyso",
);

static STOP_WORDS: [Span; 98] = [
    (9, 10),
    (222, 227),
    (144, 150),
    (227, 232),
    (232, 237),
    (53, 60),
    (35, 40),
    (35, 44),
    (150, 154),
    (150, 156),
    (60, 65),
    (60, 67),
    (9, 11),
    (9, 12),
    (156, 162),
    (67, 74),
    (267, 271),
    (162, 168),
    (74, 76),
    (237, 242),
    (74, 81),
    (32, 34),
    (81, 88),
    (271, 275),
    (88, 95),
    (168, 174),
    (174, 180),
    (242, 247),
    (95, 102),
    (102, 108),
    (102, 109),
    (109, 116),
    (180, 186),
    (331, 334),
    (361, 363),
    (145, 146),
    (250, 252),
    (247, 252),
    (11, 12),
    (27, 29),
    (116, 123),
    (275, 279),
    (186, 192),
    (110, 112),
    (192, 198),
    (44, 47),
    (44, 53),
    (279, 283),
    (252, 257),
    (12, 14),
    (198, 204),
    (283, 287),
    (36, 37),
    (287, 291),
    (291, 295),
    (204, 210),
    (295, 299),
    (299, 303),
    (334, 337),
    (0, 15),
    (337, 339),
    (337, 340),
    (37, 39),
    (303, 307),
    (45, 47),
    (22, 25),
    (209, 213),
    (340, 343),
    (307, 311),
    (68, 71),
    (343, 346),
    (311, 315),
    (257, 262),
    (363, 365),
    (315, 319),
    (346, 349),
    (15, 22),
    (15, 25),
    (123, 127),
    (123, 130),
    (319, 323),
    (130, 132),
    (130, 136),
    (130, 137),
    (25, 30),
    (25, 35),
    (262, 267),
    (323, 327),
    (327, 329),
    (327, 331),
    (349, 352),
    (210, 216),
    (352, 355),
    (355, 358),
    (3, 7),
    (216, 222),
    (137, 144),
    (358, 361),
];

#[cfg(test)]
mod tests {
    use weavon_ast::Inline;

    use super::{STOP_WORD_TEXT, STOP_WORDS, add_text_case, is_stop_word, stop_word_text};
    use crate::types::TextCase;

    fn cased(case: TextCase, text: &str) -> Vec<Inline> {
        add_text_case(None, case, vec![Inline::Str(text.into())], 128).unwrap_or_default()
    }

    /// Oracle results of the probe that `NEW_CASED_LETTERS` names.
    #[test]
    fn new_letters_end_a_run_as_in_the_oracle() {
        let text = |t: &str| vec![Inline::Str(t.into())];
        assert_eq!(cased(TextCase::Lowercase, "\u{A7CB}"), text("\u{A7CB}"));
        assert_eq!(cased(TextCase::Uppercase, "\u{10D70}"), text("\u{10D70}"));
        assert_eq!(cased(TextCase::Uppercase, "\u{264}"), text("\u{A7CB}"));
        assert_eq!(cased(TextCase::Lowercase, "\u{A7C9}Ab"), text("\u{A7CA}ab"));
        assert_eq!(
            cased(TextCase::CapitalizeAll, "a\u{1C89}"),
            text("A\u{1C89}")
        );
    }

    #[test]
    fn stop_words_match_pre_pack_fingerprint() {
        assert!(
            STOP_WORDS
                .windows(2)
                .all(|pair| stop_word_text(pair[0]) < stop_word_text(pair[1]))
        );
        let mut fp: u64 = 0xcbf2_9ce4_8422_2325;
        for &span in &STOP_WORDS {
            let w = STOP_WORD_TEXT
                .get(usize::from(span.0)..usize::from(span.1))
                .expect("valid span");
            assert!(is_stop_word(w), "{w}");
            for byte in w.bytes().chain([0xFF]) {
                fp = (fp ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        assert_eq!(fp, 0xa3e5_5773_3880_336e);
        assert!(!is_stop_word(""));
        assert!(!is_stop_word("notastopword"));
    }
}
