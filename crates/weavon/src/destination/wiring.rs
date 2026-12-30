use std::fmt;

use weavon_for::{
    Check, CheckType, DestinationPack, DocumentFacts, Element, FactError, FactKey, FileKind,
    PackBacking, Quantity, RuleValue, Unit,
};
use weavon_for_inspect::{ExtractedFactSet, FactValue};

/// The reason that a fact does not fit `weavon-for`.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum WiringError {
    /// `weavon-for` has no such name.
    UnknownName(&'static str),
    /// The check does not take the fact.
    Fact(FactError),
}

impl fmt::Display for WiringError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownName(name) => write!(f, "weavon-for has no name {name}"),
            Self::Fact(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for WiringError {}

impl From<FactError> for WiringError {
    fn from(error: FactError) -> Self {
        Self::Fact(error)
    }
}

/// Collects the facts of all files of a submission. Each file has its path and its facts, and
/// the first file is the input of the report.
///
/// # Errors
///
/// Returns [`WiringError`] when the inspector and the policy engine have different vocabularies.
#[inline(never)]
pub(super) fn document_facts(
    pack: &DestinationPack<'_>,
    files: &[(&str, ExtractedFactSet)],
) -> Result<DocumentFacts, WiringError> {
    let input = files.first().map_or("", |(path, _)| *path);
    let mut facts = DocumentFacts::new(input);
    let mut present_mask = 0u16;
    for (path, set) in files {
        if let Ok(fk) = file_kind(set.file_kind.as_str()) {
            present_mask |= 1u16 << (fk as u8);
        }
        for fact in &set.facts {
            let fk = file_kind(fact.file_kind.as_str())?;
            present_mask |= 1u16 << (fk as u8);
            let name = fact.check.as_str();
            let key = FactKey {
                check: Check::parse(name).ok_or(WiringError::UnknownName(name))?,
                element: element(fact.element.as_str())?,
                file_kind: fk,
            };
            let loc = fact.place.as_ref().map(|place| {
                let mut s = String::with_capacity(path.len() + place.len() + 1);
                s.push_str(path);
                s.push('#');
                s.push_str(place);
                s
            });
            match &fact.value {
                FactValue::Measure(value, unit) => {
                    let name = unit.as_str();
                    let unit = Unit::parse(name).ok_or(WiringError::UnknownName(name))?;
                    let value = weavon_for::FactValue::Measure(Quantity::new(*value, unit)?);
                    facts.record(key, value, loc)?;
                }
                FactValue::Flag(present) => {
                    facts.record(key, weavon_for::FactValue::Flag(*present), loc)?;
                }
                FactValue::Name(name) => {
                    let claim = set.claimed_format.as_deref();
                    let is_format = key.check == Check::Vocabulary(CheckType::FileFormat);
                    let name = claim
                        .filter(|claim| is_format && lists_format(pack, key.file_kind, claim))
                        .unwrap_or(name);
                    let token = token(name);
                    if token.is_empty() {
                        return Err(FactError::EmptyToken(name.to_owned()).into());
                    }
                    facts.record(key, weavon_for::FactValue::Token(token), loc)?;
                }
            }
        }
    }
    for (_, set) in files {
        if set.file_kind == weavon_for_inspect::FileKind::Document {
            for absent in &set.absent_elements {
                facts.declare_absent(element(absent.as_str())?);
            }
        }
        for absent in &set.absent_files {
            let kind = file_kind(absent.as_str())?;
            let is_present = FileKind::ALL
                .iter()
                .any(|&p| (present_mask & (1u16 << (p as u8))) != 0 && kind.covers(p));
            if !is_present {
                facts.declare_no_file(kind);
            }
        }
    }
    Ok(facts)
}

/// Whether the destination lists this format by name. A PDF/X file is a PDF for each other
/// destination.
fn lists_format(pack: &DestinationPack<'_>, file: FileKind, format: &str) -> bool {
    let PackBacking::SpecOnly { rules, .. } = pack.backing else {
        return false;
    };
    let name = token(format);
    rules.iter().any(|rule| {
        rule.check_type == Check::Vocabulary(CheckType::FileFormat)
            && rule.scope.file_kind.covers(file)
            && matches!(rule.value, RuleValue::Set(names) if names.contains(&name.as_str()))
    })
}

/// The form of a name in the rules, for example `times_new_roman`.
/// [`DocumentFacts::name`] makes the same form, but it does not take the place of the fact.
fn token(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.join("_")
}

fn element(name: &'static str) -> Result<Element, WiringError> {
    Element::parse(name).ok_or(WiringError::UnknownName(name))
}

fn file_kind(name: &'static str) -> Result<FileKind, WiringError> {
    FileKind::parse(name).ok_or(WiringError::UnknownName(name))
}
