//! Writes the character tables in a packed form.

#[path = "src/bidi/classes.rs"]
mod classes;
#[path = "src/nfc/ccc_table.rs"]
mod combining_class;
#[path = "src/nfc/composition_table.rs"]
mod composition;
#[path = "src/runs.rs"]
#[expect(dead_code, reason = "only the crate searches in the runs")]
mod runs;
#[path = "src/script.rs"]
#[expect(
    dead_code,
    unreachable_pub,
    reason = "only the crate exports the scripts and uses their names"
)]
mod script;
#[path = "src/properties"]
mod properties {
    pub(crate) mod flags;
    pub(crate) mod source;
}
#[path = "src/grapheme"]
mod grapheme {
    pub(crate) mod classes;
    pub(crate) mod source;
}

use std::collections::{BTreeSet, HashMap};
use std::iter::once;
use std::{env, fs, io, path::PathBuf};

use unicode_bidi::{BidiDataSource, HardcodedBidiData};
use unicode_linebreak::{BreakOpportunity, break_property, linebreaks};

fn characters() -> impl Iterator<Item = char> {
    (0..=u32::from(char::MAX)).filter_map(char::from_u32)
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    len: usize,
}

impl BitWriter {
    fn bit(&mut self, bit: bool) {
        if self.len.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if let Some(last) = self.bytes.last_mut() {
            *last |= u8::from(bit) << (7 - self.len % 8);
        }
        self.len += 1;
    }

    fn exp_golomb(&mut self, value: usize, low: u32) {
        let value = value + (1 << low);
        let width = value.ilog2();
        for _ in low..width {
            self.bit(false);
        }
        for at in (0..=width).rev() {
            self.bit(value >> at & 1 == 1);
        }
    }

    fn zigzag(&mut self, value: i32, low: u32) {
        let number = (value << 1) ^ (value >> 31);
        self.exp_golomb(number.unsigned_abs() as usize, low);
    }

    fn source(&self, name: &str) -> String {
        format!("static {name}: &[u8] = &{:?};\n", self.bytes)
    }
}

struct MoveToFront(Vec<u8>);

impl MoveToFront {
    fn new() -> Self {
        Self(once(u8::MAX).chain(0..u8::MAX).collect())
    }

    fn index(&mut self, value: u8) -> usize {
        let index = self.0.iter().position(|&known| known == value);
        let index = index.unwrap_or_default();
        self.0.remove(index);
        self.0.insert(0, value);
        index
    }
}

fn pack_runs(values: impl Iterator<Item = u8>) -> io::Result<BitWriter> {
    let mut found: Vec<(usize, u8)> = Vec::new();
    for value in values {
        match found.last_mut() {
            Some((length, last)) if *last == value => *length += 1,
            _ => found.push((1, value)),
        }
    }
    let mut bits = BitWriter::default();
    bits.exp_golomb(found.len(), 0);
    let mut recent = MoveToFront::new();
    for &(length, value) in &found {
        bits.exp_golomb(length - 1, 1);
        let index = recent.index(value).checked_sub(1);
        let index = index.ok_or_else(|| io::Error::other("The first run has the number 255"))?;
        bits.exp_golomb(index, 0);
    }
    let mut unpacked = Vec::new();
    runs::each_run(bits.bytes.clone().leak(), |length, value| {
        unpacked.push((length as usize, value));
    });
    if unpacked != found {
        return Err(io::Error::other("The packed runs differ from the runs"));
    }
    Ok(bits)
}

fn run_table(name: &str, number: impl Fn(char) -> usize) -> io::Result<String> {
    let mut last = 0;
    let mut numbers = Vec::new();
    for code in 0..=u32::from(char::MAX) {
        if let Some(c) = char::from_u32(code) {
            last = u8::try_from(number(c)).map_err(io::Error::other)?;
        }
        numbers.push(last);
    }
    if numbers
        .iter()
        .any(|&number| number >> runs::NUMBER_BITS != 0)
    {
        return Err(io::Error::other(format!("{name} has too many numbers")));
    }
    let bits = pack_runs(numbers.into_iter())?;
    Ok(format!(
        "static {name}: crate::runs::RunTable = crate::runs::RunTable::new(&{:?});\n",
        bits.bytes
    ))
}

