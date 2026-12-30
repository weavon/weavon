use crate::json::Writer;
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
    pub(super) fn write_json(&self, w: &mut Writer) {
        w.str("schema", "weavon.receipt");
        w.str("schema_version", "1.0");
        w.begin_obj("base");
        self.base.write_json(w);
        w.end_obj();
        w.begin_obj("result");
        self.result.write_json(w);
        w.end_obj();
        if let Some(write) = self.write {
            w.str("write", write.as_str());
        }
        w.begin_arr("changes");
        for change in &self.changes {
            w.arr_obj();
            change.write_json(w);
            w.end_obj();
        }
        w.end_arr();
        w.begin_arr("moves");
        for moved in &self.moves {
            w.arr_obj();
            w.display("old", &moved.old);
            w.display("new", &moved.new);
            w.end_obj();
        }
        w.end_arr();
    }
}

impl EditChange {
    fn write_json(&self, w: &mut Writer) {
        let (change, address, before, after) = match self {
            EditChange::Replaced {
                address,
                before,
                after,
            } => ("replace", address, Some(before), Some(after)),
            EditChange::Inserted { address, after } => ("insert", address, None, Some(after)),
            EditChange::Removed { address, before } => ("remove", address, Some(before), None),
        };
        w.str("change", change);
        w.display("address", address);
        if let Some(before) = before {
            w.display("before", before);
        }
        if let Some(after) = after {
            w.display("after", after);
        }
    }
}
