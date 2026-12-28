use std::borrow::Cow;

use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::text::parse_number;
use weavon_plugin_kit::work::{check_fuel, collect};
use weavon_plugin_sdk::Failure;
use weavon_yaml::{Kind, Limits, Node, parse};

use super::{
    Choices, MAX_CHOICES, MAX_COPIED_BYTES, MAX_QUESTIONS, Points, Question, Quiz, Section,
};

type Result<T> = std::result::Result<T, Failure>;

pub(super) const MAX_DEPTH: usize = 16;
/// The start of the message of [`parse`] for aliases above their budget.
const TOO_MANY_ALIASES: &str = "the aliases add more than";
const MAX_POINTS: u32 = 10_000 * 100;
/// The largest number of choices that questions take from the quiz or from their
/// section.
const MAX_COPIED_CHOICES: usize = 20_000;

const QUIZ_KEYS: [&str; 8] = [
    "title",
    "instructions",
    "student",
    "answer_key",
    "choices",
    "points",
    "questions",
    "sections",
];
const SECTION_KEYS: [&str; 4] = ["title", "choices", "points", "questions"];
const QUESTION_KEYS: [&str; 5] = ["question", "choices", "answer", "points", "explanation"];

struct Defaults<'a> {
    choices: Option<Cow<'a, [String]>>,
    points: Points,
}

impl Defaults<'_> {
    fn read<'a>(node: &Node, outer: &'a Defaults<'_>) -> Result<Defaults<'a>> {
        Ok(Defaults {
            choices: match node.get("choices") {
                Some(node) => Some(choices(node)?.into()),
                None => outer.choices.as_deref().map(Cow::Borrowed),
            },
            points: node.get("points").map_or(Ok(outer.points), points)?,
        })
    }
}

struct Budget {
    questions: usize,
    copied_choices: usize,
    copied_bytes: usize,
}

/// The aliases can add `alias_budget` values and characters, or as many as the text
/// has when that is more.
pub(super) fn tree(text: &str, alias_budget: usize) -> Result<Node> {
    let limits = Limits {
        max_depth: MAX_DEPTH,
        alias_budget,
    };
    parse(text, limits).map_err(|error| {
        if error.error.message.contains(TOO_MANY_ALIASES) {
            Failure::Limit
        } else {
            Failure::Malformed
        }
    })
}

pub(super) fn quiz(node: &Node) -> Result<Quiz> {
    if node.get("questions").is_none() && node.get("sections").is_none() {
        return Err(Failure::UnknownFormat);
    }
    has_only(node, &QUIZ_KEYS)?;
    let defaults = Defaults {
        choices: None,
        points: Points::ONE,
    };
    let defaults = Defaults::read(node, &defaults)?;
    let mut budget = Budget {
        questions: MAX_QUESTIONS,
        copied_choices: MAX_COPIED_CHOICES,
        copied_bytes: MAX_COPIED_BYTES,
    };
    let mut sections = Vec::new();
    if let Some(node) = node.get("questions") {
        sections.push(Section {
            title: None,
            questions: questions(node, &defaults, &mut budget)?,
        });
    }
    for node in node.get("sections").map_or(Ok(&[][..]), sequence)? {
        has_only(node, &SECTION_KEYS)?;
        let defaults = Defaults::read(node, &defaults)?;
        sections.push(Section {
            title: optional_text(node, "title")?,
            questions: questions(
                node.get("questions").ok_or(Failure::Malformed)?,
                &defaults,
                &mut budget,
            )?,
        });
    }
    if budget.questions == MAX_QUESTIONS {
        return Err(Failure::Malformed);
    }
    Ok(Quiz {
        title: optional_text(node, "title")?,
        instructions: optional_text(node, "instructions")?,
        student: match node.get("student") {
            Some(node) => collect(sequence(node)?.iter().map(text_of))?,
            None => vec!["Name".into(), "Date".into()],
        },
        sections,
        shows_key: match optional_text(node, "answer_key")?.as_deref() {
            None | Some("true") => true,
            Some("false") => false,
            Some(_) => return Err(Failure::Malformed),
        },
    })
}

fn has_only(node: &Node, keys: &[&str]) -> Result<()> {
    let Kind::Mapping(entries) = &node.kind else {
        return Err(Failure::Malformed);
    };
    let is_known = |key: &Node| key.scalar_text().is_some_and(|key| keys.contains(&key));
    if entries.iter().all(|(key, _)| is_known(key)) {
        Ok(())
    } else {
        Err(Failure::Malformed)
    }
}

