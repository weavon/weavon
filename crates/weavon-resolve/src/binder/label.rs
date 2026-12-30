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

fn attr_from_code(code: &str) -> Option<Attribute> {
    Some(match code {
        "T" => Attribute::TaxId,
        "D" => Attribute::DateOfBirth,
        "M" => Attribute::Email,
        "P" => Attribute::Phone,
        "Z" => Attribute::ZipCode,
        "C" => Attribute::City,
        "S" => Attribute::State,
        "R" => Attribute::StreetAddress,
        "A" => Attribute::Address,
        "I" => Attribute::EmployerId,
        "E" => Attribute::Employer,
        "O" => Attribute::Occupation,
        "N" => Attribute::FullName,
        "F" => Attribute::FirstName,
        "L" => Attribute::LastName,
        _ => return None,
    })
}

/// Packed attribute rules: records separated by `\x1e`, fields by `\x1f`
/// (`code\x1fphrases\x1fnot_in_label\x1fnot_in_context`).
const ATTRIBUTES_DATA: &str = "\
T\x1fsocial security number\nssn\ns s n\ntaxpayer identification number\ntin\x1f\x1f\x1e\
D\x1fdate of birth\nbirth date\nbirthdate\ndob\x1f\x1f\x1e\
M\x1fhome? email address?\nhome? e mail address?\x1f\x1femployer\x1e\
P\x1fdaytime|home|cell|mobile? telephone|phone number|no?\x1f\x1femployer\x1e\
Z\x1fzip 4? code? 4?\npostal code\x1f\x1femployer\x1e\
C\x1f^ current|prior|previous|mailing|home? or? city town? $\n^ city or town $\n^ permanent address city $\nenter city here\x1f\x1fcourt|employer|business|preparer|witness|agency|birth\x1e\
S\x1f^ current|prior|previous|mailing|home? state $\n^ permanent address state $\nenter state here\nenter state as a two letter\nstate 2 letter abbr|abbreviation\x1f\x1femployer\x1e\
R\x1fstreet address\nnumber and street\nmailing? address line 1\x1f\x1femployer\x1e\
A\x1fcurrent|present|prior|previous|former|home|mailing|residential? address\npermanent residence address\x1femail\ne mail\x1femployer\x1e\
I\x1femployer identification number\nemployer? ein\x1f\x1f\x1e\
E\x1f^ current|prior|previous|former? employer name $\n^ name of employer $\n^ current|previous employer $\n^ # employer name? $\x1f\x1f\x1e\
O\x1f^ your|applicant? occupation $\n^ your|applicant? job title $\x1f\x1f\x1e\
N\x1ffull legal? name\nfirst middle last name\napplicant|taxpayer|employee|your full? name\n^ name 1? $\x1f\x1femployer|business|company|firm|organization|bank|court|clerk|judge|document|agency|plan|spouse|preparer|dependent\x1e\
F\x1ffirst name\ngiven name\x1flast name\x1f\x1e\
L\x1flast name\nsurname\nfamily name\x1ffirst name\x1f";

const FAMILY_ROLES_DATA: &str =
    "^ father:0|^ mother:1|^ parent:2|^ son:3|^ daughter:4|^ child:5|^ dependent:6";

const OPAQUE_NAMES: &str = "\
^ topmost subform
^ form|page|text|field|f|c|p #
^ text|check field|box
^ undefined|untitled";

const NOT_THE_SUBJECT: &str = "\
spouse|husband|wife|widow|widower|partner|fiance
father|mother|parent|son|daughter|child|children|dependent|sibling|brother|sister
grandfather|grandmother|grandparent|grandchild|grandchildren|uncle|aunt|cousin|nephew|niece
stepfather|stepmother|stepparent|stepson|stepdaughter|stepchild|stepchildren|relative
joint filer
co debtor|applicant|borrower|signer|tenant|owner
codebtor|coapplicant|coborrower|cosigner|cotenant|coowner
preparer|ptin|attorney|lawyer|counsel|representative|agent|proxy
judge|clerk|court|judicial|magistrate|officer|server
physician|doctor|provider|practitioner|clinician
health care
hospital|facility|facilities|nursing|snf|clinic|practice
medical record
disregarded entity
branch|intermediary|foreign address
payer|payee|recipient|vendor|contractor|insurer|carrier
plan sponsor
school|university|college|institution|agency|agencies|department
landlord|lessor|lender|creditor|bank|partnership|corporation
supervisor|manager|official|custodian|guardian|beneficiary|beneficiaries|trustee|annuitant
military|family|household member
next of kin
patient|decedent|deceased
third party
duty station
firm|organization|office|business
where you worked
debtor|applicant|borrower|taxpayer|owner|member|claimant 2|two|3|three
of the person
other taxpayer
another|second social
additional contact
changed last
printed incorrectly
corrected date
relationship|reference|document|plaintiff|defendant
contact person
emergency contact
form|file|case name
if different
other than applicant";

const PARTS_OR_PAIRS_OF_VALUES: &str = "\
first|next|last|middle # digit|character
area code
extension|ext|suffix
middle name|initial
m i
apt only
unit number
line 2
suite room
room apt
row # of #
dob mm|dd|yyyy
ssn|phone|tin 1|2|3 $
last first
month|year|day only
name and? address
city or? town? state
include postal code
foreign province";

const INSTRUCTIONS: &str = "\
see instruction
you cannot
complete part
check this box
if more than
if yes
furnish the
provide the name and address
separately mfs
checked the hoh
restricted distributor
get the ein
ein from
allocation start month
tax exempt interest
if an individual
if the employee used
has used an additional";

