use super::*;
use crate::labels::Labels;
use weavon_ast::slicing::CellExt as _;

/// Shared lookup tables with a dirty flag so untouched parses reset in O(1).
#[derive(Default)]
pub struct TablesCell(pub(super) RefCell<Tables>);

impl TablesCell {
    #[inline(always)]
    pub fn borrow(&self) -> std::cell::Ref<'_, Tables> {
        self.0.read_ref()
    }

    #[inline(always)]
    pub fn borrow_mut(&self) -> std::cell::RefMut<'_, Tables> {
        let mut t = self.0.write_ref();
        t.dirty = true;
        t
    }

    #[inline(always)]
    pub(crate) fn reset(&self) {
        let mut t = self.0.write_ref();
        if t.dirty {
            t.reset();
        }
    }
}

/// The memo of one parse, and the lookup tables that it shares with the
/// sub-parses of windows of its buffer.
#[derive(Default)]
pub struct Index {
    pub tables: Rc<TablesCell>,
    /// The memo of failed attempts, with the largest depth of a failure.
    /// A failure holds at each depth that is not larger. If the depth limit
    /// did not stop a parse inside the attempt, a smaller depth gives the
    /// same parse. If it did, the input is deeper than the limit, and the
    /// result stays limited in this way so that the time stays linear.
    pub(super) memo: MemoMap,
}

/// Fixed-slot count for `Tables::finds_fast`.
const FAST_FIND_SLOTS: usize = 28;

#[inline]
fn find_slot(kind: Find) -> Option<usize> {
    Some(match kind {
        Find::Char('@') => 0,
        Find::Char('^') => 1,
        Find::Char('}') => 2,
        Find::Char('>') => 3,
        Find::Char('<') => 4,
        Find::Char('"') => 5,
        Find::Char('\'') => 6,
        Find::Char(']') => 7,
        Find::Char('[') => 8,
        Find::Char('\n') => 9,
        Find::Unescaped('"') => 10,
        Find::Unescaped('\'') => 11,
        Find::Unescaped('~') => 12,
        Find::Unescaped('^') => 13,
        Find::Unescaped('[') => 14,
        Find::QuoteCloser => 15,
        Find::MathBoundary => 16,
        Find::MathBrace => 17,
        Find::ScriptSpace => 18,
        Find::DoubleDollar => 19,
        Find::BlankLine => 20,
        Find::DoubleTilde => 21,
        Find::DoubleEquals => 22,
        Find::Space => 23,
        Find::Ender('*', 1) => 24,
        Find::Ender('*', 2) => 25,
        Find::Ender('_', 1) => 26,
        Find::Ender('_', 2) => 27,
        _ => return None,
    })
}

/// The text is searched in blocks of this many bytes.
const BLOCK: usize = 64;

/// The results of the searches for one pattern in the text. A search reads
/// the rest of the block where it starts. It reads a later block only when
/// the first match from that block is not known. Thus the time stays linear
/// for searches in any order.
#[derive(Default)]
pub(super) struct Searches {
    /// The start and the result of the last search.
    last: Option<(usize, Option<usize>)>,
    /// The first match at or after the start of each block, when it is known.
    blocks: Vec<Option<Option<usize>>>,
}

impl Searches {
    fn clear(&mut self) {
        self.last = None;
        self.blocks.clear();
    }

    /// Returns the result of the last search when it is the result for `from`
    /// too.
    pub(super) fn last(&self, from: usize) -> Option<Option<usize>> {
        self.last
            .filter(|&(start, result)| from >= start && result.is_none_or(|at| at >= from))
            .map(|(_, result)| result)
    }

    /// Returns the first match at or after `from` in a text of `len` bytes.
    /// `scan` gives the first match between two positions. `boundary` moves a
    /// position to the next start of a character.
    pub(super) fn find(
        &mut self,
        from: usize,
        len: usize,
        boundary: &dyn Fn(usize) -> usize,
        scan: &mut dyn FnMut(usize, usize) -> Option<usize>,
    ) -> Option<usize> {
        let first = from / BLOCK + 1;
        let mut block = first;
        let mut at = from;
        let result = loop {
            let end = boundary(block * BLOCK).min(len);
            let found = scan(at, end);
            if found.is_some() || end == len {
                break found;
            }
            if let Some(&Some(known)) = self.blocks.get(block) {
                break known;
            }
            at = end;
            block += 1;
        };
        if block > first {
            self.blocks.resize(self.blocks.len().max(block), None);
            if let Some(read) = self.blocks.get_mut(first..block) {
                read.fill(Some(result));
            }
        }
        self.last = Some((from, result));
        result
    }
}

