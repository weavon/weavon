use weavon_plugin_kit::json::JsonValue;

use super::field;
use crate::finding::Findings;

/// One document of a privilege log, which a party holds back or redacts.
/// Each field can be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// The control number or the Bates number of the document.
    pub control_number: String,
    /// The date of the document.
    pub date: String,
    /// The type of the document, for example `email`.
    pub kind: String,
    /// The person who wrote the document.
    pub author: String,
    /// The recipients, with commas between them.
    pub recipients: String,
    /// The basis of the claim, for example `Attorney-client`.
    pub basis: String,
    /// The treatment, for example `Withheld` or `Redacted`.
    pub treatment: String,
    /// The description, which must not show the content that the privilege
    /// protects.
    pub description: String,
}

impl Entry {
    pub(super) fn read(item: &JsonValue<'_>) -> Entry {
        Entry {
            control_number: field(item, "control_number"),
            date: field(item, "date"),
            kind: field(item, "type"),
            author: field(item, "author"),
            recipients: field(item, "recipients"),
            basis: field(item, "basis"),
            treatment: field(item, "treatment"),
            description: field(item, "description"),
        }
    }

    pub(super) fn fields(&self) -> Vec<(&str, &str)> {
        vec![
            ("control_number", &self.control_number),
            ("date", &self.date),
            ("type", &self.kind),
            ("author", &self.author),
            ("recipients", &self.recipients),
            ("basis", &self.basis),
            ("treatment", &self.treatment),
            ("description", &self.description),
        ]
    }

    pub(super) fn check(&self, findings: &mut Findings) {
        let item = match self.control_number.as_str() {
            "" => "(no control number)",
            number => number,
        };
        for (name, value) in [
            ("control number", &self.control_number),
            ("basis", &self.basis),
            ("description", &self.description),
        ] {
            if value.trim().is_empty() {
                let text = format!("The entry of the privilege log has no {name}.");
                findings.error(item, text);
            }
        }
        for (name, value) in [("date", &self.date), ("author", &self.author)] {
            if value.trim().is_empty() {
                let text = format!("The entry of the privilege log has no {name}.");
                findings.warning(item, text);
            }
        }
    }
}
