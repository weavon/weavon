use weavon_archive::xml::XmlElement;
use weavon_ast::{Inline, Meta, MetaValue};
use weavon_plugin_kit::doc::{DocumentWriter, concat, copy, meta_text};
use weavon_plugin_kit::markup::{Dialect, Role, Walker};
use weavon_plugin_kit::work::Kept;
use weavon_plugin_kit::xml::{attr, child, find, text};
use weavon_plugin_sdk::{Failure, Output};

struct S1000d;

impl Dialect for S1000d {
    fn role(&self, element: &XmlElement) -> Role {
        match element.name.local.as_str() {
            "identAndStatusSection"
            | "applic"
            | "noConds"
            | "noSupportEquips"
            | "noSupplies"
            | "noSpares"
            | "noSafety"
            | "colspec"
            | "spanspec"
            | "definitionListHeader"
            | "indexFlag" => Role::Skip,
            "levelledPara" | "figure" | "multimedia" => Role::Section,
            "title" => Role::Title,
            "para"
            | "warningAndCautionPara"
            | "notePara"
            | "attentionListItemPara"
            | "preliminaryRqmts"
            | "closeRqmts"
            | "reqCond"
            | "reqCondNoRef"
            | "reqCondDm" => Role::Para,
            "warning" | "caution" | "note" => Role::Quote,
            "proceduralStep" => Role::Step,
            "randomList" | "attentionRandomList" => Role::List { ordered: false },
            "sequentialList" | "attentionSequentialList" => Role::List { ordered: true },
            "listItem" | "attentionRandomListItem" | "attentionSequentialListItem" => Role::Item,
            "definitionList" => Role::Definitions,
            "listItemTerm" => Role::Term,
            "listItemDefinition" => Role::Definition,
            "table" => Role::Table,
            "thead" => Role::TableHead,
            "row" => Role::Row,
            "entry" => Role::Cell,
            "graphic" | "symbol" => Role::Image("infoEntityIdent"),
            "emphasis" => match attr(element, "emphasisType") {
                Some("em02") => Role::Emph,
                Some("em03") => Role::Underline,
                Some("em05") => Role::Strike,
                _ => Role::Strong,
            },
            "subScript" => Role::Subscript,
            "superScript" => Role::Superscript,
            "verbatimText" => Role::CodeSpan,
            "footnote" => Role::Note,
            "internalRef" => Role::Span("internal-ref"),
            "dmRef" => Role::Custom,
            _ => Role::Transparent,
        }
    }

    fn custom(&self, element: &XmlElement) -> Vec<Inline> {
        find(element, "dmCode")
            .map(data_module_code)
            .map(|code| vec![Inline::Str(code.into())])
            .unwrap_or_default()
    }
}

/// The data module code of a `dmCode` element (S1000D chapter 4.3).
fn data_module_code(element: &XmlElement) -> String {
    let part = |name: &str| attr(element, name).unwrap_or_default();
    let (separator, learn) = match attr(element, "learnCode") {
        Some(learn) => ("-", concat(&[learn, part("learnEventCode")])),
        None => ("", String::new()),
    };
    concat(&[
        "DMC-",
        part("modelIdentCode"),
        "-",
        part("systemDiffCode"),
        "-",
        part("systemCode"),
        "-",
        part("subSystemCode"),
        part("subSubSystemCode"),
        "-",
        part("assyCode"),
        "-",
        part("disassyCode"),
        part("disassyCodeVariant"),
        "-",
        part("infoCode"),
        part("infoCodeVariant"),
        "-",
        part("itemLocationCode"),
        separator,
        &learn,
    ])
}

fn meta(root: &XmlElement) -> Kept<Meta> {
    let mut meta = Kept::new(Meta::default());
    let Some(status) = child(root, "identAndStatusSection") else {
        return meta;
    };
    let fields = [("techName", "title"), ("infoName", "subtitle")];
    for (local, key) in fields {
        if let Some(value) = find(status, local).and_then(|element| meta_text(&text(element))) {
            meta.insert(key, value);
        }
    }
    if let Some(code) = find(status, "dmCode") {
        meta.insert(
            "identifier",
            MetaValue::MetaString(data_module_code(code).into()),
        );
    }
    if let Some(issue) = find(status, "issueDate") {
        let part = |name: &str| attr(issue, name).unwrap_or_default();
        let date = concat(&[part("year"), "-", part("month"), "-", part("day")]);
        meta.insert("date", MetaValue::MetaString(date.into()));
    }
    if let Some(language) = find(status, "language") {
        let lang = match (
            attr(language, "languageIsoCode"),
            attr(language, "countryIsoCode"),
        ) {
            (Some(language), Some(country)) => concat(&[language, "-", country]),
            (Some(language), None) => copy(language),
            _ => String::new(),
        };
        if !lang.is_empty() {
            meta.insert("lang", MetaValue::MetaString(lang.into()));
        }
    }
    meta
}

pub(crate) fn write(root: &XmlElement, output: &mut Output) -> Result<(), Failure> {
    let mut doc = DocumentWriter::start(output, meta(root))?;
    if let Some(content) = child(root, "content") {
        Walker::new(&S1000d).write(&content.children, 1, &mut doc)?;
    }
    doc.finish()
}
