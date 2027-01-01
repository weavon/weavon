//! Matches the custom terms and glob patterns of the redaction options.

use std::collections::VecDeque;
use weavon_ast::slicing::EditExt as _;
use weavon_core::shared::IntoText;

use crate::shared::{nfc, nfc_with_spans};
use crate::{Error, Result};

use super::RedactOptions;
use super::pii::{plain, record};
use super::reading::{plain_text, straight_quote};

// Scan the reversed trie to get the longest term at each start in one pass.
// A state needs only its longest output, even if many terms share a suffix.
#[derive(Default)]
struct State {
    edges: Vec<(u8, usize)>,
    failure: usize,
    longest: usize,
}

pub(super) struct Terms {
    nodes: Vec<State>,
    max_bytes: usize,
    insensitive: bool,
    required: Vec<(usize, usize)>,
    visited: Vec<std::sync::atomic::AtomicBool>,
}

impl Terms {
    /// Compiles the terms of the user. A Markdown reader gives a dash for `--`
    /// and an ellipsis for `...`, so a term also matches in that form.
    pub(super) fn of(options: &RedactOptions) -> Result<Self> {
        let mut trie = Self::empty(options.case_insensitive);
        for term in &options.terms {
            if plain_text(term).trim().is_empty() {
                return Err(Error::Option(
                    cold!("A redaction term needs a visible character.").into_text(),
                ));
            }
            let original = trie.insert(term);
            let typeset = term
                .replace("---", "\u{2014}")
                .replace("--", "\u{2013}")
                .replace("...", "\u{2026}");
            let other = if typeset != *term && term.contains(char::is_alphanumeric) {
                trie.insert(&typeset)
            } else {
                original
            };
            trie.required.push((original, other));
        }
        trie.visited = (0..trie.nodes.len())
            .map(|_| std::sync::atomic::AtomicBool::new(false))
            .collect();
        Ok(trie.compile())
    }

    fn empty(insensitive: bool) -> Self {
        Self {
            nodes: vec![State::default()],
            max_bytes: 0,
            insensitive,
            required: Vec::new(),
            visited: Vec::new(),
        }
    }

    pub(super) fn new<'a>(terms: impl Iterator<Item = &'a String>, insensitive: bool) -> Self {
        let mut trie = Self::empty(insensitive);
        for term in terms {
            trie.insert(term);
        }
        trie.compile()
    }

    fn insert(&mut self, term: &str) -> usize {
        let term: String = nfc(&plain_text(term))
            .chars()
            .map(|ch| fold(ch, self.insensitive))
            .collect();
        let mut node = 0;
        for byte in term.bytes().rev() {
            let search = self
                .nodes
                .get(node)
                .map(|n| n.edges.binary_search_by_key(&byte, |&(b, _)| b));
            node = match search {
                Some(Ok(i)) => self
                    .nodes
                    .get(node)
                    .and_then(|n| n.edges.get(i))
                    .map_or(0, |e| e.1),
                Some(Err(i)) => {
                    let next = self.nodes.len();
                    self.nodes.push(State::default());
                    if let Some(st) = self.nodes.get_mut(node) {
                        st.edges.insert_at(i, (byte, next));
                    }
                    next
                }
                None => 0,
            };
        }
        self.max_bytes = self.max_bytes.max(term.len());
        if let Some(st) = self.nodes.get_mut(node) {
            st.longest = term.len();
        }
        node
    }

    fn matched(&self, mut state: usize) -> usize {
        let longest = self.nodes.get(state).map_or(0, |node| node.longest);
        if longest > 0 {
            while let Some(seen) = self.visited.get(state) {
                if seen.swap(true, std::sync::atomic::Ordering::Relaxed) || state == 0 {
                    break;
                }
                state = self.nodes[state].failure;
            }
        }
        longest
    }

    pub(super) fn unmatched(&self) -> Vec<usize> {
        let matched = |at: usize| {
            self.visited
                .get(at)
                .is_some_and(|seen| seen.load(std::sync::atomic::Ordering::Relaxed))
        };
        self.required
            .iter()
            .enumerate()
            .filter_map(|(index, &(a, b))| (!matched(a) && !matched(b)).then_some(index))
            .collect()
    }

    fn compile(mut self) -> Self {
        let mut queue = self
            .nodes
            .first()
            .map(|n| n.edges.iter().map(|&(_, id)| id).collect::<VecDeque<_>>())
            .unwrap_or_default();
        while let Some(node) = queue.pop_front() {
            let (failure, edge_count) = self
                .nodes
                .get(node)
                .map_or((0, 0), |n| (n.failure, n.edges.len()));
            for index in 0..edge_count {
                let Some(&(ch, next)) = self.nodes.get(node).and_then(|n| n.edges.get(index))
                else {
                    continue;
                };
                let fail = self.advance(failure, ch);
                let fail_longest = self.nodes.get(fail).map_or(0, |n| n.longest);
                if let Some(st) = self.nodes.get_mut(next) {
                    st.failure = fail;
                    st.longest = st.longest.max(fail_longest);
                }
                queue.push_back(next);
            }
        }
        self
    }

    fn edge(&self, node: usize, ch: u8) -> Option<usize> {
        let edges = &self.nodes.get(node)?.edges;
        let i = edges.binary_search_by_key(&ch, |&(ch, _)| ch).ok()?;
        edges.get(i).map(|e| e.1)
    }

    fn advance(&self, mut node: usize, ch: u8) -> usize {
        loop {
            if let Some(next) = self.edge(node, ch) {
                return next;
            }
            if node == 0 {
                return 0;
            }
            node = self.nodes.get(node).map_or(0, |n| n.failure);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.nodes.len() == 1
    }

    pub(super) fn matches(&self, text: &str, longest: &mut Vec<usize>) {
        if self.is_empty() {
            return;
        }
        if let Some((normalized, spans)) = nfc_with_spans(text) {
            let mut nfc_longest = Vec::new();
            self.matches_normalized(&normalized, &mut nfc_longest);
            for (nfc_start, &slot) in nfc_longest.iter().enumerate() {
                let nfc_end = slot >> 1;
                if nfc_end > nfc_start {
                    let orig_start = spans.source_start(nfc_start);
                    let orig_end = spans.source_end(nfc_end);
                    record(longest, text.len(), orig_start, orig_end, false);
                }
            }
            return;
        }
        self.matches_normalized(text, longest);
    }

    fn matches_normalized(&self, text: &str, longest: &mut Vec<usize>) {
        let mut state = 0;
        if !self.insensitive && text.is_ascii() {
            for (start, byte) in text.bytes().enumerate().rev() {
                state = self.advance(state, byte);
                let len = self.matched(state);
                record(longest, text.len(), start, start + len, false);
            }
            return;
        }
        let mut ends = VecDeque::new();
        for (start, ch) in text.char_indices().rev() {
            let mut buffer = [0; 4];
            let folded = fold(ch, self.insensitive).encode_utf8(&mut buffer);
            for byte in folded.bytes().rev() {
                state = self.advance(state, byte);
                if ends.len() == self.max_bytes {
                    ends.pop_front();
                }
                ends.push_back(start + ch.len_utf8());
            }
            let len = self.matched(state);
            if len != 0
                && let Some(&end) = ends.get(ends.len().wrapping_sub(len))
            {
                record(longest, text.len(), start, end, false);
            }
        }
    }
}

