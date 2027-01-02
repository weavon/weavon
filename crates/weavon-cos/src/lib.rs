#![cfg_attr(
    not(feature = "document"),
    doc = "Without the `document` feature, only the PDF header version is available."
)]
#![cfg_attr(feature = "document", doc = include_str!("document.md"))]
#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod header;
pub use header::Version;

#[cfg(feature = "document")]
#[macro_use(cold, say)]
extern crate weavon_data;

#[cfg(feature = "document")]
mod assemble;
#[cfg(feature = "document")]
mod cmap;
#[cfg(feature = "document")]
mod cold_text;
#[cfg(feature = "document")]
mod content;
#[cfg(feature = "document")]
mod cursor;
#[cfg(feature = "document")]
mod dests;
#[cfg(feature = "document")]
mod doc;
#[cfg(feature = "document")]
mod edit;
#[cfg(feature = "document")]
mod encoding;
#[cfg(feature = "document")]
mod error;
#[cfg(feature = "document")]
mod filters;
#[cfg(feature = "document")]
mod font;
#[cfg(feature = "document")]
mod forms;
#[cfg(feature = "document")]
pub(crate) use weavon_core::gather;
#[cfg(feature = "document")]
mod geometry;
#[cfg(feature = "document")]
mod hyphen;
#[cfg(feature = "document")]
mod incremental;
#[cfg(feature = "document")]
mod layers;
#[cfg(feature = "document")]
mod limits;
#[cfg(feature = "document")]
mod map;
#[cfg(feature = "document")]
mod object;
#[cfg(feature = "document")]
mod objstm;
#[cfg(feature = "document")]
mod optimize;
#[cfg(feature = "document")]
mod outline;
#[cfg(feature = "document")]
mod output;
#[cfg(feature = "document")]
mod overlay;
#[cfg(feature = "document")]
mod page_edit;
#[cfg(feature = "document")]
mod page_range;
#[cfg(feature = "document")]
mod pages;
#[cfg(feature = "document")]
mod parser;
#[cfg(feature = "document")]
mod pdfx;
#[cfg(feature = "document")]
mod raw;
#[cfg(feature = "document")]
pub mod read;
#[cfg(feature = "document")]
mod redact;
#[cfg(feature = "document")]
mod repair;
#[cfg(feature = "document")]
mod revision;
#[cfg(feature = "document")]
mod rewrite;
#[cfg(feature = "document")]
mod serialize;
#[cfg(feature = "document")]
mod sort;
#[cfg(feature = "document")]
mod stamp;
#[cfg(feature = "document")]
mod stamp_font;
#[cfg(feature = "document")]
mod stream;
#[cfg(feature = "document")]
mod syntax;
#[cfg(feature = "document")]
mod tables;
#[cfg(feature = "document")]
mod text;
#[cfg(feature = "document")]
mod xref;

#[cfg(feature = "document")]
pub use {
    assemble::{TagSources, extract_pages, merge_documents, merge_tags, repair_document},
    doc::CosDoc,
    edit::{
        InfoKey, Rect, Rotation, Turn, crop_pages, rect_of, reorder_pages, rotate_pages, set_info,
    },
    encoding::{BaseEncoding, glyph_text},
    error::CosError,
    filters::{DataEnd, Filter, FilterParms, flate_len},
    font::StandardFont,
    forms::{
        FieldKind, FieldOption, FieldValue, FillOptions, FillValue, FormField, Widget, drawn_text,
        fill_form, list_form_fields,
    },
    hyphen::{should_dehyphenate_line_break, should_preserve_compound_hyphen},
    incremental::IncrementalWriter,
    limits::{CosLimits, Limit},
    object::{Dict, Indirect, Name, ObjRef, Object, PdfString, StreamRef, StringForm},
    optimize::{OptimizeOptions, OptimizeStats, optimize_pdf},
    page_range::{PageRange, PageRangeError},
    pages::Page,
    parser::{parse_object, parse_object_at, parse_raw_object, parse_raw_object_at},
    pdfx::{
        CheckFinding, CheckSeverity, FacturXFinding, FacturXReport, FacturXRuleId, PdfAClaim,
        PdfXFinding, PdfXProfile, PdfXReport, PdfXRuleId, StandardClaims, Xmp, check_facturx,
        check_pdfx, check_pdfx_source, remove_claims, unshared_claims,
    },
    raw::{RawDict, RawNumber, RawObject},
    redact::{
        LeakPlace, PdfAudit, RedactOptions, RedactStats, RedactTarget, RedactionLeak,
        RedactionReport, RemainingText, audit_text, count_text_matches, redact_pdf, remaining_text,
        verify_redaction,
    },
    repair::object_header,
    revision::{Anomaly, AnomalyKind},
    serialize::{write_object, write_raw_object},
    stamp::{
        ImageStamp, Layer, Placement, Stamp, StampContent, StampImage, TextStamp, stamp_pages,
    },
    stamp_font::{EmbeddedFont, FontFormat, StampFont},
    syntax::{Lexer, OpenString, ParsePolicy, Token, is_delimiter, is_whitespace},
    xref::{Revision, StreamRow, TableRow, XrefEntry, XrefKind, stream_rows},
};
