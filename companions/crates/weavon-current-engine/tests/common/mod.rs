//! Shared test documents and amendment clauses.
#![allow(dead_code, reason = "each test file uses a part of this module")]

pub(crate) mod commercial;
pub(crate) mod planted;
pub(crate) mod regulatory;

use weavon_current_engine::{
    Amendment, AmendmentNumber, Baseline, Consolidation, Date, Document, Effective, Extent,
    Instruction, Occurrences, Operation, Outcome, Reference, Removal, SourceId, consolidate,
};

pub(crate) fn document(name: &str, text: &str) -> Document {
    Document::new(SourceId::new(name).unwrap(), text.to_owned())
}

pub(crate) fn date(text: &str) -> Date {
    Date::new(text).unwrap()
}

pub(crate) fn at(reference: &str) -> Reference {
    Reference::parse(reference).unwrap()
}

pub(crate) fn base(name: &str, text: &str) -> Baseline {
    Baseline {
        document: document(name, text),
        text_date: None,
        applied_through: None,
    }
}

pub(crate) fn amendment(name: &str, effective: &str, instructions: Vec<Instruction>) -> Amendment {
    let mut text = String::new();
    for instruction in &instructions {
        text.push_str(&instruction.clause);
        text.push('\n');
        if let Some(content) = content_of(&instruction.operation) {
            text.push_str(content);
            text.push('\n');
        }
    }
    Amendment {
        document: document(name, &text),
        number: None,
        effective: Effective::On(date(effective)),
        cites: Vec::new(),
        instructions,
    }
}

pub(crate) fn numbered(number: u32, amendment: Amendment) -> Amendment {
    Amendment {
        number: AmendmentNumber::new(number),
        ..amendment
    }
}

fn content_of(operation: &Operation) -> Option<&str> {
    match operation {
        Operation::ReviseParagraph { content, .. }
        | Operation::AddParagraph { content, .. }
        | Operation::ReplaceExhibitOrSchedule { content, .. } => Some(content),
        _ => None,
    }
}

pub(crate) fn revise(clause: &str, target: &str, content: &str) -> Instruction {
    revise_part(clause, target, Extent::Whole, content)
}

pub(crate) fn revise_part(
    clause: &str,
    target: &str,
    extent: Extent,
    content: &str,
) -> Instruction {
    let operation = Operation::ReviseParagraph {
        target: at(target),
        extent,
        content: content.to_owned(),
    };
    Instruction::new(target, clause, operation)
}

pub(crate) fn add(clause: &str, target: &str, content: &str) -> Instruction {
    let operation = Operation::AddParagraph {
        target: at(target),
        content: content.to_owned(),
    };
    Instruction::new(target, clause, operation)
}

pub(crate) fn remove(clause: &str, target: &str, removal: Removal) -> Instruction {
    let operation = Operation::RemoveParagraph {
        target: at(target),
        removal,
    };
    Instruction::new(target, clause, operation)
}

pub(crate) fn redesignate(clause: &str, from: &str, to: &str) -> Instruction {
    let operation = Operation::RedesignateParagraph {
        from: at(from),
        to: at(to),
    };
    Instruction::new(from, clause, operation)
}

pub(crate) fn replace_attachment(clause: &str, target: &str, content: &str) -> Instruction {
    let operation = Operation::ReplaceExhibitOrSchedule {
        target: at(target),
        content: content.to_owned(),
    };
    Instruction::new(target, clause, operation)
}

pub(crate) fn quote(clause: &str, within: &str, find: &str, replace: &str) -> Instruction {
    quote_in(clause, at(within), Occurrences::One, find, replace)
}

pub(crate) fn quote_in(
    clause: &str,
    within: Reference,
    occurrences: Occurrences,
    find: &str,
    replace: &str,
) -> Instruction {
    let operation = Operation::ReplaceQuotedSpan {
        within,
        extent: Extent::Whole,
        find: find.to_owned(),
        replace: replace.to_owned(),
        occurrences,
    };
    Instruction::new("quote", clause, operation)
}

pub(crate) fn chosen(instruction: Instruction, choice: &str) -> Instruction {
    Instruction {
        choice: Some(choice.to_owned()),
        ..instruction
    }
}

pub(crate) fn run(text: &str, instructions: Vec<Instruction>) -> Consolidation {
    let amendments = [amendment("amendment.txt", "2026-02-01", instructions)];
    consolidate(&base("base.txt", text), &amendments, date("2026-12-31"))
}

pub(crate) fn text_of(result: &Consolidation) -> &str {
    match result {
        Consolidation::Complete { document, .. } => document.text(),
        Consolidation::Blocked(_) => panic!("{}", outline(result).join("\n")),
    }
}

pub(crate) fn outline(result: &Consolidation) -> Vec<String> {
    let line = |outcome: &Outcome| match outcome {
        Outcome::Unique(_) => "unique".to_owned(),
        Outcome::Refused(refusal) => refusal.to_string(),
        Outcome::Ask { candidates, .. } => {
            let ids: Vec<&str> = candidates.iter().map(|c| c.id.as_str()).collect();
            format!("ask {}", ids.join(", "))
        }
    };
    let resolutions = result.resolutions().iter();
    resolutions
        .map(|resolution| line(&resolution.outcome))
        .collect()
}

pub(crate) fn refusal(result: &Consolidation) -> String {
    match &outline(result)[..] {
        [one] => one.clone(),
        lines => panic!("one refusal expected, got {lines:?}"),
    }
}
