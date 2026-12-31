//! Properties that hold for each text and each instruction. The inputs come
//! from a fixed pseudo-random sequence, so each run has the same ones.

mod common;

use common::{amendment, base, date, document};
use weavon_current_engine::{
    Address, Consolidation, Document, Extent, Instruction, Occurrences, Operation, Outcome,
    Reference, Removal, Scope, Step, consolidate,
};

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 33).unwrap() % limit
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

const TEXTS: [&str; 7] = [
    include_str!("data/19-cfr-159.6.txt"),
    include_str!("data/19-cfr-174.13.txt"),
    include_str!("data/19-cfr-24.36.txt"),
    include_str!("data/13-cfr-107.1820.txt"),
    include_str!("data/7-cfr-1412.41.txt"),
    include_str!("data/7-cfr-1430.405.txt"),
    common::commercial::AGREEMENT,
];

fn reference(address: &Address) -> Option<Reference> {
    let mut scope = Scope::Body;
    let mut section = None;
    let mut paragraphs = Vec::new();
    for step in address.steps() {
        match step {
            Step::Part(label) if address.steps().len() == 1 => {
                return Some(Reference::Part(label.clone()));
            }
            Step::Part(label) => scope = Scope::Attachment(label.clone()),
            Step::Section(number) => section = Some(number.clone()),
            Step::Paragraph(label) => paragraphs.push(label.clone()),
            Step::Heading(_) | Step::Closing => return None,
        }
    }
    (section.is_some() || !paragraphs.is_empty()).then_some(Reference::Numbered {
        scope,
        section,
        paragraphs,
    })
}

fn random_operation(random: &mut Random, document: &Document) -> Option<Operation> {
    let nodes = &document.nodes()[1..];
    let node = random.pick(nodes);
    let other = random.pick(nodes);
    let target = reference(node.address())?;
    let text = document.text_of(node);
    let words: Vec<&str> = text.split(' ').collect();
    let from = random.below(words.len());
    let find = words[from..words.len().min(from + 1 + random.below(3))].join(" ");
    let label = &text[..text.find([' ', '\n']).unwrap_or(text.len())];
    let contents = [
        format!("{label} New text."),
        format!("{label} New text. (1) One.\n(2) Two."),
        document.text_of(other).to_owned(),
        text.to_owned(),
    ];
    let content = random.pick(&contents).clone();
    Some(match random.below(8) {
        0 => Operation::ReviseParagraph {
            target,
            extent: Extent::Whole,
            content,
        },
        1 => Operation::ReviseParagraph {
            target,
            extent: Extent::IntroductoryText,
            content,
        },
        2 => Operation::RemoveParagraph {
            target,
            removal: Removal::Delete,
        },
        3 => Operation::RemoveParagraph {
            target,
            removal: Removal::Reserve,
        },
        4 => Operation::RedesignateParagraph {
            from: target,
            to: reference(other.address())?,
        },
        5 => Operation::AddParagraph { target, content },
        6 => Operation::ReplaceExhibitOrSchedule { target, content },
        _ => Operation::ReplaceQuotedSpan {
            within: target,
            extent: Extent::Whole,
            find,
            replace: random
                .pick(&["", "new words", "(b) x", "\n(c) y"])
                .to_string(),
            occurrences: *random.pick(&[Occurrences::One, Occurrences::Each]),
        },
    })
}

#[test]
fn an_edit_is_exact_and_changes_nothing_else() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let (mut unique, mut asked, mut refused) = (0, 0, 0);
    for text in TEXTS {
        let mut current = document("base.txt", text);
        for _ in 0..150 {
            let Some(operation) = random_operation(&mut random, &current) else {
                continue;
            };
            let instruction = Instruction::new("random", "The clause.", operation.clone());
            let (rule, result) = run_with_quotes(&current, instruction);
            match &result {
                Consolidation::Complete {
                    document: after,
                    edits,
                } => {
                    unique += 1;
                    check_edit(&current, after, &edits[0].outcome, &rule);
                    if current.nodes().len() > 12 {
                        current = document("base.txt", after.text());
                    }
                }
                Consolidation::Blocked(resolutions) => match &resolutions[0].outcome {
                    Outcome::Ask { candidates, .. } => {
                        asked += 1;
                        for candidate in candidates {
                            let edit = Outcome::Unique(Box::new(candidate.edit.clone()));
                            let after = candidate.edit.op.apply(&current).unwrap();
                            check_edit(&current, &document("base.txt", &after), &edit, &rule);
                        }
                    }
                    Outcome::Refused(refusal) => {
                        refused += 1;
                        assert!(!refusal.message.is_empty());
                    }
                    Outcome::Unique(_) => panic!("a unique edit does not block"),
                },
            }
        }
    }
    assert!(
        unique > 200 && asked > 5 && refused > 200,
        "{unique} {asked} {refused}"
    );
}

