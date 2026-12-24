use super::{Choices, MAX_CHOICES, Points, Quiz};

/// The parts of a bubble that can be dark. A bubble that is darker than
/// `empty` and not as dark as `filled` is uncertain. An example is a mark
/// that a student erased.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    /// The largest dark part of an empty bubble, from 0 to 1.
    pub empty: f32,
    /// The smallest dark part of a filled bubble, from 0 to 1.
    pub filled: f32,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            empty: 0.25,
            filled: 0.5,
        }
    }
}

/// The marks of a student for one question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// The filled bubbles.
    Marks(Choices),
    /// A bubble is not clearly empty and not clearly filled.
    Uncertain,
}

impl Thresholds {
    /// Reads the bubbles of one question from the dark part of each bubble.
    /// A value that is not a number is uncertain.
    pub fn read(self, dark_parts: &[f32]) -> Reading {
        let mut marks = Choices::default();
        for (index, &dark) in dark_parts.iter().enumerate() {
            if dark >= self.filled && index < MAX_CHOICES {
                marks.insert(index);
            } else if dark > self.empty || dark.is_nan() {
                return Reading::Uncertain;
            }
        }
        Reading::Marks(marks)
    }
}

/// The result of one question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The marks are the correct choices.
    Correct,
    /// The marks are not the correct choices.
    Wrong,
    /// No bubble is filled.
    Blank,
    /// A question with one correct choice has more than one mark.
    MultipleMarks,
    /// A person must look at the sheet.
    Uncertain,
    /// The quiz has no answer for the question.
    NotScored,
}

/// The result of one answer sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Score {
    /// The result of each question.
    pub outcomes: Vec<Outcome>,
    /// The points of the correct answers.
    pub points: Points,
    /// The points of all questions that have an answer.
    pub total: Points,
}

impl Score {
    /// The numbers of the questions that a person must look at, from 1.
    pub fn to_review(&self) -> impl Iterator<Item = usize> {
        let outcomes = self.outcomes.iter().enumerate();
        let needs_review =
            |outcome: &Outcome| matches!(outcome, Outcome::MultipleMarks | Outcome::Uncertain);
        outcomes
            .filter(move |(_, outcome)| needs_review(outcome))
            .map(|(index, _)| index + 1)
    }
}

fn outcome(answer: Option<Choices>, reading: Reading) -> Outcome {
    match (answer, reading) {
        (None, _) => Outcome::NotScored,
        (Some(_), Reading::Uncertain) => Outcome::Uncertain,
        (Some(_), Reading::Marks(marks)) if marks.is_empty() => Outcome::Blank,
        (Some(answer), Reading::Marks(marks)) if marks == answer => Outcome::Correct,
        (Some(answer), Reading::Marks(marks)) if answer.len() == 1 && marks.len() > 1 => {
            Outcome::MultipleMarks
        }
        _ => Outcome::Wrong,
    }
}

impl Quiz {
    /// The points of all questions that have an answer.
    pub fn total(&self) -> Points {
        let scored = self
            .questions()
            .filter(|question| question.answer.is_some());
        scored.map(|question| question.points).sum()
    }

    /// Scores one answer sheet. `readings` has the marks in the order of the
    /// questions. A question with no reading is blank.
    pub fn score(&self, readings: &[Reading]) -> Score {
        let blank = std::iter::repeat(Reading::Marks(Choices::default()));
        let readings = readings.iter().copied().chain(blank);
        let outcomes = self.questions().zip(readings);
        let outcomes: Vec<Outcome> = outcomes
            .map(|(question, reading)| outcome(question.answer, reading))
            .collect();
        let scored = self.questions().zip(&outcomes);
        let correct = scored.filter(|(_, outcome)| **outcome == Outcome::Correct);
        Score {
            points: correct.map(|(question, _)| question.points).sum(),
            total: self.total(),
            outcomes,
        }
    }
}
