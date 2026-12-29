use std::ops::Range;

use super::temporal::{self, When};
use super::vault::{Attribute, FamilyRole};
use super::{Widget, WidgetKind};
use crate::date::CivilDate;
use crate::names::{QuoteExcerpt, RuleId};
use crate::text::{find, has, split_words};

const TOOLTIP: RuleId = RuleId::known("fill.acroform_tooltip_exact");
const FIELD_NAME: RuleId = RuleId::known("fill.acroform_name_exact");
const NEARBY: RuleId = RuleId::known("fill.acroform_nearby_label");

#[derive(Debug)]
pub(super) struct Label {
    pub(super) attribute: Attribute,
    pub(super) quote: QuoteExcerpt,
    pub(super) rule: RuleId,
    pub(super) role: Option<FamilyRole>,
    names_person: bool,
    pub(super) when: When,
    pub(super) doubt: Option<&'static str>,
}

struct AttributeRule {
    attribute: Attribute,
    phrases: &'static [&'static str],
    not_in_label: &'static [&'static str],
    not_in_context: &'static [&'static str],
}

const EMPLOYER: &[&str] = &["employer"];

const ATTRIBUTES: &[AttributeRule] = &[
    AttributeRule {
        attribute: Attribute::TaxId,
        phrases: &[
            "social security number",
            "ssn",
            "s s n",
            "taxpayer identification number",
            "tin",
        ],
        not_in_label: &[],
        not_in_context: &[],
    },
    AttributeRule {
        attribute: Attribute::DateOfBirth,
        phrases: &["date of birth", "birth date", "birthdate", "dob"],
        not_in_label: &[],
        not_in_context: &[],
    },
    AttributeRule {
        attribute: Attribute::Email,
        phrases: &["home? email address?", "home? e mail address?"],
        not_in_label: &[],
        not_in_context: EMPLOYER,
    },
    AttributeRule {
        attribute: Attribute::Phone,
        phrases: &["daytime|home|cell|mobile? telephone|phone number|no?"],
        not_in_label: &[],
        not_in_context: EMPLOYER,
    },
    AttributeRule {
        attribute: Attribute::ZipCode,
        phrases: &["zip 4? code? 4?", "postal code"],
        not_in_label: &[],
        not_in_context: EMPLOYER,
    },
    AttributeRule {
        attribute: Attribute::City,
        phrases: &[
            "^ current|prior|previous|mailing|home? or? city town? $",
            "^ city or town $",
            "^ permanent address city $",
            "enter city here",
        ],
        not_in_label: &[],
        not_in_context: &["court|employer|business|preparer|witness|agency|birth"],
    },
    AttributeRule {
        attribute: Attribute::State,
        phrases: &[
            "^ current|prior|previous|mailing|home? state $",
            "^ permanent address state $",
            "enter state here",
            "enter state as a two letter",
            "state 2 letter abbr|abbreviation",
        ],
        not_in_label: &[],
        not_in_context: EMPLOYER,
    },
    AttributeRule {
        attribute: Attribute::StreetAddress,
        phrases: &[
            "street address",
            "number and street",
            "mailing? address line 1",
        ],
        not_in_label: &[],
        not_in_context: EMPLOYER,
    },
    AttributeRule {
        attribute: Attribute::Address,
        phrases: &[
            "current|present|prior|previous|former|home|mailing|residential? address",
            "permanent residence address",
        ],
        not_in_label: &["email", "e mail"],
        not_in_context: EMPLOYER,
    },
    AttributeRule {
        attribute: Attribute::EmployerId,
        phrases: &["employer identification number", "employer? ein"],
        not_in_label: &[],
        not_in_context: &[],
    },
    AttributeRule {
        attribute: Attribute::Employer,
        phrases: &[
            "^ current|prior|previous|former? employer name $",
            "^ name of employer $",
            "^ current|previous employer $",
            "^ # employer name? $",
        ],
        not_in_label: &[],
        not_in_context: &[],
    },
    AttributeRule {
        attribute: Attribute::Occupation,
        phrases: &[
            "^ your|applicant? occupation $",
            "^ your|applicant? job title $",
        ],
        not_in_label: &[],
        not_in_context: &[],
    },
    AttributeRule {
        attribute: Attribute::FullName,
        phrases: &[
            "full legal? name",
            "first middle last name",
            "applicant|taxpayer|employee|your full? name",
            "^ name 1? $",
        ],
        not_in_label: &[],
        not_in_context: &[
            "employer|business|company|firm|organization|bank|court|clerk|judge|document|agency\
             |plan|spouse|preparer|dependent",
        ],
    },
    AttributeRule {
        attribute: Attribute::FirstName,
        phrases: &["first name", "given name"],
        not_in_label: &["last name"],
        not_in_context: &[],
    },
    AttributeRule {
        attribute: Attribute::LastName,
        phrases: &["last name", "surname", "family name"],
        not_in_label: &["first name"],
        not_in_context: &[],
    },
];

