use weavon_ast::{Block, Inline};
use weavon_core::Result;

use crate::BlockKind;
use crate::flow::Draft;
use crate::runs::{TextRun, union};
use crate::segments::{TextLine, is_unspaced_script, needs_space};

const MATH_FONT_PREFIXES: &[&str] = &[
    "cmmi", "cmmib", "cmsy", "cmbsy", "cmex", "msam", "msbm", "eufm", "rsfs", "mtmi", "mtsy",
    "mtex", "txmi", "txsy", "pxmi", "pxsy", "symbol",
];
const MATH_WORDS: &str = "arccos arcsin arctan arg cos cosh cot coth csc deg det dim exp gcd hom \
     if inf ker lg lim liminf limsup ln log max min mod sec sin sinh sup tan tanh";
const SCRIPT_SIZE_RATIO: f32 = 0.85;
const MAX_PRODUCT_LETTERS: usize = 3;
const PART_GAP_EM: f32 = 0.3;

pub(crate) fn is_math_font(font: &str) -> bool {
    let name = font.to_ascii_lowercase();
    let family = name.split_once('+').map_or(name.as_str(), |(_, rest)| rest);
    family.contains("math")
        || MATH_FONT_PREFIXES
            .iter()
            .any(|prefix| family.starts_with(prefix))
}

pub(crate) fn is_equation(lines: &[TextLine<'_>]) -> bool {
    let runs = || lines.iter().flat_map(|line| &line.runs);
    let chars = || runs().flat_map(|run| run.text.chars());
    chars().any(is_relation_or_operator)
        && (runs().any(|run| run.math) || chars().any(is_math_char))
        && !lines.iter().any(has_prose)
}

pub(crate) fn is_formula_line(line: &TextLine<'_>) -> bool {
    let is_math = |run: &TextRun<'_>| run.math || run.text.chars().any(is_math_char);
    line.runs.iter().any(is_math) && !has_prose(line)
}

pub(crate) fn join_parts(drafts: Vec<Draft>, em: f32) -> Result<Vec<Draft>> {
    let mut joined: Vec<Draft> = Vec::with_capacity(drafts.len());
    for draft in drafts {
        match joined.last_mut() {
            Some(last) if is_same_equation(last, &draft, em) => {
                last.bbox = union(last.bbox, draft.bbox)?;
                last.kind = BlockKind::Equation;
                last.caption = None;
                if let (Block::Para(inlines), Block::Para(next)) = (&mut last.block, draft.block) {
                    inlines.push(Inline::Space);
                    inlines.extend(next);
                }
            }
            _ => joined.push(draft),
        }
    }
    Ok(joined)
}

fn is_same_equation(a: &Draft, b: &Draft, em: f32) -> bool {
    let is_part = |draft: &Draft| draft.kind == BlockKind::Equation || draft.math_part;
    let gap = (b.bbox.y0() - a.bbox.y1()).max(a.bbox.y0() - b.bbox.y1());
    (a.kind == BlockKind::Equation || b.kind == BlockKind::Equation)
        && is_part(a)
        && is_part(b)
        && gap <= PART_GAP_EM * em
        && a.bbox.x1().min(b.bbox.x1()) > a.bbox.x0().max(b.bbox.x0())
}

pub(crate) fn has_prose(line: &TextLine<'_>) -> bool {
    let mut word = String::new();
    let mut before: Option<&TextRun<'_>> = None;
    for run in &line.runs {
        let joins = before.is_some_and(|before| {
            before.style.italic == run.style.italic && !needs_space(before, run)
        });
        if !joins {
            if before.is_some_and(|before| is_prose(&word, before.style.italic)) {
                return true;
            }
            word.clear();
        }
        before = Some(run);
        let letters_are_math = run.math || run.size <= SCRIPT_SIZE_RATIO * line.size;
        for c in run.text.chars() {
            if c.is_alphabetic() && !is_math_char(c) && !letters_are_math {
                word.push(c);
            } else if is_prose(&word, run.style.italic) {
                return true;
            } else {
                word.clear();
            }
        }
    }
    before.is_some_and(|before| is_prose(&word, before.style.italic))
}

fn is_prose(word: &str, italic: bool) -> bool {
    let letters = word.chars().count();
    let most = if italic { MAX_PRODUCT_LETTERS } else { 1 };
    word.chars().any(is_unspaced_script)
        || (letters > most && !MATH_WORDS.split_ascii_whitespace().any(|name| name == word))
}

fn is_math_char(c: char) -> bool {
    matches!(c, '\u{2200}'..='\u{22FF}' | '\u{2A00}'..='\u{2AFF}' | '\u{1D400}'..='\u{1D7FF}')
}

fn is_relation_or_operator(c: char) -> bool {
    matches!(c, '=' | '<' | '>' | '\u{2190}'..='\u{21FF}')
        || (is_math_char(c)
            && !matches!(c, '\u{2212}' | '\u{2217}'..='\u{2219}' | '\u{22C5}' | '\u{1D400}'..))
}
