//! Fields. A field has an instruction, which the document does not show, and
//! then its result.

use std::rc::Rc;

use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::work::{can_hold, push_text};
use weavon_plugin_sdk::{Failure, proceed};

const MAX_DEPTH: usize = 256;

#[derive(Debug)]
enum Field {
    Instruction(String),
    Result(Option<Rc<str>>),
}

#[derive(Debug, Default)]
pub(super) struct Fields {
    open: Vec<Field>,
    instructions: usize,
}

impl Fields {
    pub(super) fn begin(&mut self) -> Result<(), Failure> {
        if self.open.len() == MAX_DEPTH {
            return Err(Failure::Limit);
        }
        self.open.push(Field::Instruction(String::new()));
        self.instructions += 1;
        Ok(())
    }

    pub(super) fn separate(&mut self) {
        if let Some(field) = self.open.last_mut()
            && let Field::Instruction(instruction) = field
        {
            *field = Field::Result(hyperlink(instruction).map(Rc::from));
            self.instructions -= 1;
        }
    }

    pub(super) fn end(&mut self) {
        if let Some(Field::Instruction(_)) = self.open.pop() {
            self.instructions -= 1;
        }
    }

    pub(super) fn shows(&mut self, text: &str) -> bool {
        if self.instructions == 0 {
            return true;
        }
        if let Some(Field::Instruction(instruction)) = self.open.last_mut() {
            push_text(instruction, text).ok();
        }
        false
    }

    pub(super) fn is_in_instruction(&self) -> bool {
        self.instructions > 0
    }

    pub(super) fn link(&self) -> Option<&Rc<str>> {
        self.open.iter().rev().find_map(|field| match field {
            Field::Result(link) => link.as_ref(),
            Field::Instruction(_) => None,
        })
    }
}

pub(super) fn linked_bookmark(instruction: &str) -> Option<String> {
    hyperlink(instruction)?.strip_prefix('#').map(copy)
}

/// Returns the target of a `HYPERLINK` instruction. The switch `\l` names a
/// bookmark in the target, or in this document when there is no target.
fn hyperlink(instruction: &str) -> Option<String> {
    const UNITS_PER_BYTE: u64 = 200;
    /// A word doubles its memory when it is full, and the target has a copy.
    const MEMORY_PER_BYTE: usize = 4;
    let bytes = instruction.len();
    let has_fuel = proceed(bytes as u64 * UNITS_PER_BYTE);
    (has_fuel && can_hold(bytes * MEMORY_PER_BYTE)).then_some(())?;
    let mut words = Words(instruction);
    let name = words.next()?;
    if !name.eq_ignore_ascii_case("HYPERLINK") {
        return None;
    }
    let (mut target, mut bookmark) = (String::new(), None);
    while let Some(word) = words.next() {
        match word.as_str() {
            "\\l" | "\\L" => bookmark = words.next(),
            // The screen tip and the frame name.
            "\\o" | "\\O" | "\\t" | "\\T" => drop(words.next()),
            switch if switch.starts_with('\\') && switch.chars().count() == 2 => {}
            _ if target.is_empty() => target = word,
            _ => {}
        }
    }
    if let Some(bookmark) = bookmark {
        target.push('#');
        target.push_str(&bookmark);
    }
    (!target.is_empty()).then_some(target)
}

/// The words of an instruction. A word in quotation marks can have spaces,
/// and a backslash in it comes before a character that stays.
struct Words<'a>(&'a str);

impl Iterator for Words<'_> {
    type Item = String;

    fn next(&mut self) -> Option<String> {
        proceed(0).then_some(())?;
        let text = self.0.trim_start();
        let Some(quoted) = text.strip_prefix(['"', '\u{201C}']) else {
            let end = text.find(char::is_whitespace).unwrap_or(text.len());
            let (word, rest) = text.split_at(end);
            self.0 = rest;
            return (!word.is_empty()).then(|| copy(word));
        };
        let mut word = String::new();
        let mut chars = quoted.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '"' | '\u{201D}' => break,
                '\\' => word.extend(chars.next()),
                ch => word.push(ch),
            }
        }
        self.0 = chars.as_str();
        Some(word)
    }
}
