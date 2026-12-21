//! Writes the tables of `unicode-bidi` and `unicode-linebreak` in a compact form.

#[path = "src/bidi/classes.rs"]
mod classes;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::iter::once;
use std::{env, fs, io, path::PathBuf};

use unicode_bidi::{BidiDataSource, HardcodedBidiData};
use unicode_linebreak::{BreakOpportunity, break_property, linebreaks};

fn characters() -> impl Iterator<Item = char> {
    (0..=u32::from(char::MAX)).filter_map(char::from_u32)
}

fn run_table_source(
    name: &str,
    number_bits: u32,
    number: impl Fn(char) -> usize,
) -> io::Result<String> {
    let block_bits = u16::BITS - number_bits;
    let (mut blocks, mut runs, mut last) = (Vec::new(), Vec::new(), None);
    for c in characters() {
        let code = u32::from(c);
        while blocks.len() <= (code >> block_bits) as usize {
            blocks.push(u16::try_from(runs.len()).map_err(io::Error::other)?);
        }
        let number = number(c);
        if last != Some(number) {
            let offset = code & ((1 << block_bits) - 1);
            let low = u32::try_from(number).map_err(io::Error::other)?;
            if low >> number_bits != 0 {
                return Err(io::Error::other(format!(
                    "{name}: {number} is more than {number_bits} bits"
                )));
            }
            runs.push((offset << number_bits) | low);
            last = Some(number);
        }
    }
    blocks.push(u16::try_from(runs.len()).map_err(io::Error::other)?);
    Ok(format!(
        "static {name}: crate::runs::RunTable = crate::runs::RunTable {{\n    \
         number_bits: {number_bits},\n    blocks: &{blocks:?},\n    runs: &{runs:?},\n}};\n"
    ))
}

fn bidi() -> io::Result<String> {
    let class_number = |c| {
        let class = HardcodedBidiData.bidi_class(c);
        let known = classes::BY_NUMBER.iter().position(|&known| known == class);
        known.unwrap_or(usize::MAX)
    };
    let mut out = run_table_source("CLASSES", classes::NUMBER_BITS, class_number)?;
    let mut brackets = Vec::new();
    for c in characters() {
        if let Some(bracket) = HardcodedBidiData.bidi_matched_opening_bracket(c) {
            let c = u16::try_from(u32::from(c)).map_err(io::Error::other)?;
            let opening = u16::try_from(u32::from(bracket.opening)).map_err(io::Error::other)?;
            brackets.push((c, opening, bracket.is_open));
        }
    }
    writeln!(
        out,
        "static BRACKETS: [(u16, u16, bool); {}] = {brackets:?};",
        brackets.len()
    )
    .map_err(io::Error::other)?;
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
    let mut out = run_table_source("CLASSES", 6, |c| {
        class_of_sample[sample_of[&(break_property(u32::from(c)) as u8)]]
    })?;
    writeln!(
        out,
        "const STATE_BITS: u32 = {STATE_BITS};\nconst MANDATORY: u8 = {MANDATORY};\n\
         static STEPS: [[u8; {}]; {}] = {columns:?};",
        steps.len(),
        columns.len()
    )
    .map_err(io::Error::other)?;
    Ok(out)
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/bidi/classes.rs");
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("OUT_DIR is missing"))?,
    );
    fs::write(out.join("bidi.rs"), bidi()?)?;
    fs::write(out.join("line_break.rs"), line_break_state_machine()?)
}
