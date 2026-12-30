//! Writes a scene as the parts of a DOCX file.
//!
//! The output is a function of the scene and the options: the same input gives
//! the same bytes.

mod drawing;
mod fonts;
mod format;
mod ids;
mod numbering;
mod package;
mod section;
mod settings;
mod story;
mod styles;
mod table;
mod zip;

use std::error::Error;
use std::fmt;

pub use package::{Package, Part};

use crate::model::{SceneJob, SectionProps};
use crate::xml_write::XmlWriter;
use story::Emitter;

/// What the writer does beyond the scene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmitOptions {
    /// Gives each paragraph a `w14:paraId`, so that a later version of the file
    /// can be matched to this one.
    pub paragraph_ids: bool,
    /// The largest size of one XML part, in bytes.
    pub max_part_bytes: usize,
}

impl Default for EmitOptions {
    fn default() -> Self {
        Self {
            paragraph_ids: true,
            max_part_bytes: 512 << 20,
        }
    }
}

/// A scene that no DOCX file can hold.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EmitError {
    /// A file count, size or offset exceeds the limits of classic ZIP.
    ArchiveTooLarge,
    /// The package has no main document.
    MissingDocument,
    /// A root part has an invalid name, relationship, content type or XML.
    InvalidPart {
        /// The name of the part.
        part: String,
    },
    /// Word does not open a table with more than 63 columns.
    TableTooWide {
        /// The number of columns.
        columns: usize,
    },
    /// Tables or links are inside each other to a larger depth than the writer
    /// allows.
    NestedTooDeep {
        /// The largest depth.
        limit: u32,
    },
    /// A part is larger than [`EmitOptions::max_part_bytes`].
    PartTooLarge {
        /// The name of the part.
        part: String,
    },
}

impl fmt::Display for EmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ArchiveTooLarge => f.write_str("the document exceeds the limits of classic ZIP"),
            Self::MissingDocument => f.write_str("the package has no main document"),
            Self::InvalidPart { part } => write!(f, "invalid or duplicate package part {part:?}"),
            Self::TableTooWide { columns } => write!(
                f,
                "a table has {columns} columns, and Word opens tables with at most 63"
            ),
            Self::NestedTooDeep { limit } => {
                write!(
                    f,
                    "tables or links are nested more than {limit} levels deep"
                )
            }
            Self::PartTooLarge { part } => write!(f, "{part} is larger than the size limit"),
        }
    }
}

impl Error for EmitError {}

/// Tables in tables, and links in bookmarks. Word itself stops far before this.
const MAX_DEPTH: u32 = 64;

impl SceneJob<'_> {
    /// Writes all parts of the file.
    ///
    /// # Errors
    ///
    /// Gives an error when no DOCX file can hold the scene.
    pub fn write(&self, options: &EmitOptions) -> Result<Package, EmitError> {
        Emitter::new(self.scene, options).package()
    }

    /// The part `word/styles.xml`.
    ///
    /// # Errors
    ///
    /// Gives an error when the part is larger than its limit.
    pub fn styles_xml(&self, options: &EmitOptions) -> Result<Vec<u8>, EmitError> {
        styles::part(self.scene, options)
    }

    /// The part `word/numbering.xml`, or `None` when the document has no list.
    ///
    /// # Errors
    ///
    /// Gives an error when the part is larger than its limit.
    pub fn numbering_xml(&self, options: &EmitOptions) -> Result<Option<Vec<u8>>, EmitError> {
        numbering::part(self.scene, options)
    }

    /// The part `word/settings.xml`.
    ///
    /// # Errors
    ///
    /// Gives an error when the part is larger than its limit.
    pub fn settings_xml(&self, options: &EmitOptions) -> Result<Vec<u8>, EmitError> {
        settings::part(self.scene, options)
    }

    /// The `w:sectPr` element of the first section, without the references to its
    /// headers and footers. The prefix `w` has no declaration in it.
    pub fn section_xml(&self) -> String {
        let default = SectionProps::default();
        let props = self
            .scene
            .sections
            .first()
            .map_or(&default, |section| &section.props);
        let mut xml = XmlWriter::fragment();
        section::properties(&mut xml, props, &[]);
        xml.into_fragment()
    }
}

/// Ends a part that has no relationships.
fn finish(xml: XmlWriter, part: &str) -> Result<Vec<u8>, EmitError> {
    xml.finish().ok_or_else(|| EmitError::PartTooLarge {
        part: part.to_owned(),
    })
}
