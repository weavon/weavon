//! Bidirectional reordering, line break opportunities and script detection.

use std::ops::Range;

use unicode_bidi::{BidiInfo, Level};

use crate::bidi::Data;
use crate::fallback::ScriptId;
use crate::line_break::line_breaks;
use crate::properties::{self, flags};

/// The direction of a run of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Left to right.
    Ltr,
    /// Right to left.
    Rtl,
}

/// A run of text with one embedding level, in visual order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BidiRun {
    /// The byte range of the run in the paragraph text.
    pub range: Range<usize>,
    /// The resolved embedding level (even is left to right).
    pub level: u8,
    /// The direction of the run.
    pub direction: Direction,
}

/// Splits text into runs with the Unicode Bidirectional Algorithm (UAX #9)
/// and returns the runs in visual order.
///
/// The text can have more than one paragraph. Paragraphs stay in logical
/// order. `base_dir` sets the paragraph direction; `None` finds it from the
/// first strong character.
pub fn reorder_bidi(paragraph: &str, base_dir: Option<Direction>) -> Vec<BidiRun> {
    let level = base_dir.map(|d| match d {
        Direction::Ltr => Level::ltr(),
        Direction::Rtl => Level::rtl(),
    });
    let info = BidiInfo::new_with_data_source(&Data, paragraph, level);
    let mut out = Vec::new();
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let level = levels.get(run.start).map_or(0, |l| l.number());
            out.push(BidiRun {
                range: run,
                level,
                direction: if level % 2 == 0 {
                    Direction::Ltr
                } else {
                    Direction::Rtl
                },
            });
        }
    }
    out
}

/// Returns the base direction of `paragraph` from its first strong
/// directional character (UAX #9 rules P2 and P3), defaulting to
/// [`Direction::Ltr`].
pub fn paragraph_direction(paragraph: &str) -> Direction {
    let info = BidiInfo::new_with_data_source(&Data, paragraph, None);
    info.paragraphs.first().map_or(Direction::Ltr, |para| {
        if para.level.is_rtl() {
            Direction::Rtl
        } else {
            Direction::Ltr
        }
    })
}

/// A position where a line can break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BreakOpportunity {
    /// The byte offset of the first character of the next line.
    pub offset: usize,
    /// True when the line must break here (after a hard line break, and at
    /// the end of the text).
    pub mandatory: bool,
}

/// Strictness of CJK line-breaking prohibition rules (CSS Text `line-break`,
/// CLReq §3.1.4, JLReq §3.1.7, KLReq §2.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineBreakStrictness {
    /// Relaxes line-start prohibitions on small kana, iteration marks,
    /// prolonged sound marks, middle dots, and wave dashes (suitable for
    /// narrow columns).
    Loose,
    /// Standard CLReq, JLReq, and KLReq prohibition rules.
    #[default]
    Normal,
    /// Applies full strict kinsoku including wave dashes and hyphens at line
    /// start.
    Strict,
}

/// Word-breaking mode for CJK and Hangul text (CSS Text `word-break`,
/// KLReq §2.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WordBreak {
    /// Standard UAX #14 plus CJK kinsoku breaking between CJK characters and
    /// Hangul syllables.
    #[default]
    Normal,
    /// Word-based wrapping (`word-break: keep-all`): never breaks inside
    /// contiguous CJK, Kana, Hangul, or alphanumeric runs without whitespace
    /// or punctuation.
    KeepAll,
}

/// Core characters that must never start a line in any strictness level
/// (closing brackets/quotes, full stops, commas, colons, semicolons, dividing
/// punctuation, and postfix symbols per CLReq §3.1.4, JLReq §3.1.7, KLReq §2.3).
const NO_LINE_START_CORE: &str =
    "、。，．：；？！‼⁇⁈⁉）」』】〉》〕］｝〗〙〛｠｣〟〞”’｡､﹑﹒﹔﹕﹖﹗％‰℃℉°′″";

/// Additional characters prohibited at line start under `Normal` and `Strict`
/// rules (prolonged sound marks, iteration marks, middle dots, and small kana).
const NO_LINE_START_NORMAL: &str =
    "ーｰ々〻ゝゞヽヾ・･·‧ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶｧｨｩｪｫｯｬｭｮ";