fn value_table<T: Copy + Ord + std::fmt::Debug>(
    name: &str,
    list: &str,
    value: impl Fn(char) -> T,
) -> io::Result<String> {
    let values: BTreeSet<T> = characters().map(&value).collect();
    let values: Vec<T> = values.into_iter().collect();
    let table = run_table(name, |c| {
        let value = value(c);
        values
            .iter()
            .position(|&known| known == value)
            .unwrap_or(usize::MAX)
    })?;
    let kind = std::any::type_name::<T>();
    Ok(format!(
        "{table}static {list}: [{kind}; {}] = {values:?};\n",
        values.len()
    ))
}

fn properties() -> io::Result<String> {
    use properties::{flags, source};
    value_table("RUNS", "VALUES", |c| {
        let code = u32::from(c);
        (source::script(code) as u16) << flags::BITS | source::flags_of(code)
    })
}

fn grapheme() -> io::Result<String> {
    run_table("GRAPHEME_BREAK", |c| {
        usize::from(grapheme::source::class_of(u32::from(c)))
    })
}

fn nfc() -> io::Result<String> {
    let mut out = value_table("COMBINING_CLASSES", "COMBINING_CLASS_VALUES", |c| {
        let c = u32::from(c);
        let ranges = combining_class::CCC_RANGES.iter();
        ranges
            .filter(|&&(lo, hi, _)| (u32::from(lo)..=u32::from(hi)).contains(&c))
            .map(|&(_, _, class)| class)
            .next()
            .unwrap_or_default()
    })?;
    let mut compositions = composition::COMP.to_vec();
    compositions.sort_by_key(|&(_, _, composed)| composed);
    let seconds: BTreeSet<u16> = compositions.iter().map(|&(_, second, _)| second).collect();
    let mut bits = BitWriter::default();
    bits.exp_golomb(seconds.len(), 0);
    let mut last = 0;
    for &second in &seconds {
        bits.exp_golomb(usize::from(second - last), 4);
        last = second;
    }
    bits.exp_golomb(compositions.len(), 0);
    let mut recent = MoveToFront::new();
    let (mut last_first, mut last_composed) = (0, 0);
    for (first, second, composed) in compositions {
        bits.exp_golomb(usize::from(composed - last_composed), 0);
        bits.zigzag(i32::from(first) - last_first, 5);
        let second = seconds.iter().position(|&known| known == second);
        let second = u8::try_from(second.unwrap_or(usize::MAX)).map_err(io::Error::other)?;
        bits.exp_golomb(recent.index(second), 0);
        (last_first, last_composed) = (i32::from(first), composed);
    }
    out += &bits.source("PACKED_COMPOSITIONS");
    Ok(out)
}

fn bidi() -> io::Result<String> {
    let mut out = run_table("CLASSES", |c| {
        let class = HardcodedBidiData.bidi_class(c);
        let known = classes::BY_NUMBER.iter().position(|&known| known == class);
        known.unwrap_or(usize::MAX)
    })?;
    let brackets: Vec<_> = characters()
        .filter_map(|c| Some((c, HardcodedBidiData.bidi_matched_opening_bracket(c)?)))
        .collect();
    let mut bits = BitWriter::default();
    bits.exp_golomb(brackets.len(), 0);
    let mut last = 0;
    for (c, pair) in brackets {
        let c = i32::from(u16::try_from(u32::from(c)).map_err(io::Error::other)?);
        let opening = i32::from(u16::try_from(u32::from(pair.opening)).map_err(io::Error::other)?);
        bits.exp_golomb((c - last).unsigned_abs() as usize, 0);
        bits.zigzag(opening - c, 0);
        bits.exp_golomb(usize::from(pair.is_open), 0);
        last = c;
    }
    out += &bits.source("PACKED_BRACKETS");
    Ok(out)
}

