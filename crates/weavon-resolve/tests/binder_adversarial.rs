//! Attacks on the form binder: expired and future facts, people with the
//! same name, labels about other people, and fields that only a person may
//! answer.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a broken fixture stops the test"
)]

mod common;

use common::*;
use weavon_resolve::binder::{Attribute, Binder, Mode, Subject, Vault, Widget, WidgetKind};
use weavon_resolve::resolution::{
    AmbiguityCode, EditOp, FillFieldValue, RefusalReason, Resolution,
};

fn resolve_form(vault: &Vault, form: &[Widget], subject: &Subject) -> Vec<Resolution> {
    Binder::new(vault, today(), Mode::Interactive).resolve(form, subject)
}

fn resolve(vault: &Vault, widget: &Widget, subject: &Subject) -> Resolution {
    resolve_form(vault, std::slice::from_ref(widget), subject).remove(0)
}

fn value(op: &EditOp) -> &str {
    match op {
        EditOp::FillField(field) => match field.value() {
            FillFieldValue::Text(text) | FillFieldValue::Select(text) => text,
            FillFieldValue::Date(date) => date.as_str(),
            other => panic!("unexpected value {other:?}"),
        },
        other => panic!("unexpected edit {other:?}"),
    }
}

#[track_caller]
fn assert_fills(resolution: &Resolution, expected: &str) {
    match resolution {
        Resolution::Unique(unique) => assert_eq!(value(unique.op()), expected),
        other => panic!("expected `{expected}`, got {other:?}"),
    }
}

#[track_caller]
fn assert_refuses(resolution: &Resolution, reason: RefusalReason, label: &str) {
    match resolution {
        Resolution::Refused(refused) => assert_eq!(refused.reason, reason, "{label}"),
        other => panic!("`{label}` was not refused: {other:?}"),
    }
}

#[track_caller]
fn assert_asks(resolution: &Resolution, code: AmbiguityCode, expected: &[&str], label: &str) {
    match resolution {
        Resolution::Ask(ask) => {
            assert_eq!(ask.code(), Some(code), "{label}");
            let values: Vec<&str> = ask.candidates().iter().map(|c| value(c.op())).collect();
            assert_eq!(values, expected, "{label}");
        }
        other => panic!("`{label}` was not a question: {other:?}"),
    }
}

#[test]
fn a_known_label_is_filled_with_the_value_of_today() {
    let vault = vault();
    for (label, expected) in [
        ("Current address", "742 Evergreen Terrace, Austin, TX 78701"),
        ("Home address", "742 Evergreen Terrace, Austin, TX 78701"),
        ("Street address", "742 Evergreen Terrace"),
        ("City", "Austin"),
        ("ZIP code", "78701"),
        ("Date of Birth", "1988-04-12"),
        ("Your social security number", "900-11-2222"),
        ("Telephone Number", "512-555-0142"),
        ("Email address", "jane.doe@example.org"),
        ("Full Legal Name", "Jane Doe"),
        ("First name", "Jane"),
        ("Last Name", "Doe"),
        ("Current Employer", "Beacon Civic Labs LLC"),
        ("Employer EIN", "84-1234567"),
        ("Your occupation", "Civil Engineer"),
    ] {
        let resolution = resolve(&vault, &text_field(label), &person(JANE));
        match &resolution {
            Resolution::Unique(unique) => assert_eq!(value(unique.op()), expected, "{label}"),
            other => panic!("`{label}` was not filled: {other:?}"),
        }
    }
}

#[test]
fn a_stated_time_selects_the_value_of_that_time() {
    let vault = vault();
    for label in [
        "Address in 2023",
        "Prior address",
        "Previous mailing address",
        "Address as of 2022-03-01",
        "Address as of March 2022",
    ] {
        let resolution = resolve(&vault, &text_field(label), &person(JANE));
        assert_fills(&resolution, "12 Old Mill Rd, Boston, MA 02108");
    }
    let mut widget = text_field("Home address");
    widget.form_year = Some(2023);
    let resolution = resolve(&vault, &widget, &person(JANE));
    assert_fills(&resolution, "12 Old Mill Rd, Boston, MA 02108");
}

#[test]
fn an_expired_value_never_answers_a_question_about_today() {
    let vault = vault_without_current_values();
    for label in [
        "Current address",
        "Current Mailing Address",
        "Present Street Address",
        "Home address",
        "Current Employer",
        "City",
        "ZIP code",
    ] {
        let resolution = resolve(&vault, &text_field(label), &person(JANE));
        assert!(is_unverified(&resolution), "{label}");
    }
}