const NEUTRAL: &str = "\
your|my|applicant|taxpayer|employee
enter|type|print|input|please|here
the|a|an|of|in|on|at|as|for|from|to|and|or|with
section|part|item|number|no|line|schedule|step
information|identifying|identification|personal
home|mailing|street|legal|full|daytime
digit|letter|abbreviation|month|day|year|one|two|three|four|five|nine
mm|dd|yy|yyyy
optional|if|applicable|including|include
apt|suite|unit|box|po|rfd|urb|route
# digit|letter
section|part|item|number|no|line|schedule|step #
^ #";

/// Packed columns: records separated by `\x1e`, fields by `\x1f` (`names\x1fcodes`).
const COLUMNS_DATA: &str = "\
state\x1fS\x1e\
city\x1fC\x1e\
zip\npostal code\x1fZ\x1e\
country|province\x1f\x1e\
ssn\nsocial security\x1fT\x1e\
ein\x1fI\x1e\
phone|telephone\x1fP\x1e\
email\ne mail\x1fM\x1e\
address\nstreet\x1fAR\x1e\
name\x1fNFLE";

fn column_has_attribute(codes: &str, attribute: Attribute) -> bool {
    codes
        .as_bytes()
        .iter()
        .filter_map(|b| std::str::from_utf8(std::slice::from_ref(b)).ok())
        .filter_map(attr_from_code)
        .any(|a| a == attribute)
}

const SUBJECT: &str = "your|my|applicant|taxpayer|employee";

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

    let (attribute, phrases) = matching_attribute(widget, &words, &name_words, &nearby_words)?;
    let spans = find(phrases, &words);
    let role = family_role(&words, &spans);
    let subject_words = &words[usize::from(role.is_some())..];
    let named_by_field = has(NOT_THE_SUBJECT, &name_words);
    if has(NOT_THE_SUBJECT, subject_words) || (named_by_field && role.is_none()) {
        return Err("The label does not ask about the subject of the form".into());
    }
    if rule != TOOLTIP && has(NOT_THE_SUBJECT, &nearby_words) {
        return Err("The text near the field is not about the subject of the form".into());
    }
    if is_nearby && names_two_columns(&words, attribute) {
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
    } else if attribute == Attribute::EmployerId && !has("employer ein", &words) {
        Some("The label does not say whose identification number it asks for")
    } else if has(NOT_THE_SUBJECT, &nearby_words) {
        Some("The text near the field is not about the subject of the form")
    } else if names_other_column(&nearby_words, attribute)
        || !name_is_opaque && names_other_column(&name_words, attribute)
    {
        Some("The label and the text of the field ask for different facts")
    } else {
        None
    };
    Ok(Label {
        attribute,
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
    if !asks_directly {
        return None;
    }
    for entry in FAMILY_ROLES_DATA.split('|') {
        let Some((phrase, tag)) = entry.split_once(':') else {
            continue;
        };
        if has(phrase, words) {
            return Some(match tag {
                "0" => FamilyRole::Father,
                "1" => FamilyRole::Mother,
                "2" => FamilyRole::Parent,
                "3" => FamilyRole::Son,
                "4" => FamilyRole::Daughter,
                "5" => FamilyRole::Child,
                _ => FamilyRole::Dependent,
            });
        }
    }
    None
}

fn names_two_columns(words: &[String], attribute: Attribute) -> bool {
    let columns = COLUMNS_DATA
        .split('\x1e')
        .filter_map(|rec| rec.split_once('\x1f'))
        .filter(|(names, _)| has(names, words));
    let is_address = matches!(attribute, Attribute::Address | Attribute::StreetAddress);
    columns.count() > 1 && !(is_address && has("^ current? street? address", words))
}

fn names_other_column(words: &[String], attribute: Attribute) -> bool {
    let mut columns = COLUMNS_DATA
        .split('\x1e')
        .filter_map(|rec| rec.split_once('\x1f'))
        .filter(|(names, _)| has(names, words))
        .peekable();
    columns.peek().is_some() && columns.all(|(_, codes)| !column_has_attribute(codes, attribute))
}

fn matching_attribute(
    widget: &Widget,
    words: &[String],
    name_words: &[String],
    nearby_words: &[String],
) -> Result<(Attribute, &'static str), String> {
    let label_words = split_words(&widget.tooltip);
    let context = [&label_words, name_words, nearby_words];
    let mut found: Vec<(Attribute, &'static str)> = ATTRIBUTES_DATA
        .split('\x1e')
        .filter_map(|rec| {
            let mut f = rec.split('\x1f');
            let attribute = attr_from_code(f.next()?)?;
            let phrases = f.next()?;
            let not_in_label = f.next()?;
            let not_in_context = f.next()?;
            let takes_kind = match widget.kind {
                WidgetKind::Date => attribute == Attribute::DateOfBirth,
                WidgetKind::Choice => attribute == Attribute::State,
                _ => true,
            };
            (takes_kind
                && has(phrases, words)
                && !has(not_in_label, words)
                && !context.iter().any(|w| has(not_in_context, w)))
            .then_some((attribute, phrases))
        })
        .collect();
    let has_attribute =
        |found: &[(Attribute, &str)], wanted| found.iter().any(|(attr, _)| *attr == wanted);
    let one_line_of_address = has_attribute(&found, Attribute::StreetAddress)
        || has(
            "permanent address city|state|zip\nhome mailing address enter city|state|zip",
            words,
        );
    if one_line_of_address {
        found.retain(|(attr, _)| *attr != Attribute::Address);
    }
    match found.as_slice() {
        [one] => Ok(*one),
        [] => Err("The label does not ask for a fact that the answer folder can have".into()),
        several => {
            let nouns: Vec<&str> = several.iter().map(|(attr, _)| attr.noun()).collect();
            Err(format!(
                "The label asks for more than one fact: {}",
                nouns.join(", ")
            ))
        }
    }
}