fn sequence(node: &Node) -> Result<&[Node]> {
    match &node.kind {
        Kind::Sequence(items) => Ok(items),
        _ => Err(Failure::Malformed),
    }
}

fn text_of(node: &Node) -> Result<String> {
    const UNITS_PER_BYTE: u64 = 20;
    let text = node.scalar_text().ok_or(Failure::Malformed)?;
    check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
    Ok(copy(text.trim()))
}

fn optional_text(node: &Node, key: &str) -> Result<Option<String>> {
    let text = node.get(key).map(text_of).transpose()?;
    Ok(text.filter(|text| !text.is_empty()))
}

fn choices(node: &Node) -> Result<Vec<String>> {
    let choices = match node.scalar_text() {
        Some(_) => {
            let count: usize = parse_number(&text_of(node)?).ok_or(Failure::Malformed)?;
            vec![String::new(); count.min(MAX_CHOICES + 1)]
        }
        None => collect(sequence(node)?.iter().map(text_of))?,
    };
    match choices.len() {
        0 | 1 => Err(Failure::Malformed),
        2..=MAX_CHOICES => Ok(choices),
        _ => Err(Failure::Limit),
    }
}

fn points(node: &Node) -> Result<Points> {
    let text = text_of(node)?;
    let (whole, part) = text.split_once('.').unwrap_or((&text, "0"));
    let digits = |text: &str| -> Option<u32> {
        let is_number = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        is_number.then(|| parse_number(text))?
    };
    let hundredths = digits(whole)
        .and_then(|whole| whole.checked_mul(100))
        .zip(digits(part).filter(|_| part.len() <= 2))
        .map(|(whole, value)| {
            whole.saturating_add(if part.len() == 1 { value * 10 } else { value })
        })
        .ok_or(Failure::Malformed)?;
    if hundredths > MAX_POINTS {
        return Err(Failure::Limit);
    }
    Ok(Points(hundredths))
}

fn questions(node: &Node, defaults: &Defaults<'_>, budget: &mut Budget) -> Result<Vec<Question>> {
    let nodes = sequence(node)?;
    budget.questions = budget
        .questions
        .checked_sub(nodes.len())
        .ok_or(Failure::Limit)?;
    let questions = nodes.iter().map(|node| question(node, defaults, budget));
    collect(questions)
}

fn question(node: &Node, defaults: &Defaults<'_>, budget: &mut Budget) -> Result<Question> {
    has_only(node, &QUESTION_KEYS)?;
    let Defaults { choices, points } = Defaults::read(node, defaults)?;
    let choices = choices.ok_or(Failure::Malformed)?;
    if let Cow::Borrowed(choices) = choices {
        let bytes = choices.iter().map(String::len).sum();
        budget.copied_bytes = budget
            .copied_bytes
            .checked_sub(bytes)
            .ok_or(Failure::Limit)?;
        budget.copied_choices = budget
            .copied_choices
            .checked_sub(choices.len())
            .ok_or(Failure::Limit)?;
    }
    Ok(Question {
        text: optional_text(node, "question")?,
        answer: node
            .get("answer")
            .map(|node| answer(node, &choices))
            .transpose()?,
        choices: choices.into_owned(),
        points,
        explanation: optional_text(node, "explanation")?,
    })
}

fn answer(node: &Node, choices: &[String]) -> Result<Choices> {
    let nodes = match &node.kind {
        Kind::Sequence(nodes) if !nodes.is_empty() => nodes,
        _ => std::slice::from_ref(node),
    };
    if nodes.len() > MAX_CHOICES {
        return Err(Failure::Limit);
    }
    let index = |node: &Node| {
        const UNITS_PER_COMPARED_BYTE: u64 = 20;
        let text = text_of(node)?;
        let bytes = text.len() as u64 * choices.len() as u64;
        check_fuel(bytes * UNITS_PER_COMPARED_BYTE)?;
        let letter = match text.as_bytes() {
            [letter] => usize::from(letter.to_ascii_uppercase().wrapping_sub(b'A')),
            _ => usize::MAX,
        };
        (letter < choices.len())
            .then_some(letter)
            .or_else(|| {
                choices
                    .iter()
                    .position(|choice| *choice == text && !text.is_empty())
            })
            .ok_or(Failure::Malformed)
    };
    nodes.iter().map(index).collect()
}
