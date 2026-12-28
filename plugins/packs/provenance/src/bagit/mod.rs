//! BagIt packages (RFC 8493). A bag is a folder with payload files in `data/`,
//! and manifests with a digest of each file. The plugin reads a bag in a ZIP
//! archive, in a tar archive, or in a tar archive with gzip compression. It
//! also reads a single manifest.

mod build;
pub mod manifest;
mod page;
mod source;
mod tar;
mod verify;

pub use build::{BagBuilder, Payload};
pub use verify::{Check, FileReport, Report, Summary, verify};

pub(crate) use page::{write, write_manifest};
pub(crate) use source::is_gzip;
pub(crate) use tar::is_tar;
