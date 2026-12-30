use std::collections::BTreeSet;
use std::fmt;

use crate::date::CivilDate;
use crate::names::{NonEmptyText, QuoteExcerpt};
use crate::selection::Selection;
use crate::text::split_words;

/// The opaque identifier of a person in a vault.
///
/// A name does not identify a person. A father and a son can have the same
/// name, and each has his own identifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub NonEmptyText);

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The place of a person in the family that a form asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FamilyRole {
    /// A father.
    Father,
    /// A mother.
    Mother,
    /// A parent whose role is not more exact.
    Parent,
    /// A son.
    Son,
    /// A daughter.
    Daughter,
    /// A child whose role is not more exact.
    Child,
    /// A dependent.
    Dependent,
}

impl FamilyRole {
    pub(super) const fn accepted(self) -> &'static [FamilyRole] {
        match self {
            FamilyRole::Father => &[FamilyRole::Father],
            FamilyRole::Mother => &[FamilyRole::Mother],
            FamilyRole::Parent => &[FamilyRole::Parent, FamilyRole::Father, FamilyRole::Mother],
            FamilyRole::Son => &[FamilyRole::Son],
            FamilyRole::Daughter => &[FamilyRole::Daughter],
            FamilyRole::Child => &[FamilyRole::Child, FamilyRole::Son, FamilyRole::Daughter],
            FamilyRole::Dependent => &[FamilyRole::Dependent],
        }
    }
}

/// A person that a form can be about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    /// The identifier.
    pub id: EntityId,
    /// The full name.
    pub full_name: NonEmptyText,
    /// The date of birth.
    pub date_of_birth: Option<CivilDate>,
    /// The tax identification number.
    pub tax_id: Option<NonEmptyText>,
    /// The roles in the family.
    pub roles: BTreeSet<FamilyRole>,
}

impl Entity {
    pub(super) fn has_role(&self, prompt: FamilyRole) -> bool {
        prompt
            .accepted()
            .iter()
            .any(|role| self.roles.contains(role))
    }
}

/// What a fact is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Attribute {
    /// The full name.
    FullName,
    /// The first name.
    FirstName,
    /// The last name.
    LastName,
    /// The date of birth.
    DateOfBirth,
    /// The tax identification number of the person.
    TaxId,
    /// The street and the number.
    StreetAddress,
    /// The city.
    City,
    /// The state.
    State,
    /// The postal code.
    ZipCode,
    /// The full address on one line.
    Address,
    /// The telephone number.
    Phone,
    /// The email address.
    Email,
    /// The name of the employer.
    Employer,
    /// The identification number of the employer.
    EmployerId,
    /// The occupation.
    Occupation,
}

impl Attribute {
    /// Returns whether the value changes in the life of a person.
    pub const fn varies_with_time(self) -> bool {
        !matches!(
            self,
            Attribute::FullName
                | Attribute::FirstName
                | Attribute::LastName
                | Attribute::DateOfBirth
                | Attribute::TaxId
        )
    }

    pub(super) const fn noun(self) -> &'static str {
        match self {
            Attribute::FullName => "full name",
            Attribute::FirstName => "first name",
            Attribute::LastName => "last name",
            Attribute::DateOfBirth => "date of birth",
            Attribute::TaxId => "tax identification number",
            Attribute::StreetAddress => "street address",
            Attribute::City => "city",
            Attribute::State => "state",
            Attribute::ZipCode => "postal code",
            Attribute::Address => "address",
            Attribute::Phone => "telephone number",
            Attribute::Email => "email address",
            Attribute::Employer => "employer",
            Attribute::EmployerId => "employer identification number",
            Attribute::Occupation => "occupation",
        }
    }
}

/// The days on which a fact is true, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Validity {
    from: CivilDate,
    to: Option<CivilDate>,
}

impl Validity {
    /// Returns the days from `from` to `to`, or with no end when `to` is
    /// `None`. Returns `None` when the end is before the start.
    pub fn new(from: CivilDate, to: Option<CivilDate>) -> Option<Self> {
        to.is_none_or(|to| from <= to)
            .then_some(Validity { from, to })
    }

    /// Returns the first day.
    pub const fn from(self) -> CivilDate {
        self.from
    }

    pub(super) fn ends_before(self, day: CivilDate) -> bool {
        self.to.is_some_and(|to| to < day)
    }

    pub(super) fn overlaps(self, first: CivilDate, last: CivilDate) -> bool {
        self.from <= last && !self.ends_before(first)
    }

    pub(super) fn covers(self, first: CivilDate, last: CivilDate) -> bool {
        self.from <= first && self.to.is_none_or(|to| last <= to)
    }
}

impl fmt::Display for Validity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.to {
            Some(to) => write!(f, "{}..{to}", self.from),
            None => write!(f, "{}..open", self.from),
        }
    }
}

/// One value of one attribute of one person, with its source.
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    /// The person.
    pub entity: EntityId,
    /// What the value is.
    pub attribute: Attribute,
    /// The value, as a form gets it.
    pub value: NonEmptyText,
    /// The days on which the value is true.
    pub validity: Validity,
    /// The part of the source document that states the value.
    pub source: Selection,
    /// The verbatim quote at `source`.
    pub quote: QuoteExcerpt,
}

