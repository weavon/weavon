//! Bounded ZIP container, Open Packaging Conventions (OPC), media, and XML
//! parsing helpers shared across Weavon's archive-based formats (DOCX, ODT,
//! EPUB, PPTX, XLSX).
//!
//! All readers enforce [`weavon_core::Limits`] strictly without `unsafe` code,
//! panics, or direct filesystem/environment/time access.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[macro_use(cold, say)]
extern crate weavon_data;

pub mod cfb;
mod cold_tables;
mod cold_text;
pub mod fetch;
#[doc(hidden)]
pub mod gather;
pub mod image;
pub mod mathml;
pub mod media;
pub mod message;
pub mod mime;
pub mod omml;
pub mod omml_tex;
pub mod ooxml;
pub mod opc;
pub mod xml;
pub mod zip;