const FAMILY_ROLES: &[(&str, FamilyRole)] = &[
    ("^ father", FamilyRole::Father),
    ("^ mother", FamilyRole::Mother),
    ("^ parent", FamilyRole::Parent),
    ("^ son", FamilyRole::Son),
    ("^ daughter", FamilyRole::Daughter),
    ("^ child", FamilyRole::Child),
    ("^ dependent", FamilyRole::Dependent),
];

const OPAQUE_NAMES: &[&str] = &[
    "^ topmost subform",
    "^ form|page|text|field|f|c|p #",
    "^ text|check field|box",
    "^ undefined|untitled",
];

const NOT_THE_SUBJECT: &[&str] = &[
    "spouse|husband|wife|widow|widower|partner|fiance",
    "father|mother|parent|son|daughter|child|children|dependent|sibling|brother|sister",
    "grandfather|grandmother|grandparent|grandchild|grandchildren|uncle|aunt|cousin|nephew|niece",
    "stepfather|stepmother|stepparent|stepson|stepdaughter|stepchild|stepchildren|relative",
    "joint filer",
    "co debtor|applicant|borrower|signer|tenant|owner",
    "codebtor|coapplicant|coborrower|cosigner|cotenant|coowner",
    "preparer|ptin|attorney|lawyer|counsel|representative|agent|proxy",
    "judge|clerk|court|judicial|magistrate|officer|server",
    "physician|doctor|provider|practitioner|clinician",
    "health care",
    "hospital|facility|facilities|nursing|snf|clinic|practice",
    "medical record",
    "disregarded entity",
    "branch|intermediary|foreign address",
    "payer|payee|recipient|vendor|contractor|insurer|carrier",
    "plan sponsor",
    "school|university|college|institution|agency|agencies|department",
    "landlord|lessor|lender|creditor|bank|partnership|corporation",
    "supervisor|manager|official|custodian|guardian|beneficiary|beneficiaries|trustee|annuitant",
    "military|family|household member",
    "next of kin",
    "patient|decedent|deceased",
    "third party",
    "duty station",
    "firm|organization|office|business",
    "where you worked",
    "debtor|applicant|borrower|taxpayer|owner|member|claimant 2|two|3|three",
    "of the person",
    "other taxpayer",
    "another|second social",
    "additional contact",
    "changed last",
    "printed incorrectly",
    "corrected date",
    "relationship|reference|document|plaintiff|defendant",
    "contact person",
    "emergency contact",
    "form|file|case name",
    "if different",
    "other than applicant",
];

const PARTS_OR_PAIRS_OF_VALUES: &[&str] = &[
    "first|next|last|middle # digit|character",
    "area code",
    "extension|ext|suffix",
    "middle name|initial",
    "m i",
    "apt only",
    "unit number",
    "line 2",
    "suite room",
    "room apt",
    "row # of #",
    "dob mm|dd|yyyy",
    "ssn|phone|tin 1|2|3 $",
    "last first",
    "month|year|day only",
    "name and? address",
    "city or? town? state",
    "include postal code",
    "foreign province",
];

const INSTRUCTIONS: &[&str] = &[
    "see instruction",
    "you cannot",
    "complete part",
    "check this box",
    "if more than",
    "if yes",
    "furnish the",
    "provide the name and address",
    "separately mfs",
    "checked the hoh",
    "restricted distributor",
    "get the ein",
    "ein from",
    "allocation start month",
    "tax exempt interest",
    "if an individual",
    "if the employee used",
    "has used an additional",
];

const NEUTRAL: &[&str] = &[
    "your|my|applicant|taxpayer|employee",
    "enter|type|print|input|please|here",
    "the|a|an|of|in|on|at|as|for|from|to|and|or|with",
    "section|part|item|number|no|line|schedule|step",
    "information|identifying|identification|personal",
    "home|mailing|street|legal|full|daytime",
    "digit|letter|abbreviation|month|day|year|one|two|three|four|five|nine",
    "mm|dd|yy|yyyy",
    "optional|if|applicable|including|include",
    "apt|suite|unit|box|po|rfd|urb|route",
    "# digit|letter",
    "section|part|item|number|no|line|schedule|step #",
    "^ #",
];

