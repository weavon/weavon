//! An owned font with its parsed index.

use std::fmt;
use std::sync::{Arc, OnceLock};

use crate::error::{FontError, FontLimits};
use crate::face::{Face, FaceIndex, OutlineFormat};

/// A parsed font with owned or static bytes.
///
/// The value keeps the table index next to the bytes, so [`FaceData::face`]
/// gives a [`Face`] without parsing again. A [`crate::FontStack`] holds
/// `Arc<FaceData>` values.
pub struct FaceData {
    bytes: FontBytes,
    idx: FaceIndex,
    family_name: Option<String>,
    postscript_name: Option<String>,
    #[cfg(feature = "shaper-harfrust")]
    shaper: OnceLock<Option<harfrust::Font>>,
}

enum FontBytes {
    Owned(Arc<Vec<u8>>),
    Static {
        bytes: &'static [u8],
        shared: OnceLock<Arc<Vec<u8>>>,
    },
}

impl fmt::Debug for FaceData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FaceData")
            .field("len", &self.bytes().len())
            .field("family_name", &self.family_name)
            .field("postscript_name", &self.postscript_name)
            .finish()
    }
}

impl FaceData {
    /// Parses a font from owned bytes.
    ///
    /// # Errors
    ///
    /// Returns the error of [`Face::parse`].
    pub fn new(bytes: Vec<u8>, limits: &FontLimits) -> Result<Self, FontError> {
        Self::from_arc(Arc::new(bytes), limits)
    }

    /// Parses a font from shared bytes.
    ///
    /// # Errors
    ///
    /// Returns the error of [`Face::parse`].
    pub fn from_arc(bytes: Arc<Vec<u8>>, limits: &FontLimits) -> Result<Self, FontError> {
        Self::from_arc_index(bytes, 0, limits)
    }

    /// Parses the face at `index` of a font collection from owned bytes.
    ///
    /// # Errors
    ///
    /// Returns the error of [`Face::parse_index`].
    pub fn new_index(bytes: Vec<u8>, index: usize, limits: &FontLimits) -> Result<Self, FontError> {
        Self::from_arc_index(Arc::new(bytes), index, limits)
    }

    /// Parses the face at `index` of a font collection from shared bytes.
    /// Several faces of one collection can share the same bytes.
    ///
    /// # Errors
    ///
    /// Returns the error of [`Face::parse_index`].
    pub fn from_arc_index(
        bytes: Arc<Vec<u8>>,
        index: usize,
        limits: &FontLimits,
    ) -> Result<Self, FontError> {
        Self::parse(FontBytes::Owned(bytes), index, limits)
    }

    /// Parses a font from a static buffer.
    ///
    /// # Errors
    ///
    /// Returns the error of [`Face::parse`].
    pub fn from_static(bytes: &'static [u8], limits: &FontLimits) -> Result<Self, FontError> {
        Self::parse(
            FontBytes::Static {
                bytes,
                shared: OnceLock::new(),
            },
            0,
            limits,
        )
    }

    fn parse(bytes: FontBytes, index: usize, limits: &FontLimits) -> Result<Self, FontError> {
        let data = match &bytes {
            FontBytes::Owned(data) => data.as_slice(),
            FontBytes::Static { bytes, .. } => bytes,
        };
        let face = Face::parse_index(data, index, limits)?;
        let idx = face.idx;
        let family_name = face.family_name();
        let postscript_name = face.postscript_name();
        Ok(Self {
            bytes,
            idx,
            family_name,
            postscript_name,
            #[cfg(feature = "shaper-harfrust")]
            shaper: OnceLock::new(),
        })
    }

    /// Returns the parsed font.
    pub fn face(&self) -> Face<'_> {
        Face {
            data: self.bytes(),
            idx: self.idx,
        }
    }

    #[cfg(feature = "shaper-harfrust")]
    pub(crate) fn shaper(&self) -> Result<&harfrust::Font, FontError> {
        if self.shaper.get().is_none() {
            crate::shape_harfrust::check_subtables(&self.face())?;
        }
        let index = u32::try_from(self.idx.face_index).unwrap_or(u32::MAX);
        self.shaper
            .get_or_init(|| {
                let bytes: Arc<Vec<u8>> = Arc::clone(self.shared_bytes());
                harfrust::Font::new(bytes as Arc<dyn AsRef<[u8]> + Send + Sync>, index)
            })
            .as_ref()
            .ok_or_else(|| FontError::BadTable {
                tag: crate::face::tag::SFNT,
                reason: cold!("the shaper cannot read the table directory"),
            })
    }

    /// Returns the bytes of the font file. For a face of a collection, these
    /// are the bytes of the whole collection; [`Face::standalone_sfnt`]
    /// gives the face alone.
    pub fn bytes(&self) -> &[u8] {
        match &self.bytes {
            FontBytes::Owned(bytes) => bytes.as_slice(),
            FontBytes::Static { bytes, .. } => bytes,
        }
    }

    /// Returns the shared bytes of the font file. Copies static bytes on first use.
    pub fn shared_bytes(&self) -> &Arc<Vec<u8>> {
        match &self.bytes {
            FontBytes::Owned(bytes) => bytes,
            FontBytes::Static { bytes, shared } => shared.get_or_init(|| Arc::new(bytes.to_vec())),
        }
    }

    /// Returns the family name.
    pub fn family_name(&self) -> Option<&str> {
        self.family_name.as_deref()
    }

    /// Returns the PostScript name.
    pub fn postscript_name(&self) -> Option<&str> {
        self.postscript_name.as_deref()
    }

    /// Returns true when the font has CFF outlines.
    pub fn is_cff(&self) -> bool {
        self.idx.outline == OutlineFormat::Cff
    }

    /// Returns true when the font has CID-keyed CFF outlines.
    pub fn is_cid_keyed_cff(&self) -> bool {
        self.idx.cid_keyed
    }

    /// Returns true when the font has no usable vector outlines and relies on
    /// bitmap tables (`sbix`, `CBDT`/`CBLC`, or `EBDT`/`EBLC`).
    pub fn is_bitmap_only(&self) -> bool {
        self.idx.bitmap_only
    }

    /// Returns true when the font carries embeddable vector outlines.
    pub fn has_vector_outlines(&self) -> bool {
        !self.idx.bitmap_only
    }
}
