//! Default visibility of optional content (ISO 32000-1, clause 8.11).

use std::collections::HashSet;

use super::Document;
use super::lex::{Dict, Object, get};

#[derive(Default)]
pub(super) struct Layers {
    base_hidden: bool,
    exceptions: HashSet<u32>,
}

impl Layers {
    pub(super) fn read(document: &Document<'_>) -> Self {
        let config = document
            .catalog()
            .and_then(|catalog| document.resolve_dict(get(catalog, "OCProperties")))
            .and_then(|properties| document.resolve_dict(get(properties, "D")));
        let Some(config) = config else {
            return Self::default();
        };
        let mut layers = Self {
            base_hidden: document.value(config, "BaseState").and_then(Object::name) == Some("OFF"),
            exceptions: HashSet::new(),
        };
        for (key, hidden) in [("ON", false), ("OFF", true)] {
            if let Some(Object::Array(groups)) = document.value(config, key) {
                for group in groups {
                    if let Object::Ref(number) = group {
                        if hidden == layers.base_hidden {
                            layers.exceptions.remove(number);
                        } else {
                            layers.exceptions.insert(*number);
                        }
                    }
                }
            }
        }
        layers
    }

    fn hidden(&self, reference: &Object) -> bool {
        match reference {
            Object::Ref(number) => self.base_hidden != self.exceptions.contains(number),
            _ => self.base_hidden,
        }
    }
}

impl Document<'_> {
    pub(super) fn properties<'d>(
        &'d self,
        resources: Option<&'d Dict>,
        operands: &'d [Object],
    ) -> Option<&'d Object> {
        match operands.get(1)? {
            Object::Name(name) => get(self.resolve_dict(get(resources?, "Properties"))?, name),
            object => Some(object),
        }
    }

    pub(super) fn hidden_layer(&self, reference: Option<&Object>) -> bool {
        let (Some(reference), Some(dict)) = (reference, self.resolve_dict(reference)) else {
            return false;
        };
        if self.value(dict, "Type").and_then(Object::name) == Some("OCG") {
            return self.layers.hidden(reference);
        }
        let Some(groups) = get(dict, "OCGs") else {
            return false;
        };
        let members = self
            .resolve(groups)
            .array()
            .unwrap_or_else(|| std::slice::from_ref(groups));
        if members.is_empty() {
            return false;
        }
        let mut hidden = members.iter().map(|group| self.layers.hidden(group));
        match self.value(dict, "P").and_then(Object::name) {
            Some("AllOn") => hidden.any(|off| off),
            Some("AnyOff") => !hidden.any(|off| off),
            Some("AllOff") => !hidden.all(|off| off),
            _ => hidden.all(|off| off),
        }
    }
}

#[derive(Default)]
pub(super) struct MarkedContent {
    /// Depth from the first hidden group, including ordinary nested marks.
    hidden_depth: usize,
}

impl MarkedContent {
    pub(super) fn hidden(
        &mut self,
        document: &Document<'_>,
        operator: &str,
        operands: &[Object],
        resources: Option<&Dict>,
    ) -> bool {
        match operator {
            "EMC" => self.hidden_depth = self.hidden_depth.saturating_sub(1),
            "BDC" | "BMC" if self.hidden_depth != 0 => self.hidden_depth += 1,
            "BDC"
                if operands.first().and_then(Object::name) == Some("OC")
                    && document.hidden_layer(document.properties(resources, operands)) =>
            {
                self.hidden_depth = 1
            }
            _ => {}
        }
        self.hidden_depth != 0
    }
}