/// Additional characters prohibited at line start only under `Strict` rules
/// (hyphens and wave dashes per JLReq cl-03 / KLReq cl-05).
const NO_LINE_START_STRICT: &str = "‐–〜～゠";

/// Characters that must never end a line (opening brackets/quotes and CJK
/// prefix currency/unit symbols per CLReq §3.1.4, JLReq §3.1.7, KLReq §2.3).
const NO_LINE_END: &str = "（「『【〈《〔［｛〖〘〚｟｢〝“‘￥＄￡¥₩№〒";

#[inline(never)]
fn has_char(s: &str, c: char) -> bool {
    !c.is_ascii() && s.chars().any(|x| x == c)
}

/// Returns `true` when `c` is prohibited at the start of a line under
/// `strictness`.
pub fn is_no_line_start(c: char, strictness: LineBreakStrictness) -> bool {
    if c.is_ascii() {
        return false;
    }
    if has_char(NO_LINE_START_CORE, c) {
        return true;
    }
    if strictness == LineBreakStrictness::Loose {
        return false;
    }
    if has_char(NO_LINE_START_NORMAL, c) || ('\u{31F0}'..='\u{31FF}').contains(&c) {
        return true;
    }
    strictness == LineBreakStrictness::Strict && has_char(NO_LINE_START_STRICT, c)
}

/// Returns `true` when `c` is prohibited at the end of a line.
pub fn is_no_line_end(c: char) -> bool {
    has_char(NO_LINE_END, c)
}

/// Returns `true` when `(prev, next)` forms an indivisible character sequence
/// that must never be split across a line break (CLReq §3.1.5, JLReq cl-08,
/// KLReq §2.3): two-em dashes, two-cell ellipses, and chained dividing marks.
pub fn is_indivisible_pair(prev: char, next: char) -> bool {
    matches!(
        (prev, next),
        ('\u{2014}', '\u{2014}')
            | ('\u{2015}', '\u{2015}')
            | ('\u{2014}', '\u{2015}')
            | ('\u{2015}', '\u{2014}')
            | ('\u{2026}', '\u{2026}')
            | ('\u{2025}', '\u{2025}')
            | ('\u{22EF}', '\u{22EF}')
    ) || (is_dividing_mark(prev) && is_dividing_mark(next))
}

fn is_dividing_mark(c: char) -> bool {
    matches!(
        c,
        '！' | '？' | '!' | '?' | '\u{203C}' | '\u{2047}' | '\u{2048}' | '\u{2049}'
    )
}

/// Returns `true` when `c` is a CJK ideograph, kana, bopomofo, or Hangul
/// syllable/jamo character treated as an unbroken word unit under
/// [`WordBreak::KeepAll`].
fn is_keep_all_word_char(c: char) -> bool {
    properties::flags(c) & flags::KEEP_ALL != 0 || c.is_alphanumeric()
}

/// Returns `true` when `c` belongs to a CJK script or fullwidth CJK
/// punctuation block, used to scope ambiguous Western/CJK quote rules so
/// Latin-only text stays untouched.
fn is_cjk_or_fullwidth(c: char) -> bool {
    properties::flags(c) & flags::CJK != 0
}

/// Returns the line break opportunities of `text` from the Unicode Line
/// Breaking Algorithm (UAX #14), with the default CLReq/JLReq/KLReq kinsoku
/// and indivisible-sequence rules on top.
///
/// The last opportunity is the end of the text. Example: `"a b"` gives the
/// offsets 2 and 3.
pub fn line_break_opportunities(text: &str) -> Vec<BreakOpportunity> {
    line_break_opportunities_with(text, LineBreakStrictness::Normal, WordBreak::Normal)
}

