//! Real amendments from the Federal Register, with the CFR text of the day
//! before and of the day on which they are in force.

use weavon_current_engine::{
    Consolidation, Document, Extent, Instruction, Occurrences, Operation, Reference, Removal,
};

use super::{at, base, chosen, date, document, quote_in, redesignate, remove};
use weavon_current_engine::{Amendment, Effective, consolidate};

pub(crate) struct Rule {
    pub(crate) section: &'static str,
    pub(crate) before: &'static str,
    rule: &'static str,
    pub(crate) after: &'static str,
    instructions: fn(&NewText) -> Vec<Instruction>,
}

pub(crate) struct NewText(Document);

impl NewText {
    fn of(&self, target: &Reference, extent: Extent) -> String {
        let found = self.0.find(target);
        let [node] = found[..] else {
            panic!("the rule prints {target} {} times", found.len());
        };
        let text = match extent {
            Extent::Whole => self.0.text_of(node),
            Extent::IntroductoryText => &self.0.text()[node.own_span()],
            Extent::Heading => self.0.text_of(node).lines().next().unwrap(),
        };
        text.trim_end_matches(['*', ' ', '\n']).to_owned()
    }

    fn revise(&self, clause: &str, target: &str, extent: Extent) -> Instruction {
        let target = at(target);
        let content = self.of(&target, extent);
        let id = format!("revise {target}");
        let operation = Operation::ReviseParagraph {
            target,
            extent,
            content,
        };
        Instruction::new(&id, clause, operation)
    }

    fn add(&self, clause: &str, target: &str) -> Instruction {
        let target = at(target);
        let content = self.of(&target, Extent::Whole);
        Instruction::new(
            &format!("add {target}"),
            clause,
            Operation::AddParagraph { target, content },
        )
    }
}

fn quoted(clause: &str, within: &str, find: &str, replace: &str) -> Instruction {
    quote_in(clause, at(within), Occurrences::One, find, replace)
}

fn quoted_in_introduction(clause: &str, within: &str, find: &str, replace: &str) -> Instruction {
    let operation = Operation::ReplaceQuotedSpan {
        within: at(within),
        extent: Extent::IntroductoryText,
        find: find.to_owned(),
        replace: replace.to_owned(),
        occurrences: Occurrences::One,
    };
    Instruction::new(within, clause, operation)
}

fn delete(clause: &str, target: &str) -> Instruction {
    remove(clause, target, Removal::Delete)
}

macro_rules! rule {
    ($name:literal, $instructions:expr) => {
        Rule {
            section: $name,
            before: include_str!(concat!("../data/", $name, ".txt")),
            rule: include_str!(concat!("../data/amended/", $name, ".rule.txt")),
            after: include_str!(concat!("../data/amended/", $name, ".after.txt")),
            instructions: $instructions,
        }
    };
}