/// Lazily built lookup tables over the whole buffer, so that a failed opener
/// does not scan the rest of the text again. A sub-parse window starts after
/// a `[` or a `>` and ends before the matching `]` or `<`, so a match that
/// the tables give inside the window is a match of the window text too; a
/// match past the end of the window is no match.
#[derive(Default)]
pub struct Tables {
    /// True once any field has been populated since the last reset.
    dirty: bool,
    /// For each `[`, the byte index of its `]`, or `u32::MAX`.
    pub brackets: Vec<u32>,
    pub brackets_ready: bool,
    /// Start byte offsets of maximal backtick runs of lengths 1..=4.
    pub(super) code_runs_small: [Vec<usize>; 4],
    /// Start byte offsets of maximal backtick runs of length > 4.
    pub(super) code_runs_large: FastHashMap<usize, Vec<usize>>,
    pub(super) code_runs_ready: bool,
    /// Bitmask of valid slots in `finds_fast` (cleared in O(1) on reset).
    pub(super) finds_valid: u32,
    /// Fixed-slot cache for all hot `Find` variants (zero hashing).
    pub(super) finds_fast: [Searches; FAST_FIND_SLOTS],
    /// Fallback map for rare `Find` variants (e.g. `Ender(_, 3)`).
    pub(super) finds_extra: FastHashMap<Find, Searches>,
    /// The same for literal patterns.
    pub(super) patterns: Labels<Searches>,
    /// The start and the result of the last search for each CriticMarkup
    /// closer. The search skips escaped characters and code spans.
    pub critic_closers: FastHashMap<&'static str, (usize, Option<usize>)>,
    /// The next closing dollar after the end of each TeX comment or braced group.
    pub(super) math_comments: FastHashMap<usize, Option<MathEnd>>,
    /// The closing brace of each TeX group, if present.
    pub(super) math_braces: FastHashMap<usize, Option<usize>>,
    /// For each byte offset `p`, the next unescaped `$`, `%`, or `{` at or after `p`
    /// (`u32::MAX` when none), built lazily in O(N) on the first `{` or `%` for O(1) lookup.
    pub(super) next_math_boundary: Vec<u32>,
    pub(super) math_boundaries_ready: bool,
    /// The positions of each `\end{name}`, by name.
    pub env_ends: Option<FastHashMap<Text, Vec<EnvEnd>>>,
    /// The TeX environments of the text, for the environments whose content
    /// `checks_nesting` checks.
    pub environments: Option<Box<dyn std::any::Any>>,
    /// The citation groups that failed. Each value is 0.
    pub(super) cite_misses: MemoMap,
    /// For each `(`, the byte index of its `)`, or `u32::MAX`.
    pub(super) parens: Vec<u32>,
    pub(super) parens_ready: bool,
    /// Reusable stack for bracket and parenthesis matching.
    pub pair_stack: Vec<usize>,
    /// For each `<span>` tag, the byte start of its closing tag.
    pub spans: Option<FastHashMap<usize, usize>>,
}

/// Maximum number of distinct backtick run-length buckets retained across
/// paragraph resets. Dropping larger tables keeps subsequent short paragraphs
/// O(1) after a high-cardinality backtick paragraph.
pub(super) const MAX_RETAINED_CODE_RUN_LENGTHS: usize = 64;

impl Tables {
    pub(super) fn searches(&mut self, kind: Find) -> &mut Searches {
        let Some(slot) = find_slot(kind) else {
            return self.finds_extra.entry(kind).or_default();
        };
        if self.finds_valid & (1 << slot) == 0 {
            self.finds_valid |= 1 << slot;
            self.finds_fast[slot].clear();
        }
        &mut self.finds_fast[slot]
    }

    /// Empties the tables for a new buffer. `code_runs_large` loses its
    /// capacity when it grew past the retained-key cap.
    pub(super) fn reset(&mut self) {
        self.dirty = false;
        self.brackets_ready = false;
        self.code_runs_ready = false;
        for runs in &mut self.code_runs_small {
            runs.clear();
        }
        if self.code_runs_large.len() > MAX_RETAINED_CODE_RUN_LENGTHS {
            self.code_runs_large = FastHashMap::default();
        } else if !self.code_runs_large.is_empty() {
            for runs in self.code_runs_large.values_mut() {
                crate::step(1);
                runs.clear();
            }
        }
        self.finds_valid = 0;
        if !self.finds_extra.is_empty() {
            self.finds_extra.clear();
        }
        if !self.patterns.is_empty() {
            self.patterns.clear();
        }
        if !self.critic_closers.is_empty() {
            self.critic_closers.clear();
        }
        if !self.math_comments.is_empty() {
            self.math_comments.clear();
        }
        if !self.math_braces.is_empty() {
            self.math_braces.clear();
        }
        self.math_boundaries_ready = false;
        if !self.cite_misses.is_empty() {
            self.cite_misses.clear();
        }
        self.env_ends = None;
        self.environments = None;
        self.parens_ready = false;
        self.spans = None;
    }
}

