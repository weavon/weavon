use std::fmt::Write as _;

use weavon_ast::{Block, Inline};
use weavon_plugin_kit::doc::{Cell, concat, copy, words};
use weavon_plugin_kit::work::{Kept, append, check_fuel, collect};
use weavon_plugin_sdk::{Failure, Input, Output, fueled};

use super::cbor::Value;
use super::container::{self, Container};
use super::cose::TimeStamp;
use super::jumbf::{self, Boxes, Superbox};
use super::store::{
    self, Assertion, Asset, Check, Content, Manifest, STORE, Store, ingredient_manifest,
};
use crate::digest::Budget;
use crate::finding::Level;
use crate::page::{Page, code, count, text_units};

/// The deepest list of the data of an assertion. A deeper value shows only
/// its number of values.
const MAX_LIST_DEPTH: usize = 8;
/// The measured fuel to read a byte of the store.
const UNITS_PER_STORE_BYTE: u64 = 2;
/// The most fuel to read the boxes, and again to read their values. It scales with the
/// fuel of the host, and the other fuel is for the output.
const PARSE_UNITS: u64 = 18_000_000;
/// The cap of the scaled number. The boxes and the values then fit in the memory of the
/// module.
const MAX_PARSE_UNITS: u64 = 80_000_000;
const UNITS_PER_BOX: u64 = 4_000;
const UNITS_PER_CONTENT: u64 = 6_000;
/// The longest byte string that the output shows as digits.
const MAX_SHOWN_BYTES: usize = 64;

pub(crate) fn write(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let mut budget = Budget::credentials(input);
    let (container, found) = container::open(input, &mut budget)?;
    let Some(found) = found else {
        let mut page = Page::start(output, "Content Credentials")?;
        page.para(&format!(
            "The plugin found no Content Credentials in this {} file.",
            container.name()
        ))?;
        return page.finish();
    };
    budget
        .work()
        .spend(found.bytes.len(), UNITS_PER_STORE_BYTE)?;
    let work = budget.work();
    let parse_units = input.scale(PARSE_UNITS).min(MAX_PARSE_UNITS);
    // To release the boxes and the values uses more fuel than the run can keep.
    let boxes = work.with_cap(parse_units, || jumbf::parse_with(&found.bytes, work))?;
    let boxes = Kept::new(boxes);
    if !boxes.superboxes.iter().any(|found| found.kind == STORE) {
        budget.need(boxes_units(&boxes))?;
        return write_boxes(&boxes, output);
    }
    let store = work.with_cap(parse_units, || Store::parse(&boxes, &budget))?;
    let store = Kept::new(store);
    let units = fueled(&store.manifests).map(manifest_units).sum();
    budget.need(output_units(units))?;
    let mut asset = None;
    if container != Container::Jumbf {
        asset = Some(Asset {
            file: input,
            places: &found.places,
        });
    }
    let mut report = store.check(asset, &mut budget)?;
    if container != Container::Jumbf && found.count > 1 {
        let text = store::text_of_stores(found.count);
        report.findings.warning("Manifest store", text);
    }
    if found.has_updates {
        let text = "The plugin does not read the second store, which has the update manifests.";
        report.unchecked_digest("Manifest store", text);
    }

    let title = store.active().map(|active| active.text("dc:title"));
    let title = title.filter(|title| !title.is_empty());
    let mut page = Page::start(output, title.unwrap_or("Content Credentials"))?;
    page.para(if report.findings.count(Level::Error) > 0 {
        "The Content Credentials have an error. Do not rely on them."
    } else if report.has_unchecked_digest {
        "The Content Credentials have no known error, and the plugin did not check each digest. The plugin does not verify the value of a signature."
    } else {
        "The digests of the Content Credentials have no error. The plugin does not verify the value of a signature."
    })?;
    page.facts([
        ("Container", Cell::text(container.name())),
        ("Manifests", Cell::text(&store.manifests.len().to_string())),
        (
            "Manifest store",
            Cell::text(&count(found.bytes.len(), "byte", "bytes")),
        ),
    ])?;
    page.findings(&report.findings)?;
    let manifests = store.manifests.iter().zip(&report.assertions);
    for (index, (manifest, checks)) in manifests.rev().enumerate() {
        page.heading(
            1,
            if index == 0 {
                "Active manifest"
            } else {
                "Earlier manifest"
            },
        )?;
        write_manifest(manifest, checks, &mut page)?;
    }
    page.finish()
}

