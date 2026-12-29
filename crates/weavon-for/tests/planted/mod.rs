pub(crate) mod court;
pub(crate) mod journal;
pub(crate) mod patent;
pub(crate) mod print;

use weavon_for::FactKey;

use crate::support::{Doc, Value};

/// A submission that breaks one rule and nothing else.
pub(crate) struct Plant {
    pub(crate) destination: &'static str,
    pub(crate) rule: &'static str,
    pub(crate) submission: Doc,
}

/// Puts each changed fact into the clean submission, one plant for each entry.
pub(crate) fn plant_each(
    destination: &'static str,
    clean: &Doc,
    changes: &[(&'static str, FactKey, Value)],
) -> Vec<Plant> {
    changes
        .iter()
        .map(|(rule, key, value)| Plant {
            destination,
            rule,
            submission: clean.clone().with(*key, *value),
        })
        .collect()
}
