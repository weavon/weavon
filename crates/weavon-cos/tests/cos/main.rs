//! The tests of the object syntax, the cross-reference chain, the object
//! streams, the filters, the repair scan, the cancel checks, the
//! incremental writer, the reads of a large file, the page tree, the page
//! edits and the new files of the page operations.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture error must stop the test"
)]

mod assemble;
mod cancel;
mod claims;
mod common;
mod counted;
mod edit;
mod filters;
mod footer;
mod form_tags;
mod forms;
mod import;
mod incremental;
mod merge_tags;
mod objstm;
mod optimize;
mod pages;
mod pdfx;
mod poppler;
mod random_access;
mod raw;
mod redact;
mod redact_channels;
mod redact_counts;
mod redact_hidden;
mod redact_images;
mod redact_limits;
mod redact_profiles;
mod redact_region;
mod redact_security;
mod redact_tags;
mod remaining;
mod repair;
mod revision;
mod stamp;
mod structure;
mod syntax;
mod verify;
mod xref;