/// Builds the extension-specialized byte classification table for
/// `Parser::try_parse_plain_inlines`:
/// 0 = ordinary ASCII word byte,
/// 1 = `' '`,
/// 2 = `'\t'` or `'\n'`,
/// 3 = bail to full inline parser,
/// 4 = `'-'` (only when `Smart` is enabled),
/// 5 = `'.'` (only when `Smart` is enabled).
pub fn build_plain_table(exts: weavon_core::Extensions) -> [u8; 256] {
    let mut t = [3u8; 256];
    let mut b = 0x21usize;
    while b < 0x7f {
        t[b] = 0;
        b += 1;
    }
    t[b' ' as usize] = 1;
    t[b'\t' as usize] = 2;
    t[b'\n' as usize] = 2;
    for &c in b"*_`\\[]!^~<$&@\"'={" {
        t[usize::from(c)] = 3;
    }
    if exts.contains(Extension::Emoji) || exts.contains(Extension::AutolinkBareUris) {
        t[b':' as usize] = 3;
    }
    if exts.contains(Extension::XTags) {
        t[b'#' as usize] = 3;
    }
    if exts.contains(Extension::Smart) {
        t[b'-' as usize] = 4;
        t[b'.' as usize] = 5;
    }
    t
}

/// Builds the extension-specialized byte classification table for
/// `Inl::seq_into_tracked`:
/// 0 = unconditionally plain ASCII literal byte,
/// 1 = needs 1-2 byte lookahead (`!`, `.` if Smart, `-` if Smart/Citations, `=` if Mark),
/// 2 = delimiter / whitespace / non-ASCII (stop plain run).
pub fn build_seq_table(exts: weavon_core::Extensions) -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut b = 0x80usize;
    while b < 256 {
        t[b] = 2;
        b += 1;
    }
    for &c in b" \t\n\\*_`[]^~<$&@\"'" {
        t[usize::from(c)] = 2;
    }
    t[b'!' as usize] = 1;
    if exts.contains(Extension::Smart) {
        t[b'.' as usize] = 1;
        t[b'-' as usize] = 1;
    } else if exts.contains(Extension::Citations) {
        t[b'-' as usize] = 1;
    }
    if exts.contains(Extension::Emoji) {
        t[b':' as usize] = 2;
    }
    if exts.contains(Extension::Mark) {
        t[b'=' as usize] = 1;
    }
    if exts.contains(Extension::XTags) {
        t[b'#' as usize] = 2;
    }
    if exts.contains(Extension::XCriticmarkup) {
        t[b'{' as usize] = 2;
    }
    t
}

const RUN: u8 = 1;
const SEQUENCE: u8 = 2;

const fn stop_bytes() -> [u8; 256] {
    let mut flags = [0; 256];
    let shared = b" \t\n\\*_`[]!^~<$&@\"'-.=:";
    let mut i = 0;
    while i < shared.len() {
        flags[shared[i] as usize] = RUN | SEQUENCE;
        i += 1;
    }
    flags[b';' as usize] = RUN;
    flags[b'#' as usize] = SEQUENCE;
    flags[b'{' as usize] = SEQUENCE;
    i = 128;
    while i < flags.len() {
        flags[i] = SEQUENCE;
        i += 1;
    }
    flags
}

const STOP: [u8; 256] = stop_bytes();

pub(super) const fn stops_run(byte: u8, critic: bool) -> bool {
    STOP[byte as usize] & RUN != 0 || (critic && byte == b'{')
}

pub(super) const fn stops_sequence(byte: u8) -> bool {
    STOP[byte as usize] & SEQUENCE != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_and_sequence_boundaries_cover_every_byte() {
        for b in 0..=u8::MAX {
            let run = b" \t\n\\*_`[]!^~<$&@\"'-.=:;".contains(&b);
            assert_eq!(stops_run(b, false), run, "{b}");
            assert_eq!(stops_run(b, true), run || b == b'{', "{b}");
            let sequence = !b.is_ascii() || b" \t\n\\*_`[]!^~<$&@\"'-.=:{#".contains(&b);
            assert_eq!(stops_sequence(b), sequence, "{b}");
        }
    }

    #[test]
    fn byte_scans_end_on_utf8_boundaries() {
        let text = "aé字🧵{é;字🧵";
        for (start, _) in text.char_indices() {
            let bytes = &text.as_bytes()[start..];
            for stop in [
                stops_sequence as fn(u8) -> bool,
                |b| stops_run(b, true),
                |b| stops_run(b, false),
            ] {
                let end = bytes.iter().copied().position(stop).unwrap_or(bytes.len());
                assert!(text.is_char_boundary(start + end));
            }
        }
    }

    #[test]
    fn searches_in_any_order_give_the_first_match_and_read_the_text_once() {
        const LEN: usize = 4_000;
        let mut state = 20_261_222_u64;
        let mut random = |below: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % below
        };
        for matches in [0, 1, 3, 40, 1_000] {
            let mut hits = [false; LEN];
            for _ in 0..matches {
                hits[random(LEN)] = true;
            }
            let first = |from: usize, end: usize| (from..end).find(|&at| hits[at]);
            let mut searches = Searches::default();
            let mut read = 0;
            for _ in 0..LEN {
                let from = random(LEN);
                let result = searches.last(from).unwrap_or_else(|| {
                    searches.find(from, LEN, &|at| at, &mut |at, end| {
                        read += if at == from { 0 } else { end - at };
                        first(at, end)
                    })
                });
                assert_eq!(result, first(from, LEN), "{matches} matches from {from}");
            }
            assert!(read <= LEN, "{matches} matches: {read}");
        }
    }
}
