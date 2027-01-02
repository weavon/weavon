//! Unicode Normalization Form C (NFC), with the tables of Unicode 18.0.0.
//!
//! A measurement with the oracle chose 18.0 for NFC; the identifier classes use
//! 15.1 (`I-SHARED-04`).
//!
//! The CommonMark reader of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> normalizes its input to NFC before it
//! parses. The algorithm is the one of Unicode Standard Annex #15: full
//! canonical decomposition, canonical ordering of each run of combining
//! marks, then canonical composition. Hangul syllables use the arithmetic
//! rule of the Unicode Standard (section 3.12).

use weavon_ast::SortColdFn as _;
use weavon_ast::sort::SortCold;

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::OnceLock;

use super::packed::{Reader, in_runs};

/// Runs of the characters from U+0300 to U+FFFF that can change in NFC: with a
/// decomposition, a combining class, or a place as the second character of a
/// composition. [`in_runs`] reads them. `tools/shared_nfc.py` writes the files.
static UNSAFE: &[[u8; 3]] = include_bytes!("nfc_plane_0.bin").as_chunks().0;

/// The same runs for plane 1.
static PLANE_1_UNSAFE: &[[u8; 3]] = include_bytes!("nfc_plane_1.bin").as_chunks().0;

const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const N_COUNT: u32 = V_COUNT * T_COUNT;
const S_COUNT: u32 = L_COUNT * N_COUNT;

/// The cold NFC tables. `build.rs` packs them and compresses them with LZMA;
/// [`tables`] inflates them on the first text that is not in NFC.
#[derive(Default)]
struct Tables {
    /// Ranges of code points with a canonical combining class that is not zero.
    combining: Vec<(u32, u32, u8)>,
    /// Each character with a full canonical decomposition, except Hangul
    /// syllables, and the range of its decomposition in `parts`.
    decompositions: Vec<(char, u32, u32)>,
    /// The characters of all decompositions.
    parts: Vec<char>,
    /// The canonical compositions of two characters, without the full composition exclusions.
    compositions: Vec<(char, char, char)>,
}

impl Tables {
    /// Reads the columnar blob of `build.rs`.
    fn parse(raw: &[u8]) -> Option<Self> {
        let mut reader = Reader(raw);
        let n_comb = reader.count()?;
        let n_dec = reader.count()?;
        let mut c_gaps = Vec::with_capacity(n_comb);
        for _ in 0..n_comb {
            c_gaps.push(reader.varint()?);
        }
        let mut c_lens = Vec::with_capacity(n_comb);
        for _ in 0..n_comb {
            c_lens.push(reader.varint()?);
        }
        let c_cls = reader.bytes(n_comb)?;

        let mut tables = Self::default();
        tables.combining.reserve(n_comb);
        let mut prev = 0u32;
        for i in 0..n_comb {
            let low = prev.checked_add(c_gaps[i])?;
            let high = low.checked_add(c_lens[i])?;
            tables.combining.push((low, high, c_cls[i]));
            prev = high;
        }

        let mut d_gaps = Vec::with_capacity(n_dec);
        for _ in 0..n_dec {
            d_gaps.push(reader.varint()?);
        }
        let d_flags = reader.bytes(n_dec)?;
        let mut d_p0 = Vec::with_capacity(n_dec);
        for _ in 0..n_dec {
            d_p0.push(reader.char()?);
        }

        tables.decompositions.reserve(n_dec);
        let mut prev = 0u32;
        for i in 0..n_dec {
            prev = prev.checked_add(d_gaps[i])?;
            let c = char::from_u32(prev)?;
            let len = d_flags[i];
            let count = usize::from(len & 0x7F);
            if count == 0 {
                return None;
            }
            let start = tables.parts.len();
            tables.parts.push(d_p0[i]);
            for _ in 1..count {
                tables.parts.push(reader.char()?);
            }
            if len >= 0x80 {
                let (&second, before) = tables.parts.get(start..)?.split_last()?;
                let first = match before {
                    [first] => *first,
                    _ => reader.char()?,
                };
                tables.compositions.push((first, second, c));
            }
            let end = u32::try_from(tables.parts.len()).ok()?;
            let start = u32::try_from(start).ok()?;
            tables.decompositions.push((c, start, end));
        }
        tables.compositions.sort_cold();
        reader.0.is_empty().then_some(tables)
    }