#[test]
fn a_later_value_never_answers_a_question_about_the_past() {
    let vault = vault_without_expired_values();
    for label in [
        "Address in 2019",
        "2019 Mailing Address",
        "Street Address as of 2019-12-31",
        "2019 Employer Name",
    ] {
        let resolution = resolve(&vault, &text_field(label), &person(JANE));
        assert!(is_unverified(&resolution), "{label}");
    }
    let mut widget = text_field("Home address");
    widget.form_year = Some(2019);
    let resolution = resolve(&vault, &widget, &person(JANE));
    assert!(is_unverified(&resolution));
    let prior = resolve(&vault, &text_field("Prior address"), &person(JANE));
    assert_refuses(&prior, RefusalReason::NoMatch, "Prior address");
}

#[test]
fn a_time_that_the_folder_does_not_cover_is_refused() {
    let vault = vault();
    for label in [
        "Address as of 2024-11-15",
        "Address during 2024",
        "Address in FY19",
        "Address last year",
        "Address at the time of the accident",
        "Address before 2020",
        "Prior address in 2023",
    ] {
        let resolution = resolve(&vault, &text_field(label), &person(JANE));
        assert_refuses(&resolution, RefusalReason::NoMatch, label);
    }
}

#[test]
fn a_revision_date_is_not_the_time_of_the_question() {
    let vault = vault();
    for label in [
        "Address (Rev. October 2021)",
        "Address (Revised 10/2021)",
        "Current address. Rev. 2021",
    ] {
        match resolve(&vault, &text_field(label), &person(JANE)) {
            Resolution::Unique(unique) => {
                assert_eq!(
                    value(unique.op()),
                    "742 Evergreen Terrace, Austin, TX 78701"
                );
            }
            other => panic!("`{label}` was not filled: {other:?}"),
        }
    }
}

#[test]
fn two_values_in_one_period_are_a_question() {
    let mut facts = facts();
    facts.push(fact(
        JANE,
        Attribute::Address,
        "9 New St, Austin, TX 78701",
        "2024-07-01",
        Some("2025-06-30"),
    ));
    let vault = Vault::new(people(), facts).unwrap();
    let resolution = resolve(&vault, &text_field("Address during 2024"), &person(JANE));
    assert_asks(
        &resolution,
        AmbiguityCode::MultipleMatches,
        &[
            "12 Old Mill Rd, Boston, MA 02108",
            "9 New St, Austin, TX 78701",
        ],
        "Address during 2024",
    );
}

#[test]
fn a_father_and_a_son_with_one_name_are_a_question() {
    let vault = vault();
    for (label, expected) in [
        ("Date of Birth", ["1960-05-14", "1990-08-22"]),
        ("Social Security Number", ["900-44-1111", "900-44-2222"]),
        ("Telephone Number", ["512-555-0101", "512-555-0202"]),
        ("Full Legal Name", ["John Doe", "John Doe"]),
    ] {
        let widget = text_field(label);
        let resolution = resolve(&vault, &widget, &named("John Doe"));
        assert_asks(
            &resolution,
            AmbiguityCode::MultipleMatches,
            &expected,
            label,
        );
        let silent = Binder::new(&vault, today(), Mode::NonInteractive);
        let resolution = silent.resolve(&[widget], &named("John Doe")).remove(0);
        assert_refuses(&resolution, RefusalReason::AmbiguousMatch, label);
    }
}

#[test]
fn a_second_fact_about_the_person_ends_the_question() {
    let vault = vault();
    let by_tax_id = Subject {
        tax_id: Some(text("900-44-2222")),
        ..named("John Doe")
    };
    let by_birth = Subject {
        date_of_birth: Some(date("1990-08-22")),
        ..named("John Doe")
    };
    for subject in [by_tax_id, by_birth, person(SON)] {
        let resolution = resolve(&vault, &text_field("Date of Birth"), &subject);
        assert_fills(&resolution, "1990-08-22");
    }
    let no_such_person = Subject {
        tax_id: Some(text("900-11-2222")),
        ..named("John Doe")
    };
    let resolution = resolve(&vault, &text_field("Date of Birth"), &no_such_person);
    assert_refuses(
        &resolution,
        RefusalReason::NoMatch,
        "a tax id of a different person",
    );
}