fn fold(ch: char, insensitive: bool) -> char {
    let ch = straight_quote(ch);
    if !insensitive {
        return ch;
    }
    let mut lower = ch.to_lowercase();
    let first = lower.next().unwrap_or(ch);
    if lower.next().is_none() { first } else { ch }
}

pub(super) enum Atom {
    Star,
    Any,
    Digit,
    Word,
    Literal(char),
    Class(Vec<(char, char)>),
}

pub(super) fn pattern(pattern: &str) -> Result<Vec<Atom>> {
    let invalid = || Error::Option("Invalid redaction pattern.".into_text());
    let mut chars = pattern.chars().peekable();
    let mut atoms = Vec::new();
    while let Some(ch) = chars.next() {
        atoms.push(match ch {
            '*' => Atom::Star,
            '?' => Atom::Any,
            '\\' => match chars.next().ok_or_else(invalid)? {
                'd' => Atom::Digit,
                'w' => Atom::Word,
                ch => Atom::Literal(ch),
            },
            '[' => {
                let mut ranges = Vec::new();
                while chars.peek().is_some_and(|&ch| ch != ']') {
                    let start = chars.next().ok_or_else(invalid)?;
                    let mut end = start;
                    if chars.peek() == Some(&'-') {
                        chars.next();
                        end = chars
                            .next()
                            .filter(|&ch| ch != ']' && ch >= start)
                            .ok_or_else(invalid)?;
                    }
                    ranges.push((start, end));
                }
                if chars.next() != Some(']') || ranges.is_empty() {
                    return Err(invalid());
                }
                Atom::Class(ranges)
            }
            ch => match plain(ch) {
                Some(ch) => Atom::Literal(straight_quote(ch)),
                None => continue,
            },
        });
    }
    if atoms.is_empty() {
        return Err(invalid());
    }
    Ok(atoms)
}

pub(super) fn glob_matches(atoms: &[Atom], text: &str, longest: &mut Vec<usize>) {
    // Each entry is the farthest end for the suffix of the pattern at that
    // position. Visit right to left so a star can also use the next entry.
    let mut ends = (0..=text.len()).map(|i| i + 1).collect::<Vec<_>>();
    for atom in atoms.iter().rev() {
        let Some(last_slot) = ends.last_mut() else {
            continue;
        };
        let mut after = *last_slot;
        if !matches!(atom, Atom::Star) {
            *last_slot = 0;
        }
        let mut current = *last_slot;
        for (start, ch) in text.char_indices().rev() {
            let Some(slot) = ends.get_mut(start) else {
                continue;
            };
            let skip = *slot;
            let matches = match atom {
                Atom::Star => {
                    current = current.max(skip);
                    *slot = current;
                    continue;
                }
                Atom::Any => true,
                Atom::Digit => ch.is_ascii_digit(),
                Atom::Word => ch.is_ascii_alphanumeric() || ch == '_',
                Atom::Literal(want) => straight_quote(ch) == *want,
                Atom::Class(ranges) => ranges.iter().any(|&(low, high)| (low..=high).contains(&ch)),
            };
            *slot = if matches { after } else { 0 };
            after = skip;
        }
    }
    for (start, _) in text.char_indices() {
        record(
            longest,
            text.len(),
            start,
            ends.get(start).copied().unwrap_or(0).saturating_sub(1),
            true,
        );
    }
}