/// Returns the line break opportunities of `text` using the specified CJK
/// [`LineBreakStrictness`] and [`WordBreak`] policy.
pub fn line_break_opportunities_with(
    text: &str,
    strictness: LineBreakStrictness,
    word_break: WordBreak,
) -> Vec<BreakOpportunity> {
    let mut out: Vec<BreakOpportunity> = line_breaks(text)
        .filter_map(|BreakOpportunity { offset, mandatory }| {
            if !mandatory {
                let next = text.get(offset..).and_then(|s| s.chars().next());
                let prev = text.get(..offset).and_then(|s| s.chars().next_back());
                if let (Some(p), Some(n)) = (prev, next) {
                    if is_indivisible_pair(p, n) {
                        return None;
                    }
                    // Keep-all forbids breaking inside CJK/Hangul/alphanumeric words.
                    if word_break == WordBreak::KeepAll
                        && is_keep_all_word_char(p)
                        && is_keep_all_word_char(n)
                    {
                        return None;
                    }
                    // Ambiguous curly quotes (“ ” ‘ ’) and middle dot (·) apply
                    // kinsoku prohibitions when adjacent to CJK or fullwidth text,
                    // keeping Latin-only UAX #14 breaks byte-identical.
                    let ambiguous_next = matches!(n, '”' | '’' | '·' | '°' | '′' | '″');
                    let ambiguous_prev = matches!(p, '“' | '‘' | '¥');
                    let cjk_adjacent = is_cjk_or_fullwidth(p) || is_cjk_or_fullwidth(n);
                    if is_no_line_start(n, strictness) && (!ambiguous_next || cjk_adjacent) {
                        return None;
                    }
                    if is_no_line_end(p) && (!ambiguous_prev || cjk_adjacent) {
                        return None;
                    }
                } else if next.is_some_and(|c| is_no_line_start(c, strictness))
                    || prev.is_some_and(is_no_line_end)
                {
                    return None;
                }
            }
            Some(BreakOpportunity { offset, mandatory })
        })
        .collect();

    // Supplement UAX #14 (Unicode 14.0) with CJK East Asian quote boundaries
    // (Unicode 15.1 LB19a: break before “/‘ and after ”/’ in CJK context) and
    // CSS `line-break: loose` relaxations for small kana, iteration marks, and
    // wave dashes. Skipped completely for ASCII-only text.
    if !text.is_ascii() {
        let mut extras: Vec<usize> = Vec::new();
        let mut iter = text.char_indices();
        if let Some((_, mut prev)) = iter.next() {
            for (offset, next) in iter {
                let cjk_quote_break = (matches!(next, '“' | '‘')
                    && is_cjk_or_fullwidth(prev)
                    && !is_no_line_end(prev))
                    || (matches!(prev, '”' | '’')
                        && is_cjk_or_fullwidth(next)
                        && !is_no_line_start(next, strictness));
                let loose_cjk_break = strictness == LineBreakStrictness::Loose
                    && word_break != WordBreak::KeepAll
                    && (is_cjk_or_fullwidth(prev) || is_cjk_or_fullwidth(next))
                    && !is_no_line_end(prev)
                    && !is_indivisible_pair(prev, next)
                    && !is_no_line_start(next, LineBreakStrictness::Loose)
                    && (has_char(NO_LINE_START_NORMAL, next)
                        || has_char(NO_LINE_START_STRICT, next)
                        || ('\u{31F0}'..='\u{31FF}').contains(&next));
                if cjk_quote_break || loose_cjk_break {
                    extras.push(offset);
                }
                prev = next;
            }
        }
        if !extras.is_empty() {
            let mut merged = Vec::with_capacity(out.len() + extras.len());
            let extra = |offset| BreakOpportunity {
                offset,
                mandatory: false,
            };
            let mut extras = extras.into_iter().peekable();
            for opportunity in out {
                while let Some(offset) = extras.next_if(|&offset| offset < opportunity.offset) {
                    merged.push(extra(offset));
                }
                extras.next_if_eq(&opportunity.offset);
                merged.push(opportunity);
            }
            merged.extend(extras.map(extra));
            out = merged;
        }
    }
    out
}

/// Returns the name of the script of `c` if that script needs a complex
/// shaper, else `None`.
pub fn needs_complex_shaper(c: char) -> Option<&'static str> {
    let script = ScriptId::of(c);
    if (ScriptId::Devanagari..=ScriptId::Khmer).contains(&script) {
        return Some(script.name());
    }
    const EXTRA: &str = "Syriac N'Ko Mongolian Balinese Javanese Chakma Adlam";
    let idx = match u32::from(c) {
        0x0700..=0x074F | 0x0860..=0x086F => 0,
        0x07C0..=0x07FF => 1,
        0x1800..=0x18AF | 0x11660..=0x1167F => 2,
        0x1B00..=0x1B7F => 3,
        0xA980..=0xA9DF => 4,
        0x11100..=0x1114F => 5,
        0x1E900..=0x1E95F => 6,
        _ => return None,
    };
    EXTRA.split(' ').nth(idx)
}