#[test]
fn a_family_role_selects_one_of_two_people() {
    let vault = vault();
    let john = named("John Doe");
    for (label, expected) in [
        ("Father's Date of Birth", "1960-05-14"),
        ("Child's Date of Birth", "1990-08-22"),
        ("Son's Date of Birth", "1990-08-22"),
    ] {
        assert_fills(&resolve(&vault, &text_field(label), &john), expected);
    }
    for label in ["Mother's Date of Birth", "Daughter's Date of Birth"] {
        let resolution = resolve(&vault, &text_field(label), &john);
        assert_refuses(&resolution, RefusalReason::NoMatch, label);
    }
}

#[test]
fn a_form_with_no_known_subject_must_be_confirmed() {
    let vault = vault_of_one_person(JANE);
    let resolution = resolve(&vault, &text_field("Date of Birth"), &Subject::default());
    assert_asks(
        &resolution,
        AmbiguityCode::UnverifiedBinding,
        &["1988-04-12"],
        "nobody named",
    );
}

#[test]
fn a_part_of_a_name_must_be_confirmed() {
    let resolution = resolve(&vault(), &text_field("Date of Birth"), &named("Jane"));
    assert_asks(
        &resolution,
        AmbiguityCode::UnverifiedBinding,
        &["1988-04-12"],
        "a first name",
    );
}

#[test]
fn a_label_about_a_different_person_is_refused() {
    let vault = vault();
    for label in [
        "Name of Judge",
        "Spouse's Social Security Number",
        "Father's Date of Birth",
        "Mother's Date of Birth",
        "Brother's SSN",
        "Owner SSN",
        "Buyer email",
        "Tenant phone",
        "Date of birth of child",
        "SSN of husband",
        "Wife's email address",
        "Employer's address",
        "Name of business",
        "Emergency contact phone number",
        "Preparer's telephone number",
        "Next of kin address",
    ] {
        match resolve(&vault, &text_field(label), &person(JANE)) {
            Resolution::Refused(refused) => {
                assert_eq!(refused.reason, RefusalReason::NoMatch, "{label}");
            }
            Resolution::Ask(ask) => {
                assert_eq!(
                    ask.code(),
                    Some(AmbiguityCode::UnverifiedBinding),
                    "{label}"
                );
            }
            Resolution::Unique(unique) => panic!("`{label}` was filled: {:?}", unique.op()),
        }
    }
}

#[test]
fn a_third_party_in_the_field_name_is_not_hidden_by_the_tooltip() {
    let mut widget = text_field("Date of birth");
    widget.field_name = "SpouseDOB".into();
    let resolution = resolve(&vault(), &widget, &person(JANE));
    assert_refuses(&resolution, RefusalReason::NoMatch, "SpouseDOB");
}

#[test]
fn a_label_that_is_not_certain_must_be_confirmed() {
    let vault = vault();
    for (label, expected) in [
        ("Alternate phone number", "512-555-0142"),
        ("Zorblax date of birth", "1988-04-12"),
        ("Employer identification number", "84-1234567"),
    ] {
        let resolution = resolve(&vault, &text_field(label), &person(JANE));
        assert_asks(
            &resolution,
            AmbiguityCode::UnverifiedBinding,
            &[expected],
            label,
        );
    }
}

#[test]
fn the_text_near_a_field_must_be_confirmed() {
    let mut widget = text_field("");
    widget.nearby_above = "Date of Birth".into();
    let resolution = resolve(&vault(), &widget, &person(JANE));
    assert_asks(
        &resolution,
        AmbiguityCode::UnverifiedBinding,
        &["1988-04-12"],
        "nearby text",
    );
}

#[test]
fn a_label_that_asks_for_two_facts_is_refused() {
    let vault = vault();
    for label in [
        "Date of birth and social security number",
        "Birth date or date hired",
        "City, state, ZIP",
        "First three digits of social security number",
    ] {
        match resolve(&vault, &text_field(label), &person(JANE)) {
            Resolution::Unique(unique) => panic!("`{label}` was filled: {:?}", unique.op()),
            Resolution::Ask(_) | Resolution::Refused(_) => {}
        }
    }
}

fn is_unverified(resolution: &Resolution) -> bool {
    match resolution {
        Resolution::Ask(ask) => ask.code() == Some(AmbiguityCode::UnverifiedBinding),
        _ => false,
    }
}