fn run_with_quotes(current: &Document, instruction: Instruction) -> (Document, Consolidation) {
    let mut rule = amendment("rule.txt", "2026-02-01", vec![instruction]);
    if let Operation::ReplaceQuotedSpan { find, replace, .. } = &rule.instructions[0].operation {
        let clause = format!("Replace \"{find}\" with \"{replace}\".");
        let text = format!("{clause}\n");
        rule.instructions[0].clause = clause;
        rule.document = document("rule.txt", &text);
    }
    let baseline = base("base.txt", current.text());
    let amended = rule.document.clone();
    (amended, consolidate(&baseline, &[rule], date("2026-12-31")))
}

fn check_edit(before: &Document, after: &Document, outcome: &Outcome, rule: &Document) {
    let Outcome::Unique(edit) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(edit.op.apply(before).unwrap(), after.text());
    let target = edit.op.target().find_in(before).unwrap();
    let evidence = edit.target.at.find_in(before).unwrap();
    assert!(before.text_of(evidence).contains(&edit.target.quote));
    let clause = edit.clause.at.find_in(rule).unwrap();
    assert!(rule.text_of(clause).contains(&edit.clause.quote));
    let span = target.span();
    let (old, new) = (before.text(), after.text());
    assert!(
        new.starts_with(old[..span.start].trim_end()),
        "text before the block changed"
    );
    assert!(
        new.ends_with(old[span.end..].trim_start()),
        "text after the block changed"
    );
    assert!(
        edit.op.apply(after).is_err() || old == new,
        "an edit runs only once"
    );
}

#[test]
fn spans_nest_in_each_text() {
    let pieces = [
        "(a)",
        "(b)",
        "(i)",
        "(1)",
        "(A)",
        "(iv)",
        "(b)-(d) [Reserved]",
        "§ 1.1",
        "§",
        "1.",
        "2.3",
        "Section 4",
        "EXHIBIT A",
        "Schedule 1 -",
        "ARTICLE I",
        "Text",
        "é words.",
        "\u{2014}",
        "—(1)",
        "IN WITNESS WHEREOF",
        "* * *",
        "[***]",
        "Note:",
        "\u{201c}Term\u{201d}",
        "|",
        "\t",
        "(",
        ")",
        ".",
    ];
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    for _ in 0..1500 {
        let mut text = String::new();
        for _ in 0..random.below(40) {
            text.push_str(random.pick::<&str>(&pieces));
            text.push_str(random.pick::<&str>(&[" ", " ", "\n", "\r\n", "\n\n", ""]));
        }
        let document = document("random.txt", &text);
        let mut open: Vec<std::ops::Range<usize>> = Vec::new();
        let mut addresses = Vec::new();
        for (index, node) in document.nodes().iter().enumerate() {
            let span = node.span();
            assert!(text.get(span.clone()).is_some(), "{text:?}");
            assert_eq!(node.block(), index + 1);
            assert!(node.own_span().end <= span.end && node.own_span().start == span.start);
            open.retain(|outer| span.start >= outer.start && span.start < outer.end.max(1));
            assert!(open.iter().all(|outer| span.end <= outer.end), "{text:?}");
            open.push(span);
            addresses.push(node.address().to_string());
        }
        addresses.sort();
        let count = addresses.len();
        addresses.dedup();
        assert_eq!(addresses.len(), count, "{text:?}");
    }
}