fn without_failed<'m>(
    manifest: &'m Manifest<'_>,
    checks: &'m [Check],
) -> impl Iterator<Item = (&'m Assertion<'m>, Check)> {
    let assertions = manifest.assertions.iter().zip(checks.iter().copied());
    assertions.filter(|(_, check)| *check != Check::Failed)
}

/// The measured fuel of the output is below five eighths of its `units`.
fn output_units(units: u64) -> u64 {
    units / 8 * 5
}

/// The units to write a value of an assertion.
fn shown_units(value: &Value) -> u64 {
    match value {
        Value::Text(text) => 3_600 + text_units(text),
        Value::Bytes(bytes) => 3_600 + bytes.len().min(MAX_SHOWN_BYTES) as u64 * 500,
        // The output has each digit of a number, and no exponent.
        Value::Float(_) => 30_000,
        Value::Array(items) => 6_000 + fueled(items).map(shown_units).sum::<u64>(),
        Value::Map(entries) => {
            let units = fueled(entries);
            let units = units.map(|(key, value)| shown_units(key) + shown_units(value));
            6_000 + units.sum::<u64>()
        }
        Value::Tag(_, value) => shown_units(value),
        Value::Int(_) | Value::Bool(_) | Value::Null | Value::Simple(_) => 4_000,
    }
}

fn manifest_units(manifest: &Manifest<'_>) -> u64 {
    let signature = manifest.signature.iter();
    let signer = signature.filter_map(|signature| signature.certificates.first());
    let signer = signer.map(|signer| {
        let names = [&signer.subject, &signer.organization, &signer.issuer];
        names.map(|name| text_units(name)).iter().sum::<u64>()
    });
    let assertions = fueled(&manifest.assertions).map(|assertion| {
        let content = match &assertion.content {
            Content::Data(data) => shown_units(data),
            _ => 0,
        };
        content + 2 * text_units(assertion.label)
    });
    2 * text_units(manifest.text("dc:title"))
        + 2 * text_units(&manifest.generator())
        + text_units(manifest.text("dc:format"))
        + text_units(manifest.text("instanceID"))
        + text_units(manifest.label)
        + signer.chain(assertions).sum::<u64>()
}