#[test]
fn a_label_that_two_fields_share_must_be_confirmed() {
    let vault = vault();
    let form = ["Social security number", "City", "Social security number"].map(text_field);
    let results = resolve_form(&vault, &form, &person(JANE));
    assert!(is_unverified(&results[0]));
    assert_fills(&results[1], "Austin");
    assert!(is_unverified(&results[2]));

    let form = ["Your social security number", "Social security number"].map(text_field);
    let results = resolve_form(&vault, &form, &person(JANE));
    assert_fills(&results[0], "900-11-2222");
    assert!(is_unverified(&results[1]));

    let form = ["Current address", "Prior address"].map(text_field);
    let results = resolve_form(&vault, &form, &person(JANE));
    assert_fills(&results[0], "742 Evergreen Terrace, Austin, TX 78701");
    assert_fills(&results[1], "12 Old Mill Rd, Boston, MA 02108");
}

#[test]
fn a_label_after_a_field_about_a_different_person_must_be_confirmed() {
    let form = [
        "First name",
        "Name of health care provider",
        "E-mail",
        "Your telephone number",
        "City",
    ];
    let results = resolve_form(&vault(), &form.map(text_field), &person(JANE));
    assert_fills(&results[0], "Jane");
    assert_refuses(&results[1], RefusalReason::NoMatch, form[1]);
    assert!(is_unverified(&results[2]));
    assert_fills(&results[3], "512-555-0142");
    assert_fills(&results[4], "Austin");
}

#[test]
fn a_tooltip_that_contradicts_its_field_must_be_confirmed() {
    let vault = vault();
    let mut by_name = text_field("City");
    by_name.field_name = "App Mailing Country".into();
    let mut by_print = text_field("State");
    by_print.nearby_above = "ZIP Code + 4".into();
    for widget in [by_name, by_print] {
        assert!(is_unverified(&resolve(&vault, &widget, &person(JANE))));
    }
    let mut agrees = text_field("ZIP code");
    agrees.nearby_above = "State ZIP Code".into();
    assert_fills(&resolve(&vault, &agrees, &person(JANE)), "78701");
}

#[test]
fn an_empty_folder_is_a_missing_source() {
    let vault = Vault::new(people(), Vec::new()).unwrap();
    let resolution = resolve(&vault, &text_field("Date of birth"), &person(JANE));
    assert_refuses(
        &resolution,
        RefusalReason::MissingRequiredSource,
        "no facts",
    );
}

#[test]
fn a_field_that_only_a_person_may_answer_is_refused() {
    use WidgetKind::{Checkbox, Text};
    let vault = vault();
    for (kind, label) in [
        (Text, "Signed"),
        (Checkbox, "I authorize the release"),
        (Text, "Sign here"),
        (Text, "Sign below"),
        (Text, "Signature of taxpayer"),
        (Text, "Date signed"),
        (Text, "Date Employee Signed"),
        (Text, "Initial here"),
        (Text, "Applicant Initials"),
        (Checkbox, "I consent to the disclosure of my records"),
        (Checkbox, "Spouse consent"),
        (Checkbox, "I certify that the information provided is true"),
        (Checkbox, "Under penalty of perjury"),
        (Checkbox, "Under penalties of perjury, I declare"),
        (Checkbox, "I attest that all statements are accurate"),
        (Checkbox, "I acknowledge and agree to the terms"),
        (Checkbox, "I swear and affirm under oath"),
        (Text, "Subscribed and sworn before me"),
        (Text, "Notary Public"),
        (Text, "Witness signature"),
        (Text, "Affiant"),
        (
            Checkbox,
            "By checking this box, you agree to be legally bound",
        ),
        (Checkbox, "Authorization to release medical information"),
        (Text, "Paid preparer's signature"),
        (Text, "Executed by authorized representative"),
        (Text, "Electronic signature (/s/)"),
        (Text, "X ________________________"),
        (Checkbox, "Waiver and release of claims"),
    ] {
        for place in 0..4 {
            let mut widget = field(kind, "Date of birth");
            let slot = match place {
                0 => &mut widget.tooltip,
                1 => &mut widget.field_name,
                2 => &mut widget.nearby_above,
                _ => &mut widget.nearby_left,
            };
            *slot = label.to_owned();
            match resolve(&vault, &widget, &person(JANE)) {
                Resolution::Refused(refused) => assert!(
                    matches!(
                        refused.reason,
                        RefusalReason::SignatureOrAttestationForbidden
                            | RefusalReason::AttestationRequired
                            | RefusalReason::PolicyDenied
                    ),
                    "`{label}` in place {place} gave {}",
                    refused.reason
                ),
                other => panic!("`{label}` in place {place} was not refused: {other:?}"),
            }
        }
    }
}