    /// Returns the full canonical decomposition of `c`, if the table has one.
    fn decomposition(&self, c: char) -> Option<&[char]> {
        let index = self
            .decompositions
            .binary_search_by_key(&c, |&(from, _, _)| from)
            .ok()?;
        let &(_, start, end) = self.decompositions.get(index)?;
        self.parts
            .get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)
    }
}

/// Returns the cold NFC tables. The first call inflates them.
fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        crate::lzma_decompress_prefix(
            include_bytes!(concat!(env!("OUT_DIR"), "/nfc.lzma")),
            usize::MAX,
        )
        .and_then(|raw| Tables::parse(&raw))
        .unwrap_or_default()
    })
}

fn in_ranges<T>(ranges: &[(u32, u32, T)], code: u32) -> Option<&T> {
    let index = ranges
        .binary_search_by(|(low, high, _)| {
            if *high < code {
                Ordering::Less
            } else if *low > code {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .ok()?;
    ranges.get(index).map(|(_, _, value)| value)
}

fn class_in(tables: &Tables, c: char) -> u8 {
    in_ranges(&tables.combining, u32::from(c))
        .copied()
        .unwrap_or(0)
}

fn is_unsafe(c: char) -> bool {
    match c {
        ..'\u{300}' => false,
        ..'\u{10000}' => in_runs(UNSAFE, c),
        ..'\u{20000}' => in_runs(PLANE_1_UNSAFE, c),
        _ => matches!(c, '\u{2F800}'..='\u{2FA1D}'),
    }
}

/// Returns `true` when NFC does not change the text.
///
/// The check is fast: it looks only for characters that can change, and
/// text with none of them is in NFC. A text with such a character can still
/// be in NFC; then the function returns `false`.
///
/// ```
/// use weavon_core::shared::is_nfc_quick;
///
/// assert!(is_nfc_quick("caf\u{E9}"));
/// assert!(!is_nfc_quick("cafe\u{301}"));
/// ```
pub fn is_nfc_quick(text: &str) -> bool {
    !text.chars().any(is_unsafe)
}

/// Returns the text in Unicode Normalization Form C.
///
/// The function borrows the text when [`is_nfc_quick`] holds. Time is linear in
/// the length of the text, except the sort of each run of combining marks
/// (n log n in the length of the run).
///
/// ```
/// use weavon_core::shared::nfc;
///
/// assert_eq!(nfc("e\u{301}"), "\u{E9}");
/// assert_eq!(nfc("\u{212B}"), "\u{C5}");
/// assert_eq!(nfc("\u{1100}\u{1161}\u{11A8}"), "\u{AC01}");
/// assert_eq!(nfc("a\u{323}\u{302}"), "\u{1EAD}");
/// ```
pub fn nfc(text: &str) -> Cow<'_, str> {
    if is_nfc_quick(text) {
        return Cow::Borrowed(text);
    }
    let tables = tables();
    let mut decomposed: Vec<(char, u8)> = Vec::with_capacity(text.len());
    for c in text.chars() {
        decompose(tables, c, &mut decomposed);
    }
    order(&mut decomposed);
    Cow::Owned(compose(tables, &decomposed).into_iter().collect())
}

/// Returns the full canonical decomposition of a character, or `None` for a
/// Hangul syllable and for a character that does not decompose.
///
/// ```
/// use weavon_core::shared::canonical_decomposition;
///
/// let parts: &[char] = &['a', '\u{323}', '\u{302}'];
/// assert_eq!(canonical_decomposition('\u{1EAD}'), Some(parts));
/// assert_eq!(canonical_decomposition('a'), None);
/// ```
pub fn canonical_decomposition(c: char) -> Option<&'static [char]> {
    tables().decomposition(c)
}

/// Returns the canonical combining class of a character.
///
/// ```
/// use weavon_core::shared::combining_class;
///
/// assert_eq!(combining_class('\u{301}'), 230);
/// assert_eq!(combining_class('a'), 0);
/// ```
pub fn combining_class(c: char) -> u8 {
    class_in(tables(), c)
}

/// Composes two characters if they form a primary canonical pair or Hangul syllable.
#[doc(hidden)]
pub fn compose_pair(first: char, second: char) -> Option<char> {
    compose_pair_in(tables(), first, second)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SpanEntry {
    nfc_start: usize,
    nfc_end: usize,
    src_start: usize,
    src_end: usize,
}

/// Sparse byte-offset map from an NFC-normalized string back to its source
/// string, storing entries only for characters in changed normalization runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NfcSpans {
    nfc_len: usize,
    src_len: usize,
    entries: Vec<SpanEntry>,
}

impl NfcSpans {
    /// Maps a character-aligned start byte offset in the normalized string to
    /// the corresponding start byte offset in the source string.
    pub fn source_start(&self, nfc_pos: usize) -> usize {
        if nfc_pos >= self.nfc_len {
            return self.src_len;
        }
        let idx = self.entries.partition_point(|e| e.nfc_end <= nfc_pos);
        if let Some(entry) = self.entries.get(idx)
            && entry.nfc_start <= nfc_pos
        {
            return entry.src_start;
        }
        if let Some(prev) = idx.checked_sub(1).and_then(|i| self.entries.get(i)) {
            prev.src_end + (nfc_pos - prev.nfc_end)
        } else {
            nfc_pos
        }
    }

    /// Maps a character-aligned end byte offset in the normalized string to
    /// the corresponding end byte offset in the source string.
    pub fn source_end(&self, nfc_pos: usize) -> usize {
        if nfc_pos == 0 {
            return 0;
        }
        if nfc_pos > self.nfc_len {
            return self.src_len;
        }
        let idx = self.entries.partition_point(|e| e.nfc_start < nfc_pos);
        let Some(prev) = idx.checked_sub(1).and_then(|i| self.entries.get(i)) else {
            return nfc_pos;
        };
        if nfc_pos <= prev.nfc_end {
            prev.src_end
        } else {
            prev.src_end + (nfc_pos - prev.nfc_end)
        }
    }

    /// Returns the number of sparse span entries stored for changed runs.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }
}

fn find_next_unsafe(text: &str, from: usize) -> Option<(Option<usize>, usize)> {
    let bytes = text.as_bytes();
    let mut i = from;
    let mut prev_safe: Option<usize> = None;
    while i < bytes.len() {
        if bytes[i] < 0x80 {
            prev_safe = Some(i);
            i += 1;
            continue;
        }
        let ch = text.get(i..)?.chars().next()?;
        if is_unsafe(ch) {
            return Some((prev_safe, i));
        }
        prev_safe = Some(i);
        i += ch.len_utf8();
    }
    None
}

/// Normalizes `text` to Unicode Normalization Form C and returns a sparse
/// byte-offset map from the normalized string back to `text`.
///
/// Returns `None` when `text` is already in NFC (including the fast
/// [`is_nfc_quick`] path). Otherwise returns `(normalized, spans)` where
/// `spans` stores entries only for characters in changed normalization runs.
/// For any character-aligned slice `normalized[s..e]` with `s < e`,
/// `text[spans.source_start(s)..spans.source_end(e)]` is the corresponding
/// character-aligned slice in `text`.
pub fn nfc_with_spans(text: &str) -> Option<(String, NfcSpans)> {
    let (first_prev, first_unsafe) = find_next_unsafe(text, 0)?;
    let tables = tables();
    let mut normalized = String::new();
    let mut entries = Vec::new();
    let mut flushed_src = 0usize;
    let mut decomposed: Vec<(char, u8, usize, usize)> = Vec::new();
    let mut win_norm = String::new();

    let mut next_match = Some((first_prev, first_unsafe));
    while let Some((prev_safe, u_start)) = next_match {
        let win_start = prev_safe.unwrap_or(u_start);
        let mut win_end = text.len();
        if let Some(tail) = text.get(u_start..) {
            for (rel, ch) in tail.char_indices() {
                if !is_unsafe(ch) {
                    win_end = u_start + rel;
                    break;
                }
            }
        }
        decomposed.clear();
        if let Some(window) = text.get(win_start..win_end) {
            for (rel, ch) in window.char_indices() {
                let abs = win_start + rel;
                decompose_with_span(tables, ch, abs, abs + ch.len_utf8(), &mut decomposed);
            }
            order_with_spans(&mut decomposed);
            let mut composed = compose_with_spans(tables, &decomposed);
            win_norm.clear();
            for &(ch, _, _) in &composed {
                win_norm.push(ch);
            }
            if win_norm != window {
                for i in 1..composed.len() {
                    let prev_end = composed.get(i - 1).map_or(0, |&(_, _, end)| end);
                    if let Some((_, _, end)) = composed.get_mut(i)
                        && *end < prev_end
                    {
                        *end = prev_end;
                    }
                }
                for i in (1..composed.len()).rev() {
                    let next_start = composed.get(i).map_or(win_end, |&(_, start, _)| start);
                    if let Some((_, start, _)) = composed.get_mut(i - 1)
                        && *start > next_start
                    {
                        *start = next_start;
                    }
                }
                if normalized.is_empty() {
                    normalized.reserve(text.len());
                }
                if let Some(unchanged) = text.get(flushed_src..win_start) {
                    normalized.push_str(unchanged);
                }
                let mut nfc_offset = normalized.len();
                normalized.push_str(&win_norm);
                for (ch, src_start, src_end) in composed {
                    let next_nfc = nfc_offset + ch.len_utf8();
                    entries.push(SpanEntry {
                        nfc_start: nfc_offset,
                        nfc_end: next_nfc,
                        src_start,
                        src_end,
                    });
                    nfc_offset = next_nfc;
                }
                flushed_src = win_end;
            }
        }
        next_match = find_next_unsafe(text, win_end);
    }

    if entries.is_empty() {
        return None;
    }
    if let Some(tail) = text.get(flushed_src..) {
        normalized.push_str(tail);
    }
    let spans = NfcSpans {
        nfc_len: normalized.len(),
        src_len: text.len(),
        entries,
    };
    Some((normalized, spans))
}

fn decompose_char(tables: &Tables, c: char, push: &mut dyn FnMut(char, u8)) {
    let code = u32::from(c);
    if let Some(index) = code.checked_sub(S_BASE).filter(|&index| index < S_COUNT) {
        let jamo = [
            L_BASE + index / N_COUNT,
            V_BASE + (index % N_COUNT) / T_COUNT,
            T_BASE + index % T_COUNT,
        ];
        for code in jamo.into_iter().filter(|&code| code != T_BASE) {
            if let Some(c) = char::from_u32(code) {
                push(c, 0);
            }
        }
        return;
    }
    match tables.decomposition(c) {
        Some(parts) => {
            for &part in parts {
                push(part, class_in(tables, part));
            }
        }
        None => push(c, class_in(tables, c)),
    }
}

fn decompose(tables: &Tables, c: char, out: &mut Vec<(char, u8)>) {
    decompose_char(tables, c, &mut |ch, class| out.push((ch, class)));
}

/// Sorts each run of characters with a combining class that is not zero, by class.
fn order(chars: &mut [(char, u8)]) {
    for run in chars.split_mut(|&(_, class)| class == 0) {
        run.sort_cold_fn(|a, b| a.1.cmp(&b.1));
    }
}

#[inline(never)]
fn compose_pair_in(tables: &Tables, first: char, second: char) -> Option<char> {
    let (a, b) = (u32::from(first), u32::from(second));
    if let (Some(l), Some(v)) = (a.checked_sub(L_BASE), b.checked_sub(V_BASE))
        && l < L_COUNT
        && v < V_COUNT
    {
        return char::from_u32(S_BASE + (l * V_COUNT + v) * T_COUNT);
    }
    if let (Some(s), Some(t)) = (a.checked_sub(S_BASE), b.checked_sub(T_BASE))
        && s < S_COUNT
        && s % T_COUNT == 0
        && t > 0
        && t < T_COUNT
    {
        return char::from_u32(a + t);
    }
    let index = tables
        .compositions
        .binary_search_by(|&(x, y, _)| (x, y).cmp(&(first, second)))
        .ok()?;
    tables
        .compositions
        .get(index)
        .map(|&(_, _, composite)| composite)
}

fn compose(tables: &Tables, chars: &[(char, u8)]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut starter: Option<usize> = None;
    let mut last_class = 0;
    for &(c, class) in chars {
        if let Some(position) = starter {
            let adjacent = position + 1 == out.len();
            if (adjacent || (last_class != 0 && last_class < class))
                && let Some(first) = out.get(position).copied()
                && let Some(composite) = compose_pair_in(tables, first, c)
            {
                if let Some(slot) = out.get_mut(position) {
                    *slot = composite;
                }
                continue;
            }
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last_class = class;
        out.push(c);
    }
    out
}

fn decompose_with_span(
    tables: &Tables,
    c: char,
    start: usize,
    end: usize,
    out: &mut Vec<(char, u8, usize, usize)>,
) {
    decompose_char(tables, c, &mut |ch, class| {
        out.push((ch, class, start, end))
    });
}

fn order_with_spans(chars: &mut [(char, u8, usize, usize)]) {
    for run in chars.split_mut(|&(_, class, _, _)| class == 0) {
        run.sort_cold_fn(|a, b| a.1.cmp(&b.1));
    }
}

fn compose_with_spans(
    tables: &Tables,
    chars: &[(char, u8, usize, usize)],
) -> Vec<(char, usize, usize)> {
    let mut out: Vec<(char, usize, usize)> = Vec::with_capacity(chars.len());
    let mut starter: Option<usize> = None;
    let mut last_class = 0;
    for &(c, class, start, end) in chars {
        if let Some(position) = starter {
            let adjacent = position + 1 == out.len();
            if (adjacent || (last_class != 0 && last_class < class))
                && let Some(&(first, first_start, first_end)) = out.get(position)
                && let Some(composite) = compose_pair_in(tables, first, c)
            {
                if let Some(slot) = out.get_mut(position) {
                    *slot = (composite, first_start.min(start), first_end.max(end));
                }
                continue;
            }
        }
        if class == 0 {
            starter = Some(out.len());
        }
        last_class = class;
        out.push((c, start, end));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted_for_binary_search() {
        let tables = tables();
        assert_eq!(tables.combining.len(), 422);
        assert!(tables.combining.iter().all(|&(low, high, _)| low <= high));
        assert!(
            tables
                .combining
                .windows(2)
                .all(|pair| pair[0].1 < pair[1].0)
        );
        assert!(
            tables
                .decompositions
                .windows(2)
                .all(|pair| pair[0].0 < pair[1].0)
        );
        assert_eq!(tables.compositions.len(), 961);
        assert!(
            tables
                .compositions
                .windows(2)
                .all(|pair| (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1))
        );
    }

    #[test]
    fn the_quick_check_finds_each_character_that_can_change() {
        let tables = tables();
        let seconds: std::collections::HashSet<char> = tables
            .compositions
            .iter()
            .map(|&(_, second, _)| second)
            .collect();
        for c in '\u{300}'..=char::MAX {
            let can_change = class_in(tables, c) != 0
                || tables.decomposition(c).is_some()
                || seconds.contains(&c)
                || matches!(c, '\u{1161}'..='\u{1175}' | '\u{11A8}'..='\u{11C2}');
            assert_eq!(is_unsafe(c), can_change, "{c:?}");
        }
        assert!(!('\0'..'\u{300}').any(is_unsafe));
    }

    // The fingerprint of the `[(char, &str)]` table before it was packed.
    #[test]
    fn each_decomposition_is_the_one_of_the_unpacked_table() {
        let tables = tables();
        let rows: Vec<(String, String)> = tables
            .decompositions
            .iter()
            .map(|&(c, _, _)| {
                let parts = tables.decomposition(c).unwrap_or_default();
                (c.to_string(), parts.iter().collect())
            })
            .collect();
        let fields = rows
            .iter()
            .flat_map(|(c, parts)| [c.as_str(), parts.as_str()]);
        assert_eq!(
            super::super::packed::fingerprint(fields),
            0xC5AF_D30C_2077_9C2A
        );
        assert_eq!(tables.decompositions.len(), 2081);
        for (c, parts) in &rows {
            let Some(c) = c.chars().next() else {
                continue;
            };
            let mut out = Vec::new();
            decompose(tables, c, &mut out);
            let text: String = out.iter().map(|&(part, _)| part).collect();
            assert_eq!(&text, parts, "{c:?}");
        }
        let mut out = Vec::new();
        decompose(tables, 'a', &mut out);
        assert_eq!(out, [('a', 0)]);
    }

    // The fingerprint of the `COMPOSITIONS` table of `data/nfc_tables.rs`.
    #[test]
    fn each_composition_is_the_one_of_the_unpacked_table() {
        let rows: Vec<[String; 3]> = tables()
            .compositions
            .iter()
            .map(|&(first, second, composite)| [first, second, composite].map(String::from))
            .collect();
        let fields = rows.iter().flatten().map(String::as_str);
        assert_eq!(
            super::super::packed::fingerprint(fields),
            0xAD01_3B76_5304_A83D
        );
    }

    // A blob with a cut or a trailing byte gives no tables.
    #[test]
    fn a_damaged_blob_gives_no_tables() {
        let raw = crate::lzma_decompress_prefix(
            include_bytes!(concat!(env!("OUT_DIR"), "/nfc.lzma")),
            usize::MAX,
        )
        .unwrap_or_default();
        assert!(Tables::parse(&raw).is_some());
        assert!(Tables::parse(raw.get(..raw.len() / 2).unwrap_or_default()).is_none());
        let mut longer = raw.clone();
        longer.push(0);
        assert!(Tables::parse(&longer).is_none());
        assert!(Tables::parse(&[]).is_none());
    }

    #[test]
    fn a_long_run_of_marks_ends_fast() {
        let text = format!("a{}", "\u{301}\u{323}".repeat(50_000));
        let out = nfc(&text);
        assert!(out.starts_with('\u{1EA1}'));
        assert_eq!(out.chars().count(), 100_000);
    }

    // `e\u{301}` makes each text take the full path.
    #[test]
    fn code_points_next_to_the_hangul_ranges_stay() {
        for text in [
            "\u{D7A4}e\u{301}",
            "\u{D7A4}\u{11A8}e\u{301}",
            "\u{1113}\u{1161}e\u{301}",
            "\u{1100}\u{1176}e\u{301}",
            "\u{AC00}\u{11C3}e\u{301}",
            "\u{AC00}\u{11A7}e\u{301}",
        ] {
            let expected = text.replace("e\u{301}", "\u{E9}");
            assert_eq!(nfc(text), expected.as_str(), "{text:?}");
        }
        assert_eq!(nfc("\u{1112}\u{1175}\u{11C2}e\u{301}"), "\u{D7A3}\u{E9}");
        assert_eq!(nfc("\u{AC00}\u{11A8}e\u{301}"), "\u{AC01}\u{E9}");
    }

    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->, `-f commonmark`: marks of Unicode 17.0 and 18.0.
    #[test]
    fn marks_of_unicode_18_are_ordered() {
        assert_eq!(nfc("e\u{5C8}\u{301}"), "\u{E9}\u{5C8}");
        assert_eq!(nfc("a\u{1AD3}\u{316}"), "a\u{316}\u{1AD3}");
        assert_eq!(nfc("\u{1ACF}\u{323}"), "\u{323}\u{1ACF}");
        assert_eq!(nfc("e\u{1ACF}\u{323}"), "\u{1EB9}\u{1ACF}");
        assert!(!is_nfc_quick("\u{1ACF}\u{1ADD}"));
    }

    #[test]
    fn normalized_text_is_borrowed() {
        assert!(matches!(nfc("plain \u{E9}t\u{E9}"), Cow::Borrowed(_)));
    }

    #[test]
    fn nfc_with_spans_maps_hangul_and_vietnamese_nfd() {
        assert!(nfc_with_spans("plain \u{E9}t\u{E9}").is_none());

        let nfd_ko = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8} \u{1107}\u{1175}\u{1106}\u{1175}\u{11AF}\u{1111}\u{1173}\u{1105}\u{1169}\u{110C}\u{1166}\u{11A8}\u{1110}\u{1173}\u{110B}\u{1175}\u{11B8}\u{1102}\u{1175}\u{1103}\u{1161}";
        let Some((norm, spans)) = nfc_with_spans(nfd_ko) else {
            unreachable!("NFD Korean must normalize");
        };
        assert_eq!(norm, "한국 비밀프로젝트입니다");
        let Some(pos) = norm.find("비밀프로젝트") else {
            unreachable!("normalized term present");
        };
        let end = pos + "비밀프로젝트".len();
        assert_eq!(
            &nfd_ko[spans.source_start(pos)..spans.source_end(end)],
            "\u{1107}\u{1175}\u{1106}\u{1175}\u{11AF}\u{1111}\u{1173}\u{1105}\u{1169}\u{110C}\u{1166}\u{11A8}\u{1110}\u{1173}"
        );

        let nfd_vi = "Ta\u{0300}i lie\u{0323}\u{0302}u ma\u{0302}\u{0323}t quan tro\u{0323}ng";
        let Some((norm_vi, spans_vi)) = nfc_with_spans(nfd_vi) else {
            unreachable!("NFD Vietnamese must normalize");
        };
        assert_eq!(norm_vi, "Tài liệu mật quan trọng");
        let Some(pos_vi) = norm_vi.find("mật") else {
            unreachable!("normalized Vietnamese term present");
        };
        let end_vi = pos_vi + "mật".len();
        assert_eq!(
            &nfd_vi[spans_vi.source_start(pos_vi)..spans_vi.source_end(end_vi)],
            "ma\u{0302}\u{0323}t"
        );
    }

    #[test]
    fn nfc_with_spans_is_sparse_on_large_ascii_input() {
        let half = 1_000_000usize;
        let mut src = String::with_capacity(half * 2 + 16);
        src.extend(std::iter::repeat_n('a', half));
        src.push_str("cafe\u{0301} ");
        src.extend(std::iter::repeat_n('b', half));

        let Some((norm, spans)) = nfc_with_spans(&src) else {
            unreachable!("input with decomposed accent must normalize");
        };
        assert_eq!(spans.entry_count(), 1);
        assert_eq!(norm.len(), src.len() - 1);

        let Some(pos) = norm.find("caf\u{00E9}") else {
            unreachable!("composed word must be present");
        };
        let end = pos + "caf\u{00E9}".len();
        assert_eq!(
            &src[spans.source_start(pos)..spans.source_end(end)],
            "cafe\u{0301}"
        );
        // Leading and trailing ASCII spans map accurately around the changed run.
        assert_eq!(spans.source_start(0), 0);
        assert_eq!(spans.source_end(10), 10);
        assert_eq!(
            &src[spans.source_start(end + 1)..spans.source_end(end + 6)],
            "bbbbb"
        );
        assert_eq!(spans.source_start(norm.len()), src.len());
        assert_eq!(spans.source_end(norm.len()), src.len());
    }
}