pub(crate) const RULES: [Rule; 10] = [
    rule!("19-cfr-159.6", |_| vec![
        quoted(
            "In paragraph (c), remove the words “refund checks” and add in their place the word “refunds”",
            "paragraph (c)",
            "refund checks",
            "refunds",
        ),
        quoted(
            "In paragraph (d), remove the words “refund check” and add in their place the words “a refund”.",
            "paragraph (d)",
            "refund check",
            "a refund",
        ),
    ]),
    rule!("7-cfr-718.204", |_| vec![quoted(
        "remove the word “calendar” and add the word “fiscal” in its place.",
        "paragraph (b)",
        "calendar",
        "fiscal",
    )]),
    rule!("7-cfr-1412.26", |_| vec![quoted(
        "remove “2023” and add “2031” in its place.",
        "paragraph (a)",
        "2023",
        "2031",
    )]),
    rule!("7-cfr-1412.61", |_| vec![quoted(
        "remove “part 1403 of this chapter” and add “part 3 of this title” in its place.",
        "§ 1412.61",
        "part 1403 of this chapter",
        "part 3 of this title",
    )]),
    rule!("19-cfr-141.61", |new| {
        let clause = "Revise § 141.61(d)(1) through (3) to read as follows:";
        ["(d)(1)", "(d)(2)", "(d)(3)"]
            .map(|path| new.revise(clause, &format!("paragraph {path}"), Extent::Whole))
            .into()
    }),
    rule!("13-cfr-107.300", |new| vec![new.revise(
        "by revising paragraph (a) to read as follows:",
        "paragraph (a)",
        Extent::Whole,
    )]),
    rule!("13-cfr-107.830", |new| {
        let moves = "Redesignating paragraphs (b) through (c) as paragraphs (c) through (d); and";
        vec![
            new.revise(
                "Revising the section heading;",
                "§ 107.830",
                Extent::Heading,
            ),
            new.revise("Revising paragraph (a);", "paragraph (a)", Extent::Whole),
            redesignate(moves, "paragraph (c)", "paragraph (d)"),
            redesignate(moves, "paragraph (b)", "paragraph (c)"),
            new.add(
                "Adding a new paragraph (b) to read as follows:",
                "paragraph (b)",
            ),
        ]
    }),
    rule!("15-cfr-971.802", |new| {
        let removal = "Removing paragraphs (b) through (e); and";
        let moves = "Redesignating paragraphs (f) and (g) as paragraphs (b) and (c).";
        vec![
            new.revise("Revising paragraph (a);", "paragraph (a)", Extent::Whole),
            delete(removal, "paragraph (b)"),
            delete(removal, "paragraph (c)"),
            delete(removal, "paragraph (d)"),
            delete(removal, "paragraph (e)"),
            redesignate(moves, "paragraph (f)", "paragraph (b)"),
            redesignate(moves, "paragraph (g)", "paragraph (c)"),
        ]
    }),
    rule!("38-cfr-3.402", |new| vec![chosen(
        new.add(
            "by adding paragraph (d) to read as follows:",
            "paragraph (d)"
        ),
        AFTER_THE_PARAGRAPH,
    )]),
    rule!("7-cfr-1430.405", |new| {
        let removal = "Remove paragraphs (a)(3) and (4), and (b);";
        let first_moves = "Redesignate paragraphs (c) and (d) as paragraphs (b) and (c);";
        let moves = "Redesignate paragraphs (f) through (h) as paragraphs (d) through (f);";
        let both = "In newly redesignated paragraphs (d)(1) and (d)(2), remove the words “and or adjusted base production history”;";
        vec![
            new.revise(
                "Revise paragraph (a) introductory text;",
                "paragraph (a)",
                Extent::IntroductoryText,
            ),
            quoted(
                "In paragraph (a)(2), remove the words “or 2019 milk marketings”;",
                "paragraph (a)(2)",
                "or 2019 milk marketings",
                "",
            ),
            delete(removal, "paragraph (a)(3)"),
            delete(removal, "paragraph (a)(4)"),
            delete(removal, "paragraph (b)"),
            redesignate(first_moves, "paragraph (c)", "paragraph (b)"),
            redesignate(first_moves, "paragraph (d)", "paragraph (c)"),
            new.revise(
                "Revise newly redesignated paragraph (b) introductory text;",
                "paragraph (b)",
                Extent::IntroductoryText,
            ),
            delete("Remove paragraph (e);", "paragraph (e)"),
            redesignate(moves, "paragraph (f)", "paragraph (d)"),
            redesignate(moves, "paragraph (g)", "paragraph (e)"),
            redesignate(moves, "paragraph (h)", "paragraph (f)"),
            quoted_in_introduction(
                "In newly redesignated paragraph (d) introductory text, remove the words “or adjusted base production history”;",
                "paragraph (d)",
                "or adjusted base production history",
                "",
            ),
            quoted(
                both,
                "paragraph (d)(1)",
                "and or adjusted base production history",
                "",
            ),
            quoted(
                both,
                "paragraph (d)(2)",
                "and or adjusted base production history",
                "",
            ),
            quoted(
                "In newly redesignated paragraph (e), remove the words “and adjusted base production history”;",
                "paragraph (e)",
                "and adjusted base production history",
                "",
            ),
            quoted(
                "In newly redesignated paragraph (f), remove “5 million” and add “6 million” in its place;",
                "paragraph (f)",
                "5 million",
                "6 million",
            ),
            new.revise(
                "Revise paragraph (f)(1).",
                "paragraph (f)(1)",
                Extent::Whole,
            ),
        ]
    }),
];

/// The answer to the question that the authority citation after 38 CFR
/// 3.402(c) raises. The eCFR has the new paragraph before the citation.
pub(crate) const AFTER_THE_PARAGRAPH: &str =
    "3.402(d) after 3.402(c), without the uncertain text at its end";

impl Rule {
    pub(crate) fn run(&self, keep_choices: bool) -> Consolidation {
        let new_text = self.rule.split_once('\n').map_or("", |(_, text)| text);
        let mut instructions = (self.instructions)(&NewText(document("new.txt", new_text)));
        for instruction in &mut instructions {
            instruction.choice.take_if(|_| !keep_choices);
        }
        let on = date("2026-02-01");
        let amendment = Amendment {
            document: document("rule.txt", self.rule),
            number: None,
            effective: Effective::On(on),
            cites: Vec::new(),
            instructions,
        };
        let baseline = base(&format!("{}.txt", self.section), self.before);
        consolidate(&baseline, &[amendment], on)
    }
}