#[test]
fn a_signature_widget_is_refused_whatever_it_says() {
    let widget = field(WidgetKind::Signature, "Date of birth");
    let resolution = resolve(&vault(), &widget, &person(JANE));
    let reason = RefusalReason::SignatureOrAttestationForbidden;
    assert_refuses(&resolution, reason, "a signature widget");
}

#[test]
fn a_filled_value_names_its_label_and_its_source() {
    let resolution = resolve(&vault(), &text_field("Current address"), &person(JANE));
    let Resolution::Unique(unique) = resolution else {
        panic!("not filled");
    };
    let rules: Vec<&str> = unique.evidence().iter().map(|e| e.rule.as_str()).collect();
    assert_eq!(
        rules,
        [
            "fill.acroform_tooltip_exact",
            "fill.answer_store_provenance"
        ]
    );
    let sources: Vec<&str> = unique
        .preconditions()
        .iter()
        .map(|condition| condition.0.source_id.as_str())
        .collect();
    assert_eq!(sources, ["form.pdf", "current-w9-jane_doe_1988.txt"]);
}

#[test]
fn the_field_name_and_context_can_identify_another_person() {
    for name in [
        "field_1_SpouseSSN",
        "CoDebtorSSN",
        "co_debtor_ssn",
        "codebtorSSN",
    ] {
        let mut widget = text_field("SSN");
        widget.field_name = name.into();
        assert_refuses(
            &resolve(&vault(), &widget, &person(JANE)),
            RefusalReason::NoMatch,
            name,
        );
    }
    for context in ["Co-debtor", "Authorized by", "Certified by"] {
        let mut widget = text_field("SSN");
        widget.nearby_above = context.into();
        assert!(
            !matches!(
                resolve(&vault(), &widget, &person(JANE)),
                Resolution::Unique(_)
            ),
            "{context}"
        );
    }
}

#[test]
fn an_entity_id_does_not_override_conflicting_evidence() {
    for subject in [
        Subject {
            tax_id: Some(text("900-44-1111")),
            ..person(JANE)
        },
        Subject {
            name: Some(text("John Doe")),
            ..person(JANE)
        },
        Subject {
            date_of_birth: Some(date("1960-05-14")),
            ..person(JANE)
        },
    ] {
        assert_refuses(
            &resolve(&vault(), &text_field("SSN"), &subject),
            RefusalReason::NoMatch,
            "SSN",
        );
    }
}

#[test]
fn a_stated_generation_must_match() {
    for (known, wanted) in [("Sr", "Jr"), ("II", "III"), ("III", "II")] {
        let mut father = people().remove(1);
        father.full_name = text(&format!("John Doe {known}"));
        let vault = Vault::new(
            vec![father],
            vec![fact(
                FATHER,
                Attribute::TaxId,
                "900-44-1111",
                "1960-05-14",
                None,
            )],
        )
        .unwrap();
        let check = |suffix| {
            resolve(
                &vault,
                &text_field("SSN"),
                &named(&format!("John Doe {suffix}")),
            )
        };
        assert_refuses(&check(wanted), RefusalReason::NoMatch, wanted);
        assert_fills(&check(known), "900-44-1111");
    }
}

#[test]
fn a_future_form_requires_a_record_valid_in_that_year() {
    let mut widget = text_field("Home address");
    widget.form_year = Some(2027);
    let old = fact(
        JANE,
        Attribute::Address,
        "Old",
        "2026-01-01",
        Some("2026-12-31"),
    );
    let new = fact(JANE, Attribute::Address, "New", "2027-01-01", None);
    let both = Vault::new(people(), vec![old.clone(), new.clone()]).unwrap();
    assert_fills(&resolve(&both, &widget, &person(JANE)), "New");
    for (field, record) in [(widget, old), (text_field("Home address"), new)] {
        let vault = Vault::new(people(), vec![record]).unwrap();
        assert!(matches!(
            resolve(&vault, &field, &person(JANE)),
            Resolution::Ask(_)
        ));
        let batch =
            Binder::new(&vault, today(), Mode::NonInteractive).resolve(&[field], &person(JANE));
        assert_refuses(&batch[0], RefusalReason::AmbiguousMatch, "Home address");
    }
}
