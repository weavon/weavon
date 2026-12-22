//! Hyphenation, as the TeXbook describes it in appendix H.

use std::collections::BTreeMap;

use crate::budget::{Meter, MeteredVec};
use crate::engine::{Cmd, Engine, Run};
use crate::error::{Halt, Problem};
use crate::format::{Formatted, Reader, Stored, Writer, require};
use crate::node::{Discretionary, Glyph, KernKind, Language, MathEdge, Node, Nodes, Whatsit};
use crate::primitives::{Command, IntParam, Primitive};
use crate::store::Scalars;
use crate::tfm::{LigatureOp, Pair};
use crate::token::{Cat, Shared};

/// The largest number of letters of a word that TeX hyphenates, and of a
/// pattern.
const MAX_LETTERS: usize = 63;

/// The code of the start or the end of a word in a pattern.
const EDGE: u8 = 0;

/// A place after a number of letters of a pattern, with its hyphen level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Level {
    pub(crate) letters: u8,
    pub(crate) level: u8,
}

/// A node of the tree of all patterns. The first letter of each path is the
/// number of the language.
#[derive(Debug, Clone, Default)]
pub(crate) struct PatternNode {
    pub(crate) letter: u8,
    pub(crate) sibling: u32,
    pub(crate) child: u32,
    pub(crate) levels: Shared<Level>,
}

#[derive(Debug)]
pub(crate) struct Hyphenation {
    /// The node 0 is the root. No link leads to it, so a link 0 is the end.
    pub(crate) patterns: MeteredVec<PatternNode>,
    /// `true` when a paragraph used the patterns. After that, `\patterns` is
    /// too late.
    pub(crate) is_used: bool,
    /// The words of `\hyphenation` after the number of their language, with
    /// the number of letters before each hyphen.
    pub(crate) exceptions: BTreeMap<Vec<u8>, Shared<u8>>,
    /// The `\lccode` values at the time of `\patterns`, for
    /// `\savinghyphcodes`.
    pub(crate) codes: BTreeMap<u8, Shared<u8>>,
}

const EXCEPTION_OVERHEAD: usize = 96;

impl Hyphenation {
    pub(crate) fn new(meter: &Meter) -> Self {
        Hyphenation {
            patterns: MeteredVec::new(meter),
            is_used: false,
            exceptions: BTreeMap::new(),
            codes: BTreeMap::new(),
        }
    }

    fn child(&self, node: u32, letter: u8) -> (Option<u32>, usize) {
        let mut read = 1;
        let mut next = self
            .patterns
            .get(node as usize)
            .map_or(0, |node| node.child);
        while next != 0 {
            read += 1;
            let node = &self.patterns[next as usize];
            if node.letter == letter {
                return (Some(next), read);
            }
            next = node.sibling;
        }
        (None, read)
    }

    fn child_or_new(&mut self, node: u32, letter: u8) -> Result<(u32, usize), Halt> {
        if self.patterns.is_empty() {
            self.patterns.push(PatternNode::default())?;
        }
        let (child, read) = self.child(node, letter);
        if let Some(child) = child {
            return Ok((child, read));
        }
        let new = self.patterns.len() as u32;
        self.patterns.push(PatternNode {
            letter,
            sibling: self.patterns[node as usize].child,
            ..PatternNode::default()
        })?;
        self.patterns[node as usize].child = new;
        Ok((new, read))
    }

    pub(crate) fn add_exception(
        &mut self,
        word: Vec<u8>,
        hyphens: Shared<u8>,
        meter: &Meter,
    ) -> Result<(), Halt> {
        if !self.exceptions.contains_key(&word) {
            meter.keep(word.len() + EXCEPTION_OVERHEAD)?;
        }
        self.exceptions.insert(word, hyphens);
        Ok(())
    }

    pub(crate) fn save(&self, out: &mut Writer) -> Formatted<()> {
        out.count(self.patterns.len())?;
        self.patterns.iter().try_for_each(|node| node.save(out))?;
        out.count(self.exceptions.len())?;
        for (word, hyphens) in &self.exceptions {
            out.text(word)?;
            hyphens.save(out)?;
        }
        out.count(self.codes.len())?;
        for (language, codes) in &self.codes {
            language.save(out)?;
            codes.save(out)?;
        }
        Ok(())
    }

