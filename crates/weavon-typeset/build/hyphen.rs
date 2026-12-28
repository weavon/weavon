use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Read as _};

use flate2::read::ZlibDecoder;

#[path = "../src/hyphen/trie.rs"]
#[allow(dead_code, reason = "the layout uses the part that unpacks a trie")]
pub(crate) mod trie;

use trie::{BORDER, Coder, LETTERS, MAX_LETTERS, MIN_BEFORE_BREAK, Wanted, code, split};

/// The shortest word that the layout hyphenates.
const MIN_WORD: usize = 5;

/// Patterns as letter numbers, with a level before each letter and at the end.
type Patterns = BTreeMap<Vec<u8>, Vec<u8>>;

/// Writes the decisions that `trie::Unpacker` reads.
pub(crate) struct Encoder {
    low: u32,
    high: u32,
    out: Vec<u8>,
}

impl Encoder {
    pub(crate) fn new() -> Self {
        Self {
            low: 0,
            high: u32::MAX,
            out: Vec::new(),
        }
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        // The unpacker reads 0xFF after the end, so this byte selects a value in the range.
        self.out.push((self.low >> 24) as u8);
        self.out
    }
}

impl Coder for Encoder {
    fn code(&mut self, chance: u32, wanted: bool) -> bool {
        let last = split(self.low, self.high, chance);
        if wanted {
            self.high = last;
        } else {
            self.low = last + 1;
        }
        while (self.low ^ self.high) >> 24 == 0 {
            self.out.push((self.high >> 24) as u8);
            self.low <<= 8;
            self.high = (self.high << 8) | 0xFF;
        }
        wanted
    }

    fn wanted(&self, _: &[u8]) -> Wanted {
        Wanted::default()
    }
}

struct Packer<'a> {
    patterns: &'a Patterns,
    children: BTreeMap<&'a [u8], u64>,
    encoder: Encoder,
}

impl Coder for Packer<'_> {
    fn code(&mut self, chance: u32, wanted: bool) -> bool {
        self.encoder.code(chance, wanted)
    }

    fn wanted(&self, letters: &[u8]) -> Wanted {
        Wanted {
            letters: self.children.get(letters).copied().unwrap_or_default(),
            levels: self.patterns.get(letters).cloned().unwrap_or_default(),
        }
    }
}

fn pack(patterns: &Patterns, letters: u8, size: u32) -> Vec<u8> {
    let mut children = BTreeMap::<_, u64>::new();
    for pattern in patterns.keys() {
        for (at, letter) in pattern.iter().enumerate() {
            *children.entry(&pattern[..at]).or_default() |= 1 << letter;
        }
    }
    let packer = Packer {
        patterns,
        children,
        encoder: Encoder::new(),
    };
    code(packer, letters, size).1.encoder.finish()
}

/// The highest level that the patterns inside `word` give to each place.
fn levels_inside(patterns: &Patterns, word: &[u8], with_word: bool) -> Vec<u8> {
    let mut levels = vec![0; word.len() + 1];
    for start in 0..word.len() {
        for end in start + 1..=word.len() {
            if !with_word && end - start == word.len() {
                continue;
            }
            for (slot, &level) in levels[start..]
                .iter_mut()
                .zip(patterns.get(&word[start..end]).into_iter().flatten())
            {
                *slot = level.max(*slot);
            }
        }
    }
    levels
}

/// The places of `pattern` where the layout can break a word.
fn is_usable(pattern: &[u8], place: usize, right_min: usize) -> bool {
    let after = pattern.len() - place;
    (pattern[0] != BORDER || place > MIN_BEFORE_BREAK)
        && (pattern[pattern.len() - 1] != BORDER || after > right_min)
}

/// Removes each level that no word can show, because its place is too near to
/// the end of the word or because a shorter pattern always gives that level.
fn reduce(source: Patterns, right_min: usize) -> Patterns {
    let mut by_length: Vec<_> = source.into_iter().collect();
    by_length.sort_by_key(|(letters, _)| letters.len());
    let mut patterns = Patterns::new();
    for (letters, mut levels) in by_length {
        let is_word = letters[0] == BORDER && letters[letters.len() - 1] == BORDER;
        if is_word && letters.len() < MIN_WORD + 2 {
            continue;
        }
        let inside = levels_inside(&patterns, &letters, false);
        for (place, level) in levels.iter_mut().enumerate() {
            if *level <= inside[place] || !is_usable(&letters, place, right_min) {
                *level = 0;
            }
        }
        if levels.iter().any(|&level| level != 0) {
            patterns.insert(letters, levels);
        }
    }
    patterns
}

/// Makes a pattern of a whole word from an exception. A place that must change
/// between a break and no break gets the next level.
fn add_exception(patterns: &mut Patterns, word: &[u8], breaks: &[usize], right_min: usize) {
    if word.len() < MIN_WORD + 2 {
        return;
    }
    let inside = levels_inside(patterns, word, true);
    let mut levels = patterns
        .get(word)
        .cloned()
        .unwrap_or_else(|| vec![0; word.len() + 1]);
    for (place, level) in inside.into_iter().enumerate() {
        if is_usable(word, place, right_min) && (level % 2 == 1) != breaks.contains(&place) {
            levels[place] = level + 1;
        }
    }
    if levels.iter().any(|&level| level != 0) {
        patterns.insert(word.to_vec(), levels);
    }
}

