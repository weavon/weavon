use crate::Result;
use weavon_ast::{Block, Inline};
use weavon_pages::layout::is_unspaced_script;

use crate::BlockKind;
use crate::flow::Draft;
use crate::runs::{TextRun, union};
use crate::segments::{TextLine, needs_space};

const MATH_FONT_PREFIXES: &str =
    "cmmi cmmib cmsy cmbsy cmex msam msbm eufm rsfs mtmi mtsy mtex txmi txsy pxmi pxsy";
const SYMBOL_FONTS: &str = "symbol symbolmt symbolps symbolpsmt symbolstd symbolneu";
const MATH_WORDS: &str = "arccos arcsin arctan arg cos cosh cot coth csc deg det dim dt dx dy dz \
     exp gcd hom inf ker lg lim liminf limsup ln log max min mod sec sin sinh sup tan tanh";
const PROSE_WORDS: &str = "add all and any end go he if in is it its my no odd of off on or own so \
     to try up us vs we why";
const ITALIC_PROSE_WORDS: &str = "am an as be do me";
const SCRIPT_SIZE_RATIO: f32 = 0.85;
const MIN_POWER_RISE_EM: f32 = 0.1;
const MAX_PRODUCT_LETTERS: usize = 3;
const PART_GAP_EM: f32 = 0.3;

pub(crate) fn is_math_font_lower(name: &str) -> bool {
    let family = name.split_once('+').map_or(name, |(_, rest)| rest);
    let base = family.split([',', '-']).next().unwrap_or_default();
    family.contains("math")
        || has_word(SYMBOL_FONTS, base)
        || MATH_FONT_PREFIXES
            .split(' ')
            .any(|prefix| family.starts_with(prefix))
}

