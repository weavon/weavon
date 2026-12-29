//! The Rust tables equal the published schema of the closed vocabulary.

mod support;

use std::collections::BTreeSet;
use std::error::Error;

use support::TestResult;
use support::json::Json;
use weavon_for::{Check, CheckType, Element, ExtensionCheck, FileKind, Operator, Unit};

const SCHEMA: &str = include_str!("data/vocabulary.schema.json");

fn names<T: Copy>(values: &[T], name: fn(T) -> &'static str) -> BTreeSet<&'static str> {
    values.iter().copied().map(name).collect()
}

/// The strings that a `const` or an `enum` of the schema permits.
fn permitted(schema: &Json) -> BTreeSet<&str> {
    match schema.get("const").and_then(Json::text) {
        Some(only) => BTreeSet::from([only]),
        None => schema
            .get("enum")
            .map(Json::texts)
            .unwrap_or_default()
            .into_iter()
            .collect(),
    }
}

#[test]
fn the_names_equal_the_schema() -> TestResult {
    let schema = Json::parse(SCHEMA)?;
    let listed = |name: &str| -> Result<BTreeSet<&str>, Box<dyn Error>> {
        Ok(permitted(schema.at(&["$defs", name])?))
    };
    assert_eq!(CheckType::ALL.len(), 62);
    assert_eq!(
        names(CheckType::ALL, CheckType::as_str),
        listed("check_type")?
    );
    assert_eq!(names(Operator::ALL, Operator::as_str), listed("operator")?);
    assert_eq!(names(Element::ALL, Element::as_str), listed("element")?);
    assert_eq!(names(FileKind::ALL, FileKind::as_str), listed("file_kind")?);

    let mut units = names(Unit::ALL, Unit::as_str);
    assert!(units.remove("percent"));
    assert_eq!(units, listed("unit")?);
    Ok(())
}

#[test]
fn each_check_permits_what_the_schema_permits() -> TestResult {
    let schema = Json::parse(SCHEMA)?;
    let mut compared = BTreeSet::new();
    for branch in schema.at(&["$defs", "rule", "allOf"])?.list() {
        let Ok(checks) = branch.at(&["if", "properties", "check_type"]) else {
            continue;
        };
        let then = branch.at(&["then", "properties"])?;
        let Some(operators) = then.get("operator") else {
            continue;
        };
        let values = then
            .get("value")
            .map(|value| permitted(value.get("items").unwrap_or(value)))
            .unwrap_or_default();
        for name in permitted(checks) {
            let spec = CheckType::parse(name).ok_or(name)?.spec();
            assert_eq!(
                names(spec.operators, Operator::as_str),
                permitted(operators),
                "{name}"
            );
            assert_eq!(
                names(spec.units, Unit::as_str),
                permitted(then.at(&["unit"])?),
                "{name}"
            );
            assert_eq!(
                names(spec.elements, Element::as_str),
                permitted(then.at(&["scope", "properties", "element"])?),
                "{name}"
            );
            assert_eq!(
                names(spec.file_kinds, FileKind::as_str),
                permitted(then.at(&["scope", "properties", "file_kind"])?),
                "{name}"
            );
            assert_eq!(names(spec.values, |value| value), values, "{name}");
            compared.insert(name.to_owned());
        }
    }
    assert_eq!(compared.len(), CheckType::ALL.len());
    Ok(())
}

#[test]
fn text_of_a_figure_belongs_to_a_figure_file() {
    for check in [
        CheckType::FontFamily,
        CheckType::FontSize,
        CheckType::TypefaceSpacing,
        CheckType::FontSerifStyle,
        CheckType::TextColor,
    ] {
        let check = Check::from(check);
        assert!(check.permits(Element::FigureText, FileKind::Figure));
        assert!(!check.permits(Element::FigureText, FileKind::Document));
        assert!(check.permits(Element::Body, FileKind::Document));
        assert!(!check.permits(Element::Body, FileKind::Figure));
    }
}

#[test]
fn a_name_reads_back_as_the_same_check() {
    let vocabulary = CheckType::ALL.iter().copied().map(Check::from);
    let extensions = ExtensionCheck::ALL.iter().copied().map(Check::from);
    for check in vocabulary.chain(extensions) {
        assert_eq!(Check::parse(check.as_str()), Some(check));
    }
    assert_eq!(Check::parse("zero_changed_digits"), None);
}