    /// Reads the patterns and the exceptions of a format. As in TeX, no
    /// `\patterns` can come after a format.
    pub(crate) fn load(&mut self, input: &mut Reader<'_>) -> Formatted<()> {
        self.is_used = true;
        let count = input.count()?;
        for number in 0..count {
            let node = PatternNode::load(input)?;
            // The links lead away from the root, so each search ends.
            let (sibling, child) = (node.sibling as usize, node.child as usize);
            require(sibling < number.max(1))?;
            require(child == 0 || (number + 1..count).contains(&child))?;
            self.patterns.push(node)?;
        }
        for _ in 0..input.count()? {
            let word = input.text()?.to_vec();
            require(!self.exceptions.contains_key(&word))?;
            let hyphens = Shared::load(input)?;
            let meter = input.meter.clone();
            self.add_exception(word, hyphens, &meter)?;
        }
        for _ in 0..input.count()? {
            let language = u8::load(input)?;
            let codes = Shared::load(input)?;
            require(self.codes.insert(language, codes).is_none())?;
        }
        Ok(())
    }
}

/// A word that hyphenation can change. The nodes `before..end` of the list
/// make it, and `before` can be a node with a character before the word.
struct Found {
    font: u16,
    first: usize,
    end: usize,
    letters: Vec<u8>,
    /// The same letters with their `\lccode` values.
    codes: Vec<u8>,
    /// The character at the right of the word.
    right: Option<u8>,
    hyphen: u8,
}

/// The word that [`Engine::rebuild`] makes nodes for. Its letters start at the
/// index 1. The index 0 is the character before the word.
struct Letters {
    font: u16,
    codes: Vec<Option<u8>>,
    /// `true` for each index after which a hyphen can come.
    hyphens: Vec<bool>,
    start: Start,
}

/// The nodes before the first letter that belong to the word.
#[derive(Default)]
struct Start {
    original: Vec<u8>,
    is_ligature: bool,
    left_boundary: bool,
}

struct Rebuilt {
    /// The index of the last letter in the nodes.
    end: usize,
    nodes: Vec<Node>,
    /// The first place at which a hyphen changes a ligature or a kern.
    passed: Option<usize>,
}