struct Column {
    names: &'static [&'static str],
    attributes: &'static [Attribute],
}

const COLUMNS: &[Column] = &[
    Column {
        names: &["state"],
        attributes: &[Attribute::State],
    },
    Column {
        names: &["city"],
        attributes: &[Attribute::City],
    },
    Column {
        names: &["zip", "postal code"],
        attributes: &[Attribute::ZipCode],
    },
    Column {
        names: &["country|province"],
        attributes: &[],
    },
    Column {
        names: &["ssn", "social security"],
        attributes: &[Attribute::TaxId],
    },
    Column {
        names: &["ein"],
        attributes: &[Attribute::EmployerId],
    },
    Column {
        names: &["phone|telephone"],
        attributes: &[Attribute::Phone],
    },
    Column {
        names: &["email", "e mail"],
        attributes: &[Attribute::Email],
    },
    Column {
        names: &["address", "street"],
        attributes: &[Attribute::Address, Attribute::StreetAddress],
    },
    Column {
        names: &["name"],
        attributes: &[
            Attribute::FullName,
            Attribute::FirstName,
            Attribute::LastName,
            Attribute::Employer,
        ],
    },
];

const SUBJECT: &[&str] = &["your|my|applicant|taxpayer|employee"];

const NEARBY_LIMIT: usize = 75;

pub(super) fn read_form(form: &[Widget], today: CivilDate) -> Vec<Result<Label, String>> {
    let mut labels: Vec<_> = form.iter().map(|widget| read(widget, today)).collect();
    let asked: Vec<(Attribute, When)> = labels
        .iter()
        .flatten()
        .map(|label| (label.attribute, label.when))
        .collect();
    let mut part = Part::AboutSubject;
    for (widget, label) in form.iter().zip(&mut labels) {
        part = part_named_by(widget).unwrap_or(part);
        let Ok(label) = label else { continue };
        if label.names_person || label.doubt.is_some() {
            continue;
        }
        let same = |asked: &&(Attribute, When)| **asked == (label.attribute, label.when);
        label.doubt = if part == Part::AboutOther {
            Some("The field is in a part of the form that is not about its subject")
        } else if asked.iter().filter(same).count() > 1 {
            Some("More than one field asks for this, and the label does not say for whom")
        } else {
            None
        };
    }
    labels
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    AboutSubject,
    AboutOther,
}

fn part_named_by(widget: &Widget) -> Option<Part> {
    let own = [&widget.tooltip, &widget.field_name].map(|text| split_words(text));
    let nearby = [&widget.nearby_above, &widget.nearby_left].map(|text| split_words(text));
    let mut all = own.iter().chain(&nearby);
    if all.any(|words| has(NOT_THE_SUBJECT, words)) {
        return Some(Part::AboutOther);
    }
    let names_subject = own.iter().any(|words| has(SUBJECT, words));
    names_subject.then_some(Part::AboutSubject)
}

