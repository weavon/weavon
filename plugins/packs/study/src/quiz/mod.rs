//! Quizzes with questions that have choices. A quiz file is YAML. It gives
//! the questions, an answer sheet that a scanner can read (optical mark
//! recognition, OMR), and the answer key.

mod brackets;
mod fuel;
mod keys;
mod markdown;
mod names;
mod numbers;
mod page;
mod parse;
mod score;

use std::fmt;

use weavon_plugin_kit::read_all;
use weavon_plugin_kit::text::decode_text;
use weavon_plugin_kit::work::{Kept, Work, can_hold, check_fuel};
use weavon_plugin_sdk::{Failure, Input, Output};

use numbers::Numbers;

pub use score::{Outcome, Reading, Score, Thresholds};

/// The size in bytes of the largest quiz file.
pub const MAX_QUIZ_BYTES: u64 = 2 << 20;
/// The largest number of questions of one quiz.
pub const MAX_QUESTIONS: usize = 2_000;
/// The largest number of choices of one question, and of its answers. Each choice
/// has a letter.
pub const MAX_CHOICES: usize = 26;

/// The largest sum in bytes of the choices that questions take from the quiz
/// or from their section. The choices count for each question.
pub const MAX_COPIED_BYTES: usize = 256 << 10;

/// A quiz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quiz {
    /// The title.
    pub title: Option<String>,
    /// The text before the questions, in Markdown.
    pub instructions: Option<String>,
    /// The names of the empty fields that a student fills.
    pub student: Vec<String>,
    /// The parts of the quiz.
    pub sections: Vec<Section>,
    /// Whether the document shows the answer key.
    pub shows_key: bool,
}

/// A part of a quiz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The title.
    pub title: Option<String>,
    /// The questions. The numbers of the questions continue from the
    /// section before.
    pub questions: Vec<Question>,
}

/// A question with choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The text in Markdown. An answer sheet for a printed exam has no text.
    pub text: Option<String>,
    /// The texts of the choices in Markdown. A text can be empty, and then
    /// the choice has only its letter.
    pub choices: Vec<String>,
    /// The correct choices, or `None` for a question with no score.
    pub answer: Option<Choices>,
    /// The points for the correct answer.
    pub points: Points,
    /// The reason for the answer, in Markdown.
    pub explanation: Option<String>,
}

/// The letter of the choice at `index`, or `None` for an index of
/// [`MAX_CHOICES`] or more.
pub fn letter(index: usize) -> Option<char> {
    let index = u8::try_from(index).ok()?;
    (usize::from(index) < MAX_CHOICES).then(|| char::from(b'A' + index))
}

/// A set of choices of one question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Choices(u32);

impl Choices {
    /// Adds the choice at `index`. An index of [`MAX_CHOICES`] or more
    /// changes nothing.
    pub fn insert(&mut self, index: usize) {
        if index < MAX_CHOICES {
            self.0 |= 1 << index;
        }
    }

    /// The number of choices in the set.
    pub fn len(self) -> usize {
        self.0.count_ones() as usize
    }

    /// Tells that the set has no choice.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl FromIterator<usize> for Choices {
    fn from_iter<I: IntoIterator<Item = usize>>(indexes: I) -> Self {
        let mut choices = Choices::default();
        for index in indexes {
            choices.insert(index);
        }
        choices
    }
}

/// Writes the letters, for example `A, C`.
impl fmt::Display for Choices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = (0..MAX_CHOICES).filter(|index| self.0 >> index & 1 != 0);
        for (at, letter) in set.filter_map(letter).enumerate() {
            write!(f, "{}{letter}", if at == 0 { "" } else { ", " })?;
        }
        Ok(())
    }
}

/// A number of points, in hundredths of a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Points(pub u32);

impl Points {
    /// One point.
    pub const ONE: Points = Points(100);
}

impl std::iter::Sum for Points {
    fn sum<I: Iterator<Item = Points>>(points: I) -> Self {
        Points(points.fold(0, |sum, points| sum.saturating_add(points.0)))
    }
}

/// Writes the decimal number, for example `2` or `0.5`.
impl fmt::Display for Points {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (whole, part) = (self.0 / 100, self.0 % 100);
        match (part, part % 10) {
            (0, _) => write!(f, "{whole}"),
            (_, 0) => write!(f, "{whole}.{}", part / 10),
            _ => write!(f, "{whole}.{part:02}"),
        }
    }
}

impl Quiz {
    /// Reads a quiz from YAML.
    ///
    /// # Errors
    ///
    /// [`Failure::UnknownFormat`] for text that is not a mapping with
    /// `questions` or `sections`, [`Failure::Malformed`] for a quiz that
    /// breaks a rule of the format, and [`Failure::Limit`] for a quiz that
    /// passes a cap.
    pub fn from_yaml(text: &str) -> Result<Quiz, Failure> {
        parse::quiz(&parse::tree(text, ALIAS_BUDGET)?)
    }

    /// The questions of all sections in the order of their numbers.
    pub fn questions(&self) -> impl Iterator<Item = &Question> {
        self.sections.iter().flat_map(|section| &section.questions)
    }
}

/// The alias budget of [`Quiz::from_yaml`], which has no limit of fuel.
const ALIAS_BUDGET: usize = 100_000;

pub(crate) fn write(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let bytes = read_all(input, MAX_QUIZ_BYTES)?;
    let work = Work::of(input);
    let len = bytes.len();
    work.spend(len, fuel::UNITS_PER_READ_BYTE)?;
    let text = decode_text(bytes, Failure::UnknownFormat)?.text;
    // Text that is not UTF-8 becomes longer.
    work.spend(text.len().saturating_sub(len), fuel::UNITS_PER_READ_BYTE)?;
    let marks = fuel::Marks::count(&text, &work)?;
    let numbers = Numbers::count(&text)?;
    let tags_and_numbers = fuel::units_to_compare_tags(&text) + numbers.units;
    work.spend(1, marks.price + tags_and_numbers)?;
    if !can_hold(usize::try_from(marks.memory).unwrap_or(usize::MAX)) {
        return Err(Failure::Limit);
    }
    let mut units = marks.units + tags_and_numbers;
    check_fuel(units)?;
    let has_alias = fuel::has_alias(&text, &work)?;
    let messages = marks
        .keys
        .check(&text, &marks, has_alias, numbers.longest, units, &work)?;
    // The run ends after the quiz, so it uses no fuel to release the tree and the quiz.
    let tree = if has_alias {
        let budget = fuel::alias_budget(&text, messages, &work)?;
        let tree = Kept::new(parse::tree(&text, budget)?);
        units += fuel::units_of_tree(&tree);
        tree
    } else {
        Kept::new(parse::tree(&text, 0)?)
    };
    let quiz = Kept::new(parse::quiz(&tree)?);
    fuel::check(&quiz, units, input)?;
    page::write(&quiz, output)
}