pub(crate) fn is_equation(lines: &[TextLine<'_>]) -> bool {
    let has = |test: fn(char) -> bool| {
        lines
            .iter()
            .any(|line| line.runs.iter().any(|run| run.text.chars().any(test)))
    };
    let found: Vec<LineWords> = lines.iter().map(LineWords::of).collect();
    let symbols = found.iter().map(|line| line.most_clause_symbols).max();
    let equals = found.iter().any(|line| line.equals);
    let typeset = lines
        .iter()
        .any(|line| line.runs.iter().any(|run| run.math))
        || has(is_math_letter);
    let least_symbols = if typeset && (equals || has(is_operator)) {
        1
    } else {
        2
    };
    let is_algebra = equals
        && !has(is_currency)
        && found.iter().any(|line| line.has_lone_letter)
        && (has(is_arithmetic_sign) || found.iter().any(|line| line.has_exponent));
    has(is_relation_or_operator)
        && (typeset || has(is_math_sign) || is_algebra)
        && symbols >= Some(least_symbols)
        && !found.iter().any(LineWords::is_prose)
}

pub(crate) fn is_formula_line(line: &TextLine<'_>) -> bool {
    let is_math = |run: &TextRun<'_>| run.math || run.text.chars().any(is_math_sign);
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
    LineWords::of(line).is_prose()
}

#[derive(Default)]
struct LineWords {
    prose: bool,
    upright_pair: bool,
    equals: bool,
    has_exponent: bool,
    has_lone_letter: bool,
    most_clause_symbols: usize,
}

impl LineWords {
    fn of(line: &TextLine<'_>) -> Self {
        let mut scan = Scan {
            integral: line
                .runs
                .iter()
                .any(|run| run.text.chars().any(is_integral)),
            ..Scan::default()
        };
        let (_, baseline) = line.anchor();
        let mut before: Option<&TextRun<'_>> = None;
        for run in &line.runs {
            if let Some(before) = before {
                if needs_space(before, run) {
                    scan.push(' ', run);
                } else if before.math != run.math {
                    scan.end_word();
                }
            }
            before = Some(run);
            if run.size > SCRIPT_SIZE_RATIO * line.size {
                run.text.chars().for_each(|c| scan.push(c, run));
                continue;
            }
            scan.end_word();
            scan.line.has_exponent |=
                is_power_base(scan.last) && baseline - run.baseline > MIN_POWER_RISE_EM * line.size;
        }
        scan.end_word();
        scan.line
    }

    fn is_prose(&self) -> bool {
        self.prose
            || (self.upright_pair && !(self.equals && self.has_exponent && self.has_lone_letter))
    }
}

#[derive(Default)]
struct Scan {
    line: LineWords,
    integral: bool,
    clause_symbols: usize,
    last: char,
    spaced: bool,
    word: Word,
}

#[derive(Default)]
struct Word {
    letters: String,
    italic: bool,
    math: bool,
    after_number: bool,
    spaced: bool,
}

impl Scan {
    fn push(&mut self, c: char, run: &TextRun<'_>) {
        if c.is_alphabetic() && !is_math_char(c) && !is_raised_or_lowered(c) {
            if self.word.letters.is_empty() {
                self.word.math = run.math;
                self.word.after_number = self.last.is_ascii_digit() || self.last == '°';
                self.word.spaced = self.spaced;
            }
            self.word.italic |= run.style.italic;
            self.word.letters.push(c);
            self.line.has_exponent |= self.last == '^';
        } else {
            self.end_word();
            if c.is_whitespace() {
                self.spaced = true;
                return;
            }
            match c {
                '=' => self.line.equals = true,
                ',' | ';' => self.clause_symbols = 0,
                '^' | '²' | '³' | '¹' | '\u{2070}'..='\u{207F}' => {
                    self.line.has_exponent |= is_power_base(self.last) || c == 'ⁿ';
                }
                _ if is_operator(c) || is_math_letter(c) => self.add_symbols(1),
                _ => {}
            }
        }
        self.spaced = false;
        self.last = c;
    }

    fn end_word(&mut self) {
        let word = std::mem::take(&mut self.word);
        if word.letters.is_empty() {
            return;
        }
        let mut letters = word.letters.as_str();
        while let Some(rest) = without_differential(letters).filter(|_| self.integral) {
            letters = rest;
        }
        let count = letters.chars().count();
        let is_function = has_word(MATH_WORDS, letters);
        if !is_function {
            self.line.prose |= word.is_prose(letters, count);
            self.line.upright_pair |= count == 2 && !word.italic && !word.math;
        }
        let capital = letters.starts_with(char::is_uppercase);
        let is_unit = word.after_number && (word.spaced || capital) && !word.italic && !word.math;
        if !is_unit {
            self.add_symbols(if is_function { 1 } else { count.max(1) });
        }
        self.line.has_lone_letter |= count == 1 && !word.after_number;
    }

    fn add_symbols(&mut self, count: usize) {
        self.clause_symbols += count;
        self.line.most_clause_symbols = self.line.most_clause_symbols.max(self.clause_symbols);
    }
}

impl Word {
    fn is_prose(&self, letters: &str, count: usize) -> bool {
        if count < 2 {
            return letters.chars().any(is_unspaced_script);
        }
        let lower = letters.to_lowercase();
        if has_word(PROSE_WORDS, &lower) || !letters.chars().all(is_symbol_letter) {
            return true;
        }
        let cased = if count > MAX_PRODUCT_LETTERS {
            &lower
        } else {
            letters
        };
        let reads_as_word = count >= MAX_PRODUCT_LETTERS
            && letters.is_ascii()
            && cased
                .bytes()
                .skip(1)
                .any(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'));
        if self.math {
            reads_as_word
        } else if self.italic {
            reads_as_word || count > MAX_PRODUCT_LETTERS || has_word(ITALIC_PROSE_WORDS, &lower)
        } else {
            count > 2
        }
    }
}

fn has_word(words: &str, word: &str) -> bool {
    words.split_ascii_whitespace().any(|other| other == word)
}

fn without_differential(letters: &str) -> Option<&str> {
    let variable = letters.chars().next_back()?;
    letters.strip_suffix(variable)?.strip_suffix('d')
}

fn is_power_base(c: char) -> bool {
    c.is_alphabetic() || c == ')'
}

fn is_symbol_letter(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(c, 'µ' | 'ħ' | 'ı' | 'ȷ' | 'Α'..='Ω' | 'α'..='ω' | 'ϐ'..='ϵ' | '\u{2100}'..='\u{214F}')
}

fn is_raised_or_lowered(c: char) -> bool {
    matches!(c, 'ª' | 'º' | '\u{2070}'..='\u{209C}')
}

fn is_currency(c: char) -> bool {
    matches!(c, '$' | '¢'..='¥' | '\u{20A0}'..='\u{20CF}')
}

fn is_integral(c: char) -> bool {
    matches!(c, '∫'..='∳' | '\u{2A0B}'..='\u{2A1C}')
}

fn is_operator(c: char) -> bool {
    is_integral(c)
        || matches!(c, '∀'..='∄' | '∆' | '∇' | '∏'..='∑' | '√'..='∜' | '⋀'..='⋃' | '\u{2A00}'..='\u{2A0A}')
}

fn is_math_letter(c: char) -> bool {
    matches!(c, '\u{1D400}'..='\u{1D7CB}')
}

fn is_math_char(c: char) -> bool {
    matches!(c, '\u{2200}'..='\u{22FF}' | '\u{2A00}'..='\u{2AFF}' | '\u{1D400}'..='\u{1D7FF}')
}

fn is_arithmetic_sign(c: char) -> bool {
    matches!(c, '\u{2212}' | '\u{2217}'..='\u{2219}' | '\u{22C5}')
}

fn is_math_sign(c: char) -> bool {
    is_math_char(c) && !is_arithmetic_sign(c) && !matches!(c, '\u{1D400}'..)
}

fn is_relation_or_operator(c: char) -> bool {
    matches!(c, '=' | '<' | '>' | '\u{2190}'..='\u{21FF}') || is_math_sign(c)
}
