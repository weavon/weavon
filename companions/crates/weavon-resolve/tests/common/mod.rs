#![allow(clippy::unwrap_used, reason = "a broken fixture stops the test")]
#![allow(
    dead_code,
    unreachable_pub,
    reason = "each test binary uses a different part of this module"
)]

pub mod numbers;

use std::collections::BTreeSet;

use weavon_resolve::binder::{
    Attribute, Entity, EntityId, Fact, FamilyRole, Subject, Validity, Vault, Widget, WidgetKind,
};
use weavon_resolve::{
    AnalysisId, CivilDate, Locator, NonEmptyText, QuoteExcerpt, Revision, Selection, Sha256Digest,
};

pub const JANE: &str = "entity:jane_doe_1988";
pub const FATHER: &str = "entity:john_doe_father_1960";
pub const SON: &str = "entity:john_doe_son_1990";

pub fn text(text: &str) -> NonEmptyText {
    NonEmptyText::new(text).unwrap()
}

pub fn date(day: &str) -> CivilDate {
    day.parse().unwrap()
}

pub fn today() -> CivilDate {
    date("2026-12-25")
}

pub fn revision(source: &str, digest: u8) -> Revision {
    Revision {
        source_id: text(source),
        digest: Sha256Digest::from_bytes([digest; 32]),
        analysis: AnalysisId {
            segmentation_version: text("understand-3"),
            fingerprint: None,
        },
    }
}

pub fn at(locator: &str, digest: u8) -> Selection {
    let locator: Locator = locator.parse().unwrap();
    let revision = revision(locator.path(), digest);
    Selection::new(locator, revision).unwrap()
}

fn entity(id: &str, name: &str, born: &str, tax_id: &str, roles: &[FamilyRole]) -> Entity {
    Entity {
        id: EntityId(text(id)),
        full_name: text(name),
        date_of_birth: Some(date(born)),
        tax_id: Some(text(tax_id)),
        roles: roles.iter().copied().collect::<BTreeSet<_>>(),
    }
}

pub fn people() -> Vec<Entity> {
    vec![
        entity(JANE, "Jane Doe", "1988-04-12", "900-11-2222", &[]),
        entity(
            FATHER,
            "John Doe",
            "1960-05-14",
            "900-44-1111",
            &[FamilyRole::Parent, FamilyRole::Father],
        ),
        entity(
            SON,
            "John Doe",
            "1990-08-22",
            "900-44-2222",
            &[FamilyRole::Child, FamilyRole::Son, FamilyRole::Dependent],
        ),
    ]
}

pub fn fact(id: &str, attribute: Attribute, value: &str, from: &str, to: Option<&str>) -> Fact {
    let digest = if to.is_some() { 0xa2 } else { 0xa1 };
    let file = if to.is_some() {
        "prior-return"
    } else {
        "current-w9"
    };
    let who = id.rsplit(':').next().unwrap();
    Fact {
        entity: EntityId(text(id)),
        attribute,
        value: text(value),
        validity: Validity::new(date(from), to.map(date)).unwrap(),
        source: at(&format!("{file}-{who}.txt#b1"), digest),
        quote: QuoteExcerpt::new(format!("Recorded value: {value}")).unwrap(),
    }
}

pub fn facts() -> Vec<Fact> {
    use Attribute::*;
    let mut facts = Vec::new();
    let mut add = |id: &str, from: &str, to: Option<&str>, values: &[(Attribute, &str)]| {
        for (attribute, value) in values {
            facts.push(fact(id, *attribute, value, from, to));
        }
    };
    add(
        JANE,
        "1988-04-12",
        None,
        &[
            (FullName, "Jane Doe"),
            (FirstName, "Jane"),
            (LastName, "Doe"),
            (DateOfBirth, "1988-04-12"),
            (TaxId, "900-11-2222"),
        ],
    );
    add(
        JANE,
        "2025-07-01",
        None,
        &[
            (StreetAddress, "742 Evergreen Terrace"),
            (City, "Austin"),
            (State, "TX"),
            (ZipCode, "78701"),
            (Address, "742 Evergreen Terrace, Austin, TX 78701"),
            (Phone, "512-555-0142"),
            (Email, "jane.doe@example.org"),
        ],
    );
    add(
        JANE,
        "2024-07-01",
        None,
        &[
            (Employer, "Beacon Civic Labs LLC"),
            (EmployerId, "84-1234567"),
            (Occupation, "Civil Engineer"),
        ],
    );
    add(
        JANE,
        "2021-01-01",
        Some("2024-06-30"),
        &[
            (StreetAddress, "12 Old Mill Rd"),
            (City, "Boston"),
            (State, "MA"),
            (ZipCode, "02108"),
            (Address, "12 Old Mill Rd, Boston, MA 02108"),
            (Employer, "Harbor Structural LLP"),
        ],
    );
    for (id, born, since, address, phone, tax_id) in [
        (
            FATHER,
            "1960-05-14",
            "2022-01-01",
            "500 Oak St, Austin, TX 78702",
            "512-555-0101",
            "900-44-1111",
        ),
        (
            SON,
            "1990-08-22",
            "2024-09-01",
            "88 Pine Ave Apt 3, Austin, TX 78704",
            "512-555-0202",
            "900-44-2222",
        ),
    ] {
        add(
            id,
            born,
            None,
            &[
                (FullName, "John Doe"),
                (FirstName, "John"),
                (LastName, "Doe"),
                (DateOfBirth, born),
                (TaxId, tax_id),
            ],
        );
        add(id, since, None, &[(Address, address), (Phone, phone)]);
    }
    facts
}

pub fn vault() -> Vault {
    Vault::new(people(), facts()).unwrap()
}

pub fn vault_of_one_person(id: &str) -> Vault {
    let people = people()
        .into_iter()
        .filter(|person| person.id.0.as_str() == id);
    let facts = facts()
        .into_iter()
        .filter(|fact| fact.entity.0.as_str() == id);
    Vault::new(people.collect(), facts.collect()).unwrap()
}

pub fn vault_without_current_values() -> Vault {
    let is_current = |fact: &Fact| {
        fact.entity.0.as_str() == JANE
            && fact.attribute.varies_with_time()
            && fact.validity.from() > date("2024-06-30")
    };
    let facts = facts().into_iter().filter(|fact| !is_current(fact));
    Vault::new(people(), facts.collect()).unwrap()
}

pub fn vault_without_expired_values() -> Vault {
    let facts = facts()
        .into_iter()
        .filter(|fact| fact.validity.from() != date("2021-01-01"));
    Vault::new(people(), facts.collect()).unwrap()
}

pub fn field(kind: WidgetKind, tooltip: &str) -> Widget {
    Widget {
        at: at("form.pdf#p1/b1", 0x0f),
        kind,
        field_name: "field_1".into(),
        tooltip: tooltip.into(),
        nearby_above: String::new(),
        nearby_left: String::new(),
        form_year: None,
    }
}

pub fn text_field(tooltip: &str) -> Widget {
    field(WidgetKind::Text, tooltip)
}

pub fn person(id: &str) -> Subject {
    Subject {
        entity: Some(EntityId(text(id))),
        ..Subject::default()
    }
}

pub fn named(name: &str) -> Subject {
    Subject {
        name: Some(text(name)),
        ..Subject::default()
    }
}