fn read(widget: &Widget, today: CivilDate) -> Result<Label, String> {
    let name_words = split_words(&widget.field_name);
    let name_is_opaque = has(OPAQUE_NAMES, &name_words);
    let nearby = format!("{} {}", widget.nearby_above, widget.nearby_left);
    let (text, rule) = if !widget.tooltip.trim().is_empty() {
        (widget.tooltip.trim(), TOOLTIP)
    } else if !name_words.is_empty() && !name_is_opaque {
        (widget.field_name.trim(), FIELD_NAME)
    } else {
        (nearby.trim(), NEARBY)
    };
    let is_nearby = rule == NEARBY;
    let quote = QuoteExcerpt::first_of(text).ok_or("The field has no label")?;
    let words = temporal::without_revision(split_words(text));
    let nearby_words = split_words(&nearby);

    if !matches!(
        widget.kind,
        WidgetKind::Text | WidgetKind::Date | WidgetKind::Choice
    ) {
        return Err("No fact answers a checkbox or a radio button".into());
    }
    if text.contains(". . .") || has(INSTRUCTIONS, &words) {
        return Err("The label is an instruction".into());
    }
    if is_nearby
        && (text.chars().count() > NEARBY_LIMIT
            || text.contains('$')
            || text.ends_with(['\u{2013}', '-', ':']))
    {
        return Err("The nearby text is not a complete label".into());
    }
    if has(PARTS_OR_PAIRS_OF_VALUES, &words) {
        return Err("The label asks for a part of a value or for two values".into());
    }

    let attribute_rule = matching_attribute(widget, &words, &name_words, &nearby_words)?;
    let spans = find(attribute_rule.phrases, &words);
    let role = family_role(&words, &spans);
    let subject_words = &words[usize::from(role.is_some())..];
    let named_by_field = has(NOT_THE_SUBJECT, &name_words);
    if has(NOT_THE_SUBJECT, subject_words) || (named_by_field && role.is_none()) {
        return Err("The label does not ask about the subject of the form".into());
    }
    if rule != TOOLTIP && has(NOT_THE_SUBJECT, &nearby_words) {
        return Err("The text near the field is not about the subject of the form".into());
    }
    if is_nearby && names_two_columns(&words, attribute_rule.attribute) {
        return Err("The nearby text belongs to more than one field".into());
    }

    let mut known = vec![false; words.len()];
    if role.is_some() {
        known[0] = true;
    }
    let (when, time_words) = temporal::read(&words, widget.form_year, today);
    let neutral_words = find(NEUTRAL, &words);
    for index in [spans, neutral_words, time_words]
        .into_iter()
        .flatten()
        .flatten()
    {
        known[index] = true;
    }
    let all_known = known
        .iter()
        .zip(&words)
        .all(|(known, word)| *known || is_single_letter(word));
    let doubt = if is_nearby {
        Some("The label is text near the field and not a name of the field")
    } else if !all_known {
        Some("The label has words that the binder does not know")
    } else if attribute_rule.attribute == Attribute::EmployerId && !has(&["employer ein"], &words) {
        Some("The label does not say whose identification number it asks for")
    } else if has(NOT_THE_SUBJECT, &nearby_words) {
        Some("The text near the field is not about the subject of the form")
    } else if names_other_column(&nearby_words, attribute_rule.attribute)
        || !name_is_opaque && names_other_column(&name_words, attribute_rule.attribute)
    {
        Some("The label and the text of the field ask for different facts")
    } else {
        None
    };
    Ok(Label {
        attribute: attribute_rule.attribute,
        quote,
        rule,
        role,
        names_person: role.is_some() || has(SUBJECT, &words),
        when,
        doubt,
    })
}

fn is_single_letter(word: &str) -> bool {
    word.len() == 1 && word.bytes().all(|b| b.is_ascii_lowercase())
}

fn family_role(words: &[String], spans: &[Range<usize>]) -> Option<FamilyRole> {
    let asks_directly = spans.iter().any(|span| span.start == 1);
    let (_, role) = FAMILY_ROLES
        .iter()
        .find(|(phrase, _)| asks_directly && has(&[phrase], words))?;
    Some(*role)
}

fn names_two_columns(words: &[String], attribute: Attribute) -> bool {
    let columns = COLUMNS.iter().filter(|column| has(column.names, words));
    let is_address = matches!(attribute, Attribute::Address | Attribute::StreetAddress);
    columns.count() > 1 && !(is_address && has(&["^ current? street? address"], words))
}

fn names_other_column(words: &[String], attribute: Attribute) -> bool {
    let mut columns = COLUMNS
        .iter()
        .filter(|column| has(column.names, words))
        .peekable();
    columns.peek().is_some() && columns.all(|column| !column.attributes.contains(&attribute))
}

fn matching_attribute(
    widget: &Widget,
    words: &[String],
    name_words: &[String],
    nearby_words: &[String],
) -> Result<&'static AttributeRule, String> {
    let label_words = split_words(&widget.tooltip);
    let context = [&label_words, name_words, nearby_words];
    let mut found: Vec<&AttributeRule> = ATTRIBUTES
        .iter()
        .filter(|rule| {
            let takes_kind = match widget.kind {
                WidgetKind::Date => rule.attribute == Attribute::DateOfBirth,
                WidgetKind::Choice => rule.attribute == Attribute::State,
                _ => true,
            };
            takes_kind
                && has(rule.phrases, words)
                && !has(rule.not_in_label, words)
                && !context.iter().any(|words| has(rule.not_in_context, words))
        })
        .collect();
    let has_attribute =
        |found: &[&AttributeRule], wanted| found.iter().any(|rule| rule.attribute == wanted);
    let one_line_of_address = has_attribute(&found, Attribute::StreetAddress)
        || has(
            &[
                "permanent address city|state|zip",
                "home mailing address enter city|state|zip",
            ],
            words,
        );
    if one_line_of_address {
        found.retain(|rule| rule.attribute != Attribute::Address);
    }
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err("The label does not ask for a fact that the answer folder can have".into()),
        several => {
            let nouns: Vec<&str> = several.iter().map(|rule| rule.attribute.noun()).collect();
            Err(format!(
                "The label asks for more than one fact: {}",
                nouns.join(", ")
            ))
        }
    }
}