fn write_manifest(
    manifest: &Manifest<'_>,
    checks: &[Check],
    page: &mut Page<'_>,
) -> Result<(), Failure> {
    let mut facts = vec![
        ("Label", Cell::code(manifest.label)),
        ("Title", Cell::text(manifest.text("dc:title"))),
        ("Format", Cell::text(manifest.text("dc:format"))),
        ("Instance", Cell::code(manifest.text("instanceID"))),
        ("Claim generator", Cell::text(&manifest.generator())),
    ];
    if manifest.is_update {
        facts.push(("Type", Cell::text("Update manifest")));
    }
    if let Some(signature) = &manifest.signature {
        facts.push((
            "Signature algorithm",
            Cell::text(signature.algorithm.unwrap_or("Unknown")),
        ));
        if let Some(signer) = signature.certificates.first() {
            facts.push(("Signer", Cell::text(&signer.subject)));
            facts.push(("Organization", Cell::text(&signer.organization)));
            facts.push(("Issuer", Cell::text(&signer.issuer)));
            let dates = concat(&[&signer.not_before, " to ", &signer.not_after]);
            facts.push(("Certificate validity", Cell::text(&dates)));
        }
        let time = match &signature.time {
            TimeStamp::None => "None",
            TimeStamp::At(time) => &format!("{time}, not verified"),
            TimeStamp::Several => "Not known",
        };
        facts.push(("Time stamp", Cell::text(time)));
    }
    page.facts(facts)?;

    let data = |name: &'static str| {
        without_failed(manifest, checks).filter_map(move |(assertion, check)| {
            match &assertion.content {
                Content::Data(data) if assertion.is(name) => Some((data, check)),
                _ => None,
            }
        })
    };
    let actions = data("c2pa.actions")
        .filter_map(|(data, check)| Some((data.get("actions")?.items(), check)))
        .flat_map(|(actions, check)| actions.iter().map(move |action| action_row(action, check)));
    let actions = collect(actions.map(Ok))?;
    if !actions.is_empty() {
        page.heading(2, "Actions")?;
        page.table(
            &["Action", "Time", "Program", "Source type", "Check"],
            actions,
        )?;
    }
    let ingredients = data("c2pa.ingredient");
    let ingredients = ingredients.map(|(ingredient, check)| ingredient_row(ingredient, check));
    let ingredients = collect(ingredients.map(Ok))?;
    if !ingredients.is_empty() {
        page.heading(2, "Ingredients")?;
        page.table(
            &["Title", "Format", "Relationship", "Manifest", "Check"],
            ingredients,
        )?;
    }
    if manifest.assertions.is_empty() {
        return Ok(());
    }
    page.heading(2, "Assertions")?;
    let assertions = manifest.assertions.iter().zip(checks.iter().copied());
    let rows = assertions.map(|(assertion, check)| {
        let content = match &assertion.content {
            _ if check == Check::Failed => String::new(),
            Content::Data(_) => "Data".to_owned(),
            Content::File { media_type, len } => {
                concat(&[media_type, ", ", &count(*len, "byte", "bytes")])
            }
            Content::Other => "Other".to_owned(),
        };
        vec![
            Cell::code(assertion.label),
            Cell::text(&content),
            check_cell(check),
        ]
    });
    page.table(&["Assertion", "Content", "Check"], rows)?;
    for (assertion, _) in without_failed(manifest, checks) {
        write_data(assertion, page)?;
    }
    Ok(())
}

fn field<'v>(value: &'v Value, name: &str) -> &'v str {
    let field = value.get(name).and_then(Value::as_text);
    field.unwrap_or_default()
}

fn check_cell(check: Check) -> Cell {
    Cell::text(match check {
        Check::Match => "",
        Check::Failed => "failed",
        Check::NotChecked => "not checked",
    })
}

fn action_row(action: &Value, check: Check) -> Vec<Cell> {
    // The agent is a text, or from version 2 a map with a name and a version.
    let program = match action.get("softwareAgent") {
        Some(agent @ Value::Map(_)) => {
            let text = concat(&[field(agent, "name"), " ", field(agent, "version")]);
            copy(text.trim())
        }
        _ => copy(field(action, "softwareAgent")),
    };
    let source = field(action, "digitalSourceType");
    vec![
        Cell::code(field(action, "action")),
        Cell::text(field(action, "when")),
        Cell::text(&program),
        Cell::text(source.rsplit('/').next().unwrap_or(source)),
        check_cell(check),
    ]
}

fn ingredient_row(ingredient: &Value, check: Check) -> Vec<Cell> {
    let label = ingredient_manifest(ingredient).map(|manifest| field(manifest, "url"));
    let label = label.and_then(|url| url.rsplit('/').next());
    vec![
        Cell::text(field(ingredient, "dc:title")),
        Cell::text(field(ingredient, "dc:format")),
        Cell::text(field(ingredient, "relationship")),
        Cell::code(label.unwrap_or_default()),
        check_cell(check),
    ]
}

/// Writes the data of an assertion that has no table of its own.
fn write_data(assertion: &Assertion<'_>, page: &mut Page<'_>) -> Result<(), Failure> {
    let Content::Data(data) = &assertion.content else {
        return Ok(());
    };
    if assertion.is("c2pa.actions") || assertion.is("c2pa.ingredient") {
        return Ok(());
    }
    page.heading(3, assertion.label)?;
    check_fuel(output_units(shown_units(data)))?;
    for block in blocks(data, 0) {
        page.block(block)?;
    }
    Ok(())
}

/// The `items` of a list. Without the memory for them, the run ends, and this gives no item.
fn collect_or_stop(items: impl Iterator<Item = Vec<Block>>) -> Vec<Vec<Block>> {
    collect(items.map(Ok)).unwrap_or_default()
}

