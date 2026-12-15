//! The objects of a PDF file, the P6 plane of ADR 0005.
//!
//! [`CosDocument`] reads a PDF file through a
//! [`ByteSource`](weavon_core::byte_source::ByteSource). It reads the
//! header, the tail and the cross-reference sections when it opens, and
//! each object only when a caller asks for it. So a caller can read page
//! 5000 of a large file and read a small part of its bytes.
//! [`CosLimits`] bounds each size, each depth and the bytes of all reads.
//!
//! [`IncrementalWriter`] appends one revision to a file. The original bytes
//! stay unchanged at the start of the output. The writer opens its output
//! again and checks each change before it returns the output.
//!
//! The crate reads no encrypted file, and it does no system access.
//!
//! ```
//! use weavon_cos::{CosDocument, CosLimits, CosValue, IncrementalWriter};
//!
//! let pdf = b"%PDF-1.7\n\
//! 1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
//! 2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
//! 3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n\
//! xref\n0 4\n\
//! 0000000000 65535 f\r\n\
//! 0000000009 00000 n\r\n\
//! 0000000058 00000 n\r\n\
//! 0000000115 00000 n\r\n\
//! trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n186\n%%EOF\n";
//!
//! let mut document = CosDocument::open_bytes(pdf, CosLimits::default())?;
//! assert_eq!(document.page_count()?, 1);
//! assert_eq!(document.page(0)?.media_box, Some([0.0, 0.0, 612.0, 792.0]));
//!
//! let mut writer = IncrementalWriter::open(pdf, None, CosLimits::default())?;
//! let info = writer.alloc_id()?;
//! let title = [(b"Title".to_vec(), CosValue::String(b"Report".to_vec()))];
//! writer.set_object(info, CosValue::Dict(title.into_iter().collect()))?;
//! writer.set_trailer_entry(b"Info".to_vec(), CosValue::Ref(info))?;
//! let output = writer.finish_and_verify()?;
//! assert_eq!(&output.bytes[..pdf.len()], pdf);
//! # Ok::<(), weavon_cos::CosError>(())
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod document;
mod error;
mod filter;
mod lexer;
mod limits;
mod object;
mod pages;
mod parser;
mod predictor;
mod serialize;
mod writer;
mod xref;

pub use document::CosDocument;
pub use error::{CosError, CosErrorKind};
pub use limits::CosLimits;
pub use object::{CosStream, CosValue, Dict, ObjId, StreamData};
pub use pages::PageHandle;
pub use writer::{IncrementalOutput, IncrementalWriter};
pub use xref::{XrefKind, XrefRevision};
