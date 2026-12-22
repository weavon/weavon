use std::borrow::Cow;

use weavon_plugin_sdk::Failure;
use weavon_yaml::{Kind, Limits, Node, parse};

use super::{
    Choices, MAX_CHOICES, MAX_COPIED_BYTES, MAX_QUESTIONS, Points, Question, Quiz, Section, letter,
};

type Result<T> = std::result::Result<T, Failure>;

const LIMITS: Limits = Limits {
    max_depth: 16,
    alias_budget: 100_000,
};
const MAX_POINTS: u32 = 10_000 * 100;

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

/// The questions and the bytes of copied choices that a quiz can still have.
struct Budget {
    questions: usize,
    copied_bytes: usize,
}

pub(super) fn quiz(text: &str) -> Result<Quiz> {
    let node = parse(text, LIMITS).map_err(|_| Failure::Malformed)?;
    if node.get("questions").is_none() && node.get("sections").is_none() {
        return Err(Failure::UnknownFormat);
    }
    has_only(&node, &QUIZ_KEYS)?;
    let defaults = Defaults {
        choices: None,
        points: Points::ONE,
    };
    let defaults = Defaults::read(&node, &defaults)?;
    let mut budget = Budget {
        questions: MAX_QUESTIONS,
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
        title: optional_text(&node, "title")?,
        instructions: optional_text(&node, "instructions")?,
        student: match node.get("student") {
            Some(node) => sequence(node)?.iter().map(text_of).collect::<Result<_>>()?,
            None => vec!["Name".into(), "Date".into()],
        },
        sections,
        shows_key: match optional_text(&node, "answer_key")?.as_deref() {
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
    let text = node.scalar_text().ok_or(Failure::Malformed)?;
    Ok(text.trim().to_owned())
}

fn optional_text(node: &Node, key: &str) -> Result<Option<String>> {
    let text = node.get(key).map(text_of).transpose()?;
    Ok(text.filter(|text| !text.is_empty()))
}

fn choices(node: &Node) -> Result<Vec<String>> {
    let choices = match node.scalar_text() {
        Some(count) => {
            let count: usize = count.trim().parse().map_err(|_| Failure::Malformed)?;
            vec![String::new(); count.min(MAX_CHOICES + 1)]
        }
        None => sequence(node)?.iter().map(text_of).collect::<Result<_>>()?,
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
        is_number.then(|| text.parse().ok())?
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
    questions.collect()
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
    let index = |node: &Node| {
        let text = text_of(node)?;
        let has_letter = |index: &usize| {
            letter(*index)
                .is_some_and(|letter| text.eq_ignore_ascii_case(letter.encode_utf8(&mut [0; 4])))
        };
        let mut indexes = 0..choices.len();
        indexes
            .find(has_letter)
            .or_else(|| {
                choices
                    .iter()
                    .position(|choice| *choice == text && !text.is_empty())
            })
            .ok_or(Failure::Malformed)
    };
    nodes.iter().map(index).collect()
}