/// The people and the facts that forms are filled from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Vault {
    entities: Vec<Entity>,
    facts: Vec<Fact>,
}

/// A vault whose records do not agree.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum VaultError {
    /// Two people have the same identifier.
    DuplicateEntity(EntityId),
    /// A fact is about a person who is not in the vault.
    UnknownEntity(EntityId),
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VaultError::DuplicateEntity(id) => write!(f, "Two people have the identifier {id}"),
            VaultError::UnknownEntity(id) => {
                write!(f, "A fact is about {id}, who is not a person of the vault")
            }
        }
    }
}

impl std::error::Error for VaultError {}

impl Vault {
    /// Returns the vault with `entities` and `facts`.
    ///
    /// # Errors
    ///
    /// Two people have the same identifier, or a fact is about nobody in
    /// `entities`.
    pub fn new(entities: Vec<Entity>, facts: Vec<Fact>) -> Result<Self, VaultError> {
        let mut ids: Vec<&EntityId> = Vec::with_capacity(entities.len());
        for entity in &entities {
            match ids.binary_search(&&entity.id) {
                Ok(_) => return Err(VaultError::DuplicateEntity(entity.id.clone())),
                Err(at) => ids.insert(at, &entity.id),
            }
        }
        if let Some(fact) = facts
            .iter()
            .find(|fact| ids.binary_search(&&fact.entity).is_err())
        {
            return Err(VaultError::UnknownEntity(fact.entity.clone()));
        }
        Ok(Vault { entities, facts })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.facts.is_empty()
    }

    pub(super) fn facts(&self, entity: &EntityId, attribute: Attribute) -> Vec<&Fact> {
        self.facts
            .iter()
            .filter(|fact| fact.entity == *entity && fact.attribute == attribute)
            .collect()
    }

    pub(super) fn matches(&self, subject: &Subject) -> Matches<'_> {
        let same_tax_id = |entity: &Entity| {
            subject.tax_id.as_ref().is_none_or(|wanted| {
                let known = entity.tax_id.as_ref();
                known.is_some_and(|known| tax_digits(known) == tax_digits(wanted))
            })
        };
        let anchored = self.entities.iter().filter(|entity| {
            let born = subject.date_of_birth;
            subject.entity.as_ref().is_none_or(|id| entity.id == *id)
                && same_tax_id(entity)
                && (born.is_none() || entity.date_of_birth == born)
        });
        let anchored: Vec<&Entity> = anchored.collect();
        let Some(name) = &subject.name else {
            let is_unknown = subject.entity.is_none()
                && subject.tax_id.is_none()
                && subject.date_of_birth.is_none();
            return Matches {
                people: anchored,
                doubt: is_unknown.then_some("The form does not say who it is about"),
            };
        };
        match_name(anchored, &split_words(name.as_str()))
    }
}

pub(super) struct Matches<'v> {
    pub(super) people: Vec<&'v Entity>,
    pub(super) doubt: Option<&'static str>,
}

impl<'v> Matches<'v> {
    const fn certain(people: Vec<&'v Entity>) -> Self {
        Matches {
            people,
            doubt: None,
        }
    }
}

/// The person that a form is about, as far as the caller knows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Subject {
    /// The identifier of the person. Without it, two people can match.
    pub entity: Option<EntityId>,
    /// The name on the form.
    pub name: Option<NonEmptyText>,
    /// The date of birth on the form.
    pub date_of_birth: Option<CivilDate>,
    /// The tax identification number on the form.
    pub tax_id: Option<NonEmptyText>,
}

fn tax_digits(text: &NonEmptyText) -> String {
    let characters = text.as_str().chars();
    characters.filter(char::is_ascii_alphanumeric).collect()
}

fn match_name<'v>(people: Vec<&'v Entity>, wanted: &[String]) -> Matches<'v> {
    let named = |test: &dyn Fn(&[String]) -> bool| -> Vec<&'v Entity> {
        let matching = people.iter().copied();
        matching
            .filter(|entity| test(&split_words(entity.full_name.as_str())))
            .collect()
    };
    let bare = without_suffix(wanted);
    if bare.len() < wanted.len() {
        return Matches::certain(named(&|name| name == wanted));
    }
    let same = named(&|name| without_suffix(name) == bare);
    if !same.is_empty() || bare.is_empty() {
        return Matches::certain(same);
    }
    let partial = named(&|name| {
        let name = without_suffix(name);
        match bare {
            [one] => name.contains(one),
            [initial, last] => {
                let first = name.first();
                initial.chars().count() == 1
                    && first.is_some_and(|first| first.starts_with(initial.as_str()))
                    && name.last() == Some(last)
            }
            _ => false,
        }
    });
    Matches {
        people: partial,
        doubt: Some("The name on the form is not a full name"),
    }
}

fn without_suffix(name: &[String]) -> &[String] {
    const SUFFIXES: [&str; 7] = ["jr", "sr", "junior", "senior", "ii", "iii", "iv"];
    match name.split_last() {
        Some((last, rest)) if !rest.is_empty() && SUFFIXES.contains(&last.as_str()) => rest,
        _ => name,
    }
}