fn inlines(value: &Value) -> Vec<Inline> {
    match value {
        Value::Int(number) => words(&number.to_string()),
        Value::Float(number) => words(&number.to_string()),
        Value::Bool(value) => words(if *value { "true" } else { "false" }),
        Value::Null => words("null"),
        Value::Simple(23) => words("undefined"),
        Value::Simple(number) => words(&format!("simple({number})")),
        Value::Text(text) => words(text),
        Value::Bytes(bytes) if bytes.len() <= MAX_SHOWN_BYTES => {
            let mut digits = String::with_capacity(bytes.len() * 2);
            for byte in bytes {
                let _ = write!(digits, "{byte:02x}");
            }
            code(&digits)
        }
        Value::Bytes(bytes) => words(&count(bytes.len(), "byte", "bytes")),
        Value::Tag(_, value) => inlines(value),
        Value::Array(items) => words(&count(items.len(), "value", "values")),
        Value::Map(entries) => words(&count(entries.len(), "value", "values")),
    }
}

fn blocks(value: &Value, depth: usize) -> Vec<Block> {
    match value {
        Value::Tag(_, value) => blocks(value, depth),
        Value::Array(items) if depth < MAX_LIST_DEPTH && !items.is_empty() => {
            let items = items.iter().map(|item| blocks(item, depth + 1));
            vec![Block::BulletList(collect_or_stop(items))]
        }
        Value::Map(entries) if depth < MAX_LIST_DEPTH && !entries.is_empty() => {
            let items = entries.iter().map(|(key, value)| {
                let mut line = vec![Inline::Strong(inlines(key))];
                let mut nested = blocks(value, depth + 1);
                if let [Block::Plain(text)] = nested.as_mut_slice() {
                    if !text.is_empty() {
                        line.push(Inline::Space);
                        line.append(text);
                    }
                    return vec![Block::Plain(line)];
                }
                nested.insert(0, Block::Plain(line));
                nested
            });
            vec![Block::BulletList(collect_or_stop(items))]
        }
        value => vec![Block::Plain(inlines(value))],
    }
}

fn boxes_units(boxes: &Boxes<'_>) -> u64 {
    boxes.content.len() as u64 * UNITS_PER_CONTENT + superboxes_units(&boxes.superboxes)
}

fn superboxes_units(boxes: &[Superbox<'_>]) -> u64 {
    let units = fueled(boxes).map(|found| {
        UNITS_PER_BOX
            + text_units(found.name())
            + found.content.len() as u64 * UNITS_PER_CONTENT
            + superboxes_units(&found.children)
    });
    units.sum()
}

/// Writes the tree of boxes that are not a manifest store.
fn write_boxes(boxes: &Boxes<'_>, output: &mut Output) -> Result<(), Failure> {
    if boxes.superboxes.is_empty() {
        return Err(Failure::Malformed);
    }
    let mut page = Page::start(output, "JUMBF boxes")?;
    let mut items = Kept::new(tree(&boxes.superboxes));
    let content = boxes.content.iter();
    let content =
        content.map(|(kind, bytes)| vec![Block::Plain(words(&content_text(kind, bytes)))]);
    append(&mut items, collect_or_stop(content))?;
    page.block(Block::BulletList(Kept::into_inner(items)))?;
    page.finish()
}

fn content_text(kind: &[u8; 4], bytes: &[u8]) -> String {
    let kind = String::from_utf8_lossy(kind);
    format!("{kind} {}", count(bytes.len(), "byte", "bytes"))
}

fn tree(boxes: &[Superbox<'_>]) -> Vec<Vec<Block>> {
    let items = boxes.iter().map(|found| {
        let mut line = code(found.name());
        for (kind, bytes) in &found.content {
            line.extend(words(&format!(", {}", content_text(kind, bytes))));
        }
        let mut item = vec![Block::Plain(line)];
        if !found.children.is_empty() {
            item.push(Block::BulletList(tree(&found.children)));
        }
        item
    });
    collect_or_stop(items)
}
