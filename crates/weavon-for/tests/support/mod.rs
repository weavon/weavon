#![allow(dead_code, reason = "each test file uses a part of this module")]

pub(crate) mod json;

use std::error::Error;

use weavon_for::{
    Check, CheckType, DestinationPack, DocumentFacts, Element, ExtensionCheck, FactError, FactKey,
    FileKind, Unit, builtin_pack,
};

pub(crate) type TestResult = Result<(), Box<dyn Error>>;

pub(crate) const fn v(check: CheckType) -> FactKey {
    FactKey::new(Check::Vocabulary(check))
}

pub(crate) const fn x(check: ExtensionCheck) -> FactKey {
    FactKey::new(Check::Extension(check))
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Value {
    Number(f64, Unit),
    Name(&'static str),
    Flag(bool),
}

/// The facts of a submission as an inspector would give them, where a test can replace one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Doc {
    types: Vec<&'static str>,
    absent: Vec<Element>,
    absent_files: Vec<FileKind>,
    facts: Vec<(FactKey, Value)>,
}

impl Doc {
    pub(crate) fn new(facts: &[(FactKey, Value)]) -> Self {
        Self {
            facts: facts.to_vec(),
            ..Self::default()
        }
    }

    pub(crate) fn typed(mut self, types: &[&'static str]) -> Self {
        self.types.extend(types);
        self
    }

    pub(crate) fn without(mut self, element: Element) -> Self {
        self.absent.push(element);
        self
    }

    pub(crate) fn without_file(mut self, file_kind: FileKind) -> Self {
        self.absent_files.push(file_kind);
        self
    }

    pub(crate) fn with(mut self, key: FactKey, value: Value) -> Self {
        self.facts.retain(|(other, _)| *other != key);
        self.facts.push((key, value));
        self
    }

    pub(crate) fn missing(mut self, key: FactKey) -> Self {
        self.facts.retain(|(other, _)| *other != key);
        self
    }

    pub(crate) fn facts(&self) -> Result<DocumentFacts, FactError> {
        let mut facts = DocumentFacts::new("submission.pdf");
        for name in &self.types {
            facts.declare_type(name)?;
        }
        for element in &self.absent {
            facts.declare_absent(*element);
        }
        for file_kind in &self.absent_files {
            facts.declare_no_file(*file_kind);
        }
        for (key, value) in &self.facts {
            match value {
                Value::Number(number, unit) => facts.measure(*key, *number, *unit)?,
                Value::Name(name) => facts.name(*key, name)?,
                Value::Flag(present) => facts.flag(*key, *present)?,
            }
        }
        Ok(facts)
    }
}

pub(crate) fn pack(id: &str) -> Result<&'static DestinationPack<'static>, Box<dyn Error>> {
    builtin_pack(id).ok_or_else(|| format!("no destination {id}").into())
}