impl Engine<'_> {
    /// Adds a discretionary to each place at which a word of the paragraph can
    /// have a hyphen.
    pub(crate) fn hyphenate_paragraph(
        &mut self,
        nodes: Nodes,
        language: &mut Language,
    ) -> Run<Nodes> {
        self.hyphenation.is_used = true;
        let mut out = self.nodes();
        out.extend(nodes.first().cloned())?;
        let mut breaks_at_glue = true;
        let mut index = 0;
        while let Some(node) = nodes.get(index) {
            self.charge(1)?;
            let mut next = index + 1;
            match node {
                Node::Whatsit(whatsit) => {
                    if let Whatsit::Language(new) = **whatsit {
                        *language = new;
                    }
                }
                Node::Math(edge, _) => breaks_at_glue = *edge == MathEdge::Off,
                Node::Glue(..) | Node::Leaders(_) if breaks_at_glue => {
                    if let Some(found) = self.find_word(&nodes, next, language)?
                        && let Some(hyphens) = self.find_hyphens(&found, *language)?
                    {
                        let end = found.end;
                        self.hyphenate_word(&nodes, found, hyphens, next, &mut out)?;
                        next = end;
                    }
                }
                Node::Discretionary(parts) => {
                    let end = (next + parts.replace).min(nodes.len());
                    out.extend(nodes[next..end].iter().cloned())?;
                    next = end;
                }
                _ => {}
            }
            out.extend(nodes.get(next).cloned())?;
            index = next;
        }
        Ok(out)
    }

    fn lower_code(&self, code: u8, language: Language) -> u8 {
        match self.hyphenation.codes.get(&language.number) {
            Some(codes) => codes.items().get(usize::from(code)).copied().unwrap_or(0),
            None => {
                let lower = self.vars.scalar(Scalars::LowerCode, u32::from(code));
                u8::try_from(lower).unwrap_or(0)
            }
        }
    }

    /// Finds the word after a space. Punctuation can come before it.
    fn find_word(
        &mut self,
        nodes: &[Node],
        start: usize,
        language: &mut Language,
    ) -> Run<Option<Found>> {
        let mut index = start;
        let (font, first) = loop {
            self.charge(1)?;
            let (font, code) = match nodes.get(index) {
                Some(Node::Char(glyph)) => (glyph.font, glyph.code),
                Some(Node::Ligature(ligature)) => match ligature.original.items().first() {
                    Some(code) => (ligature.glyph.font, *code),
                    None => {
                        index += 1;
                        continue;
                    }
                },
                Some(Node::Kern(_, KernKind::Font)) => {
                    index += 1;
                    continue;
                }
                Some(Node::Whatsit(whatsit)) => {
                    if let Whatsit::Language(new) = **whatsit {
                        *language = new;
                    }
                    index += 1;
                    continue;
                }
                _ => return Ok(None),
            };
            let lower = self.lower_code(code, *language);
            if lower == 0 {
                index += 1;
                continue;
            }
            if lower != code && self.vars.int(IntParam::UcHyph) <= 0 {
                return Ok(None);
            }
            break (font, index);
        };
        let Ok(hyphen) = u8::try_from(self.font(font).hyphen_char) else {
            return Ok(None);
        };
        let least = usize::from(language.left_min) + usize::from(language.right_min);
        if least > MAX_LETTERS {
            return Ok(None);
        }
        let boundary = self.font(font).metrics.boundary;
        let mut found = Found {
            font,
            first,
            end: first,
            letters: Vec::new(),
            codes: Vec::new(),
            right: None,
            hyphen,
        };
        'word: loop {
            self.charge(1)?;
            match nodes.get(index) {
                Some(Node::Char(glyph)) if glyph.font == font => {
                    let lower = self.lower_code(glyph.code, *language);
                    if lower == 0 || found.letters.len() == MAX_LETTERS {
                        found.right = Some(glyph.code);
                        break;
                    }
                    found.letters.push(glyph.code);
                    found.codes.push(lower);
                    found.right = None;
                }
                Some(Node::Ligature(ligature)) if ligature.glyph.font == font => {
                    let original = ligature.original.items();
                    let count = found.letters.len();
                    for code in original {
                        let lower = self.lower_code(*code, *language);
                        if lower == 0 || found.letters.len() == MAX_LETTERS {
                            // The word ends before the ligature.
                            found.letters.truncate(count);
                            found.codes.truncate(count);
                            found.right = original.first().copied();
                            break 'word;
                        }
                        found.letters.push(*code);
                        found.codes.push(lower);
                    }
                    found.right = boundary.filter(|_| ligature.right_boundary);
                }
                Some(Node::Kern(_, KernKind::Font)) => found.right = boundary,
                _ => break,
            }
            index += 1;
            found.end = index;
        }
        if found.letters.len() < least {
            return Ok(None);
        }
        loop {
            self.charge(1)?;
            match nodes.get(index) {
                Some(Node::Char(_) | Node::Ligature(_) | Node::Kern(_, KernKind::Font)) => {
                    index += 1;
                }
                Some(
                    Node::Kern(..)
                    | Node::Whatsit(_)
                    | Node::Glue(..)
                    | Node::Leaders(_)
                    | Node::Penalty(_)
                    | Node::Insert(_)
                    | Node::Adjust(_)
                    | Node::Mark(_),
                ) => return Ok(Some(found)),
                _ => return Ok(None),
            }
        }
    }

    /// Finds the places for hyphens. The index of a place is the number of
    /// letters before it.
    fn find_hyphens(&mut self, word: &Found, language: Language) -> Run<Option<Vec<bool>>> {
        let count = word.codes.len();
        let mut levels = vec![0_u8; count + 2];
        let mut key = vec![language.number];
        key.extend(&word.codes);
        self.charge(count)?;
        if let Some(hyphens) = self.hyphenation.exceptions.get(&key) {
            for letters in hyphens.items() {
                if let Some(level) = levels.get_mut(usize::from(*letters)) {
                    *level = 1;
                }
            }
        } else {
            let (root, _) = self.hyphenation.child(0, language.number);
            let Some(root) = root else { return Ok(None) };
            let mut text = vec![EDGE];
            text.extend(&word.codes);
            text.push(EDGE);
            let last = count + 1 - usize::from(language.right_min).min(count + 1);
            for start in 0..=last {
                let mut node = root;
                for letter in &text[start..] {
                    let (child, read) = self.hyphenation.child(node, *letter);
                    self.charge(read)?;
                    let Some(child) = child else { break };
                    node = child;
                    let found = self.hyphenation.patterns[node as usize].levels.items();
                    for level in found {
                        let index = (start + usize::from(level.letters)).checked_sub(1);
                        if let Some(old) = index.and_then(|index| levels.get_mut(index)) {
                            *old = level.level.max(*old);
                        }
                    }
                }
            }
        }
        let allowed = usize::from(language.left_min)..=count - usize::from(language.right_min);
        let hyphens: Vec<bool> = (0..=count)
            .map(|index| allowed.contains(&index) && levels[index] % 2 == 1)
            .collect();
        Ok(hyphens.contains(&true).then_some(hyphens))
    }

    /// Builds the nodes of a word again, with its discretionaries, and adds
    /// them to `out` after the nodes from `start` to the word.
    fn hyphenate_word(
        &mut self,
        nodes: &[Node],
        found: Found,
        hyphens: Vec<bool>,
        start: usize,
        out: &mut Nodes,
    ) -> Run<()> {
        let font = found.font;
        let mut first = found.first;
        let mut codes: Vec<Option<u8>> = vec![None];
        codes.extend(found.letters.iter().copied().map(Some));
        let mut letters = Letters {
            font,
            codes,
            hyphens,
            start: Start::default(),
        };
        let mut from = 0;
        let before = found.first.checked_sub(1).filter(|before| *before >= start);
        match before.map(|before| &nodes[before]) {
            Some(Node::Char(glyph)) if glyph.font == font => {
                letters.codes[0] = Some(glyph.code);
                letters.start.original = vec![glyph.code];
                first -= 1;
            }
            Some(Node::Ligature(ligature)) if ligature.glyph.font == font => {
                let original = ligature.original.items();
                first -= 1;
                if !original.is_empty() || !ligature.left_boundary {
                    letters.codes[0] = Some(ligature.glyph.code);
                    letters.start = Start {
                        original: original.to_vec(),
                        is_ligature: true,
                        left_boundary: ligature.left_boundary,
                    };
                }
            }
            Some(Node::Char(_) | Node::Ligature(_)) => {}
            _ => {
                let starts_at_boundary = matches!(&nodes[found.first], Node::Ligature(ligature) if ligature.left_boundary);
                if !starts_at_boundary {
                    from = 1;
                }
            }
        }
        out.extend(nodes[start..first].iter().cloned())?;
        let last = found.letters.len();
        let mut index = from;
        while index <= last {
            let line = index;
            let rebuilt = self.rebuild(&letters, index, last, found.right, Some(found.hyphen))?;
            index = rebuilt.end + 1;
            match rebuilt.passed {
                None => {
                    out.extend(rebuilt.nodes)?;
                    if letters.hyphens[index - 1] {
                        index = self.add_hyphens(
                            &mut letters,
                            &found,
                            index,
                            index - 1,
                            index,
                            Vec::new(),
                            out,
                        )?;
                    }
                }
                Some(passed) => {
                    index = self.add_hyphens(
                        &mut letters,
                        &found,
                        line,
                        passed,
                        index,
                        rebuilt.nodes,
                        out,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Adds a discretionary for the hyphen after `passed` letters. The nodes
    /// `major` have the letters from `line` to before `index` without a
    /// hyphen. Returns the index of the next letter.
    #[allow(
        clippy::too_many_arguments,
        reason = "each value is a part of one state"
    )]
    fn add_hyphens(
        &mut self,
        letters: &mut Letters,
        found: &Found,
        mut line: usize,
        mut passed: usize,
        mut index: usize,
        mut major: Vec<Node>,
        out: &mut Nodes,
    ) -> Run<usize> {
        let last = found.letters.len();
        let font = letters.font;
        loop {
            letters.hyphens[passed] = false;
            let mut pre = self.nodes();
            let mut end = passed;
            let has_hyphen = self.new_glyph(font, found.hyphen)?.is_some();
            let mut saved = None;
            if has_hyphen {
                end += 1;
                if letters.codes.len() == end {
                    letters.codes.push(None);
                }
                saved = Some(letters.codes[end].replace(found.hyphen));
            }
            let boundary = self.font(font).metrics.boundary;
            while line <= end {
                let rebuilt = self.rebuild(letters, line, end, boundary, None)?;
                line = rebuilt.end + 1;
                pre.extend(rebuilt.nodes)?;
            }
            if let Some(code) = saved {
                letters.codes[end] = code;
                line = end;
                end -= 1;
            }
            debug_assert_eq!(end, passed);
            let mut post = self.nodes();
            let mut boundary_at = None;
            if self.font(font).metrics.program_of(None).is_some() {
                line -= 1;
                boundary_at = Some((line, letters.codes[line].take()));
            }
            while line < index {
                loop {
                    let rebuilt = self.rebuild(letters, line, last, found.right, None)?;
                    line = rebuilt.end + 1;
                    if let Some((at, code)) = boundary_at.take() {
                        letters.codes[at] = code;
                    }
                    post.extend(rebuilt.nodes)?;
                    if line >= index {
                        break;
                    }
                }
                while line > index {
                    let rebuilt = self.rebuild(letters, index, last, found.right, None)?;
                    index = rebuilt.end + 1;
                    major.extend(rebuilt.nodes);
                }
            }
            if major.len() <= 127 {
                let parts = self.hold(Discretionary {
                    pre: self.freeze(pre)?,
                    post: self.freeze(post)?,
                    replace: major.len(),
                })?;
                out.push(Node::Discretionary(parts))?;
            }
            out.extend(std::mem::take(&mut major))?;
            passed = index - 1;
            line = index;
            if !letters.hyphens[passed] {
                return Ok(index);
            }
        }
    }

    /// Makes the nodes for the letters from `index`, up to a place at which no
    /// ligature and no kern joins two letters. `hyphen` is the character that
    /// a break can put after a letter.
    fn rebuild(
        &mut self,
        letters: &Letters,
        index: usize,
        last: usize,
        boundary: Option<u8>,
        hyphen: Option<u8>,
    ) -> Run<Rebuilt> {
        let font = letters.font;
        let mut at = index;
        let mut boundary = boundary;
        let mut hyphen = hyphen;
        let mut passed = None;
        let mut nodes: Vec<Node> = Vec::new();
        let glyph = |code| Node::Char(Glyph { font, code });
        let mut left = letters.codes[index];
        let mut start = 0;
        let mut is_ligature = false;
        let mut left_hit = false;
        let mut right_hit = false;
        if index == 0 {
            is_ligature = letters.start.is_ligature;
            left_hit = is_ligature && letters.start.left_boundary;
            nodes.extend(letters.start.original.iter().copied().map(glyph));
        } else if let Some(left) = left {
            nodes.push(glyph(left));
        }
        // The characters that ligature commands made at the right of the
        // cursor, each with the letter that it replaces.
        let mut made: Vec<(u8, Option<u8>)> = Vec::new();
        let next_letter = |at: usize, boundary| match at < last {
            true => letters.codes[at + 1],
            false => boundary,
        };
        let hyphen_at = |at: usize, hyphen: Option<u8>| {
            hyphen.filter(|_| letters.hyphens.get(at).copied().unwrap_or(false))
        };
        let mut right = next_letter(at, boundary);
        let mut right_hyphen = hyphen_at(at, hyphen);
        loop {
            // The program of the font runs until the cursor moves.
            let mut kern = None;
            loop {
                let metrics = &self.fonts[usize::from(font)].metrics;
                if let Some(code) = right_hyphen {
                    let (pair, read) = metrics.pair(left, code);
                    self.charge(read + 1)?;
                    right_hyphen = None;
                    if pair.is_some() {
                        passed = passed.or(Some(at));
                        hyphen = None;
                    }
                    continue;
                }
                let (pair, read) = match right {
                    Some(right) => metrics.pair(left, right),
                    None => (None, 1),
                };
                self.charge(read + 1)?;
                if pair.is_some() && hyphen_at(at, hyphen).is_some() {
                    passed = Some(at);
                    hyphen = None;
                }
                let op = match pair {
                    None => break,
                    Some(Pair::Kern(size)) => {
                        kern = Some(size);
                        break;
                    }
                    Some(Pair::Ligature(op)) => op,
                };
                if left.is_none() {
                    left_hit = true;
                }
                if at == last && made.is_empty() {
                    right_hit = true;
                }
                let LigatureOp {
                    code,
                    keeps_left,
                    keeps_right,
                    moves,
                } = op;
                let is_before = keeps_left && keeps_right && moves == 1;
                match (keeps_left, keeps_right, moves) {
                    (false, true, 0 | 1) => {
                        left = Some(code);
                        is_ligature = true;
                    }
                    (true, false, 0 | 1) => {
                        right = Some(code);
                        match made.last_mut() {
                            Some(top) => top.0 = code,
                            None if at == last => {
                                boundary = None;
                                made.push((code, None));
                            }
                            None => made.push((code, letters.codes[at + 1])),
                        }
                    }
                    (true, true, 0) => {
                        self.check_pending(made.len())?;
                        right = Some(code);
                        made.push((code, None));
                    }
                    (true, true, 1 | 2) => {
                        if is_ligature {
                            self.wrap_ligature(
                                font,
                                left,
                                &mut nodes,
                                start,
                                &mut left_hit,
                                false,
                            )?;
                        }
                        start = nodes.len();
                        left = Some(code);
                        is_ligature = true;
                    }
                    _ => {
                        left = Some(code);
                        is_ligature = true;
                        if let Some((_, original)) = made.pop() {
                            if let Some(code) = original {
                                nodes.push(glyph(code));
                                at += 1;
                            }
                            (right, right_hyphen) = match made.last() {
                                Some((code, _)) => (Some(*code), right_hyphen),
                                None => (next_letter(at, boundary), hyphen_at(at, hyphen)),
                            };
                        } else if at == last {
                            break;
                        } else {
                            nodes.extend(right.map(glyph));
                            at += 1;
                            right = next_letter(at, boundary);
                            right_hyphen = hyphen_at(at, hyphen);
                        }
                    }
                }
                if moves > 0 && !is_before {
                    break;
                }
            }
            if is_ligature {
                let hits_right = right_hit && made.is_empty();
                self.wrap_ligature(font, left, &mut nodes, start, &mut left_hit, hits_right)?;
                right_hit &= !hits_right;
            }
            if let Some(size) = kern {
                nodes.push(Node::Kern(size, KernKind::Font));
            }
            let Some((code, original)) = made.pop() else {
                return Ok(Rebuilt {
                    end: at,
                    nodes,
                    passed,
                });
            };
            start = nodes.len();
            left = Some(code);
            is_ligature = true;
            if let Some(code) = original {
                nodes.push(glyph(code));
                at += 1;
            }
            (right, right_hyphen) = match made.last() {
                Some((code, _)) => (Some(*code), right_hyphen),
                None => (next_letter(at, boundary), hyphen_at(at, hyphen)),
            };
        }
    }

    fn wrap_ligature(
        &self,
        font: u16,
        left: Option<u8>,
        nodes: &mut Vec<Node>,
        start: usize,
        left_hit: &mut bool,
        right_hit: bool,
    ) -> Run<()> {
        let Some(code) = left else { return Ok(()) };
        let original: Vec<u8> = nodes
            .drain(start..)
            .filter_map(|node| match node {
                Node::Char(glyph) => Some(glyph.code),
                _ => None,
            })
            .collect();
        let glyph = Glyph { font, code };
        let left_hit = std::mem::take(left_hit);
        nodes.push(self.new_ligature(glyph, &original, left_hit, right_hit)?);
        Ok(())
    }

    /// Runs `\hyphenation`.
    pub(crate) fn add_hyphenation(&mut self) -> Run<()> {
        self.scan_left_brace()?;
        let language = self.language_with(self.vars.int(IntParam::Language));
        let mut word = vec![language.number];
        let mut hyphens = Vec::new();
        loop {
            let token = self.next_expanded()?;
            let Some(token) = token else { return Ok(()) };
            let ch = match self.cmd(token) {
                Cmd::Char(ch, Cat::Letter | Cat::Other) | Cmd::CharDef(ch) => ch,
                Cmd::Primitive(Primitive::Command(Command::Char)) => self.scan_char_code()?,
                cmd @ Cmd::Char(_, Cat::Space | Cat::EndGroup) => {
                    if word.len() > 2 {
                        let hyphens = Shared::new(&hyphens, &self.meter)?;
                        let word = std::mem::take(&mut word);
                        self.hyphenation.add_exception(word, hyphens, &self.meter)?;
                    }
                    if matches!(cmd, Cmd::Char(_, Cat::EndGroup)) {
                        return Ok(());
                    }
                    word = vec![language.number];
                    hyphens.clear();
                    continue;
                }
                _ => {
                    self.report_token(Problem::BadHyphenation, Some(token))?;
                    continue;
                }
            };
            if ch == '-' {
                if hyphens.len() <= MAX_LETTERS {
                    hyphens.push(word.len() as u8 - 1);
                }
                continue;
            }
            let code = u8::try_from(ch as u32).unwrap_or(0);
            match self.lower_code(code, language) {
                0 => self.report(Problem::NotLetter, ch.to_string())?,
                lower if word.len() <= MAX_LETTERS => word.push(lower),
                _ => {}
            }
        }
    }

    /// Runs `\patterns`.
    pub(crate) fn add_patterns(&mut self) -> Run<()> {
        if self.hyphenation.is_used {
            self.report(Problem::LatePatterns, "")?;
            self.scan_text_to_scratch(false)?;
            return Ok(());
        }
        self.scan_left_brace()?;
        let language = self.language_with(self.vars.int(IntParam::Language)).number;
        if self.vars.int(IntParam::SavingHyphCodes) > 0 {
            let codes: Vec<u8> = (0..=255)
                .map(|code| u8::try_from(self.vars.scalar(Scalars::LowerCode, code)).unwrap_or(0))
                .collect();
            let codes = Shared::new(&codes, &self.meter)?;
            self.hyphenation.codes.insert(language, codes);
        }
        let mut letters: Vec<u8> = Vec::new();
        let mut levels = vec![0_u8];
        let mut after_digit = false;
        loop {
            let Some(token) = self.next_expanded()? else {
                return Ok(());
            };
            match self.cmd(token) {
                Cmd::Char(ch, Cat::Letter | Cat::Other) => {
                    if !after_digit && let Some(digit) = ch.to_digit(10) {
                        if letters.len() < MAX_LETTERS
                            && let Some(level) = levels.last_mut()
                        {
                            *level = digit as u8;
                            after_digit = true;
                        }
                        continue;
                    }
                    let code = if ch == '.' {
                        EDGE
                    } else {
                        let lower = self.vars.scalar(Scalars::LowerCode, ch as u32);
                        if lower == 0 {
                            self.report(Problem::NotLetter, ch.to_string())?;
                        }
                        u8::try_from(lower).unwrap_or(0)
                    };
                    if letters.len() < MAX_LETTERS {
                        letters.push(code);
                        levels.push(0);
                        after_digit = false;
                    }
                }
                cmd @ Cmd::Char(_, Cat::Space | Cat::EndGroup) => {
                    if !letters.is_empty() {
                        self.add_pattern(language, &letters, &mut levels)?;
                    }
                    if matches!(cmd, Cmd::Char(_, Cat::EndGroup)) {
                        return Ok(());
                    }
                    letters.clear();
                    levels.clear();
                    levels.push(0);
                    after_digit = false;
                }
                _ => self.report_token(Problem::BadPatterns, Some(token))?,
            }
        }
    }

    fn add_pattern(&mut self, language: u8, letters: &[u8], levels: &mut [u8]) -> Run<()> {
        if letters.first() == Some(&EDGE) {
            levels[0] = 0;
        }
        if letters.last() == Some(&EDGE) {
            levels[letters.len()] = 0;
        }
        let (mut node, read) = self.hyphenation.child_or_new(0, language)?;
        self.charge(read)?;
        for letter in letters {
            let (child, read) = self.hyphenation.child_or_new(node, *letter)?;
            self.charge(read)?;
            node = child;
        }
        let found: Vec<Level> = levels
            .iter()
            .enumerate()
            .filter(|(_, level)| **level != 0)
            .map(|(letters, level)| Level {
                letters: letters as u8,
                level: *level,
            })
            .collect();
        if !self.hyphenation.patterns[node as usize]
            .levels
            .items()
            .is_empty()
        {
            self.report(Problem::DuplicatePattern, "")?;
        }
        self.hyphenation.patterns[node as usize].levels = Shared::new(&found, &self.meter)?;
        Ok(())
    }
}