/// The patterns and exceptions of a language, one text for each.
fn source_texts(stream: &[u8]) -> io::Result<(Vec<String>, Vec<String>)> {
    let invalid = || io::Error::other("Invalid hyphenation pattern");
    let mut raw = Vec::new();
    ZlibDecoder::new(stream).read_to_end(&mut raw)?;
    let mut rest = raw.as_slice();
    let mut patterns = Vec::new();
    let mut pattern = Vec::new();
    loop {
        let (&shared, tail) = rest.split_first().ok_or_else(invalid)?;
        if shared == 255 {
            rest = tail;
            break;
        }
        let end = tail.iter().position(|&b| b == 0).ok_or_else(invalid)?;
        pattern.truncate(shared.into());
        pattern.extend_from_slice(&tail[..end]);
        patterns.push(String::from_utf8(pattern.clone()).map_err(io::Error::other)?);
        rest = &tail[end + 1..];
    }
    let exceptions = std::str::from_utf8(rest).map_err(io::Error::other)?;
    let exceptions = exceptions.split_terminator('\0').map(str::to_owned);
    Ok((patterns, exceptions.collect()))
}

/// Packs each language of `input`. Returns the data and the Rust table of the
/// languages.
pub(crate) fn pack_languages(input: &[u8]) -> io::Result<(Vec<u8>, String)> {
    let invalid = || io::Error::other("Invalid hyphenation data");
    let [b'W', b'V', b'H', b'Y', 1, count, _, _, entries @ ..] = input else {
        return Err(invalid());
    };
    let mut data = Vec::new();
    let mut table = format!("const LANGUAGES: [Language; {count}] = [\n");
    for entry in entries.as_chunks::<20>().0.iter().take((*count).into()) {
        let word = |at: usize| {
            let bytes = entry[at..at + 4].try_into().map_err(io::Error::other)?;
            Ok::<_, io::Error>(u32::from_le_bytes(bytes) as usize)
        };
        let (left_min, right_min) = (usize::from(entry[8]), usize::from(entry[9]));
        if left_min != MIN_BEFORE_BREAK || right_min < 2 {
            return Err(invalid());
        }
        let (start, len) = (word(12)?, word(16)?);
        let stream = input.get(start..start + len).ok_or_else(invalid)?;
        let (sources, exceptions) = source_texts(stream)?;

        let mut others: Vec<char> = Vec::new();
        let mut number = |c: char| {
            Some(match c {
                '.' => BORDER,
                'a'..='z' => c as u8 - b'a' + 1,
                _ if !c.is_alphabetic() || !c.to_lowercase().eq([c]) => return None,
                _ => {
                    let at = others.iter().position(|&other| other == c);
                    LETTERS
                        + at.unwrap_or_else(|| {
                            others.push(c);
                            others.len() - 1
                        }) as u8
                }
            })
        };
        let mut patterns = Patterns::new();
        for source in &sources {
            let mut letters = Vec::new();
            let mut levels = vec![0];
            for c in source.chars() {
                if let Some(digit) = c.to_digit(10) {
                    levels[letters.len()] = digit as u8;
                } else {
                    letters.push(number(c));
                    levels.push(0);
                }
            }
            // A word has no other character than letters in lowercase.
            let Some(letters) = letters.into_iter().collect::<Option<Vec<u8>>>() else {
                continue;
            };
            let known = patterns.entry(letters).or_insert_with(|| levels.clone());
            for (known, level) in known.iter_mut().zip(levels) {
                *known = level.max(*known);
            }
        }
        let mut patterns = reduce(patterns, right_min);
        for exception in &exceptions {
            let mut word = vec![BORDER];
            let mut breaks = Vec::new();
            for c in exception.chars() {
                if c == '-' {
                    breaks.push(word.len());
                } else {
                    word.push(number(c).ok_or_else(invalid)?);
                }
            }
            word.push(BORDER);
            add_exception(&mut patterns, &word, &breaks, right_min);
        }
        if patterns.keys().any(|pattern| pattern.len() > MAX_LETTERS) {
            return Err(invalid());
        }
        let letters = LETTERS + u8::try_from(others.len()).map_err(io::Error::other)?;
        let size = patterns.len().ilog2() + 3;
        let packed = pack(&patterns, letters, size);
        let others: String = others.into_iter().collect();
        writeln!(
            table,
            "Language {{ right_min: {right_min}, others: {others:?}, size: {size}, data: {}..{} }},",
            data.len(),
            data.len() + packed.len()
        )
        .map_err(io::Error::other)?;
        data.extend_from_slice(&packed);
    }
    table.push_str("];\n");
    Ok((data, table))
}
