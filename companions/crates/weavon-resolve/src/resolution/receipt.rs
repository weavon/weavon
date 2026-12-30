use crate::json::{Fields, Json};
use crate::locator::Locator;
use crate::names::{Sha256Digest, wire_enum};
use crate::selection::Revision;

wire_enum! {
    /// Where an edit wrote its result.
    pub enum WriteMode {
        /// To a different file.
        Copy => "copy",
        /// To the file that it read.
        InPlace => "in_place",
    }
}

/// One part that an edit changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditChange {
    /// The edit replaced the content of a part.
    Replaced {
        /// The part in the base revision.
        address: Locator,
        /// The digest of the content before the edit.
        before: Sha256Digest,
        /// The digest of the content after the edit.
        after: Sha256Digest,
    },
    /// The edit added a part.
    Inserted {
        /// The part in the result revision.
        address: Locator,
        /// The digest of the new content.
        after: Sha256Digest,
    },
    /// The edit removed a part.
    Removed {
        /// The part in the base revision.
        address: Locator,
        /// The digest of the content that the edit removed.
        before: Sha256Digest,
    },
}

/// A part that kept its content and got a new locator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressMove {
    /// The locator in the base revision.
    pub old: Locator,
    /// The locator in the result revision.
    pub new: Locator,
}

/// What an edit changed, from a base revision to a result revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    /// The revision that the edit read.
    pub base: Revision,
    /// The revision that the edit wrote.
    pub result: Revision,
    /// Where the edit wrote its result.
    pub write: Option<WriteMode>,
    /// The changed parts, in the order of the edit.
    pub changes: Vec<EditChange>,
    /// The parts with a new locator, in the order of the edit.
    pub moves: Vec<AddressMove>,
}

impl Receipt {
    pub(super) fn json(&self) -> Json {
        Fields::default()
            .with("schema", Json::text("weavon.receipt"))
            .with("schema_version", Json::text("1.0"))
            .with("base", self.base.json())
            .with("result", self.result.json())
            .with_some("write", self.write.map(Json::text))
            .with("changes", Json::array(&self.changes, EditChange::json))
            .with(
                "moves",
                Json::array(&self.moves, |moved| {
                    Fields::default()
                        .with("old", Json::text(&moved.old))
                        .with("new", Json::text(&moved.new))
                        .object()
                }),
            )
            .object()
    }
}

impl EditChange {
    fn json(&self) -> Json {
        let (change, address, before, after) = match self {
            EditChange::Replaced {
                address,
                before,
                after,
            } => ("replace", address, Some(before), Some(after)),
            EditChange::Inserted { address, after } => ("insert", address, None, Some(after)),
            EditChange::Removed { address, before } => ("remove", address, Some(before), None),
        };
        Fields::default()
            .with("change", Json::text(change))
            .with("address", Json::text(address))
            .with_some("before", before.map(Json::text))
            .with_some("after", after.map(Json::text))
            .object()
    }
}