const STATE_BITS: u32 = 6;
const NO_BREAK: u8 = 0;
const ALLOWED: u8 = 1;
const MANDATORY: u8 = 2;

/// The line break classes CM, SP and HY of UAX #14. With fewer leads, the machine
/// merges states that differ, and the tests of `src/line_break.rs` fail.
const LEADS: [char; 3] = ['\0', ' ', '-'];

fn breaks_before_last(text: &[char], count: usize) -> Vec<u8> {
    let string: String = text.iter().collect();
    let found: HashMap<usize, BreakOpportunity> = linebreaks(&string).collect();
    let starts = string.char_indices().skip(text.len() - count);
    starts
        .map(|(start, _)| match found.get(&start) {
            None => NO_BREAK,
            Some(BreakOpportunity::Allowed) => ALLOWED,
            Some(BreakOpportunity::Mandatory) => MANDATORY,
        })
        .collect()
}

/// Two texts are in one state when each probe has the same breaks after both.
/// A probe is one character, alone or after a character of `LEADS`.
fn line_break_state_machine() -> io::Result<String> {
    let mut samples = Vec::new();
    let mut sample_of = HashMap::new();
    for c in characters() {
        sample_of
            .entry(break_property(u32::from(c)) as u8)
            .or_insert_with(|| {
                samples.push(c);
                samples.len() - 1
            });
    }
    let breaks_after_each_probe = |text: &[char]| -> Vec<u8> {
        let alone = samples.iter().map(|&c| vec![c]);
        let after = LEADS
            .iter()
            .flat_map(|&lead| samples.iter().map(move |&c| vec![lead, c]));
        alone
            .chain(after)
            .flat_map(|probe| breaks_before_last(&[text, &probe].concat(), probe.len()))
            .collect()
    };
    let mut texts = vec![Vec::new()];
    let mut state_of = HashMap::from([(breaks_after_each_probe(&[]), 0)]);
    let mut steps: Vec<Vec<u8>> = Vec::new();
    while let Some(text) = texts.get(steps.len()).cloned() {
        let mut row = Vec::new();
        for &c in &samples {
            let text: Vec<char> = text.iter().copied().chain(once(c)).collect();
            let state = *state_of
                .entry(breaks_after_each_probe(&text))
                .or_insert(texts.len());
            let step = (usize::from(breaks_before_last(&text, 1)[0]) << STATE_BITS) | state;
            if state == texts.len() {
                texts.push(text);
            }
            row.push(u8::try_from(step).map_err(io::Error::other)?);
        }
        steps.push(row);
    }
    if steps.len() > 1 << STATE_BITS {
        return Err(io::Error::other("Too many line break states"));
    }

    let mut columns: Vec<Vec<u8>> = Vec::new();
    let mut class_of_sample = Vec::new();
    for sample in 0..samples.len() {
        let column: Vec<u8> = steps.iter().map(|row| row[sample]).collect();
        let class = columns.iter().position(|known| *known == column);
        class_of_sample.push(class.unwrap_or(columns.len()));
        if class.is_none() {
            columns.push(column);
        }
    }
    let classes = run_table("CLASSES", |c| {
        class_of_sample[sample_of[&(break_property(u32::from(c)) as u8)]]
    })?;
    let packed = pack_runs(columns.concat().into_iter())?.source("PACKED_STEPS");
    Ok(format!(
        "{classes}{packed}const STATE_BITS: u32 = {STATE_BITS};\n\
         const MANDATORY: u8 = {MANDATORY};\nconst STATES: usize = {};\n",
        steps.len()
    ))
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    for file in [
        "bidi/classes.rs",
        "grapheme",
        "nfc",
        "properties",
        "runs.rs",
        "script.rs",
    ] {
        println!("cargo:rerun-if-changed=src/{file}");
    }
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    fs::write(out.join("bidi.rs"), bidi()?)?;
    fs::write(out.join("grapheme.rs"), grapheme()?)?;
    fs::write(out.join("nfc.rs"), nfc()?)?;
    fs::write(out.join("properties.rs"), properties()?)?;
    fs::write(out.join("line_break.rs"), line_break_state_machine()?)
}
