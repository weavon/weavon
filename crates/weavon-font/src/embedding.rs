use crate::face::Face;
use crate::reader::u16_at;

/// Bits 0 to 3 of `fsType`: what a document may do with the font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EmbeddingPermission {
    /// A document may embed the font, and a reader may install it.
    #[default]
    Installable,
    /// A document must not embed the font without the consent of its owner.
    Restricted,
    /// A document may embed the font for viewing and printing only.
    PreviewAndPrint,
    /// A document may embed the font, and a reader may edit the document.
    Editable,
}

/// How a document writer can use the glyphs of a font.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EmbeddingMethod {
    /// Embed a subset with only the used glyphs.
    Subset,
    /// Embed the font with all its glyphs.
    WholeFont,
    /// Embed no font data. Draw each glyph as a path on the page.
    Outlines,
}

/// The embedding permissions of a font.
///
/// The default value is the value of a font without an `OS/2` table:
/// installable, with no other limit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct EmbeddingRights {
    /// What a document may do with the font.
    pub permission: EmbeddingPermission,
    /// True when a document must embed the font with all its glyphs.
    pub no_subsetting: bool,
    /// True when a document may embed only the bitmaps of the font.
    pub bitmap_only: bool,
}

impl EmbeddingRights {
    const RESTRICTED: u16 = 0x0002;
    const PREVIEW_AND_PRINT: u16 = 0x0004;
    const EDITABLE: u16 = 0x0008;
    const NO_SUBSETTING: u16 = 0x0100;
    const BITMAP_ONLY: u16 = 0x0200;

    /// When a font sets more than one permission bit, the least restrictive
    /// permission applies. Versions 0 and 1 define only the permission bits.
    fn from_fs_type(fs_type: u16, version: u16) -> Self {
        let permission = if fs_type & Self::EDITABLE != 0 {
            EmbeddingPermission::Editable
        } else if fs_type & Self::PREVIEW_AND_PRINT != 0 {
            EmbeddingPermission::PreviewAndPrint
        } else if fs_type & Self::RESTRICTED != 0 {
            EmbeddingPermission::Restricted
        } else {
            EmbeddingPermission::Installable
        };
        Self {
            permission,
            no_subsetting: version >= 2 && fs_type & Self::NO_SUBSETTING != 0,
            bitmap_only: version >= 2 && fs_type & Self::BITMAP_ONLY != 0,
        }
    }

    /// Returns how a document writer that embeds outline fonts can use the
    /// font.
    pub fn method(self) -> EmbeddingMethod {
        if self.permission == EmbeddingPermission::Restricted || self.bitmap_only {
            EmbeddingMethod::Outlines
        } else if self.no_subsetting {
            EmbeddingMethod::WholeFont
        } else {
            EmbeddingMethod::Subset
        }
    }
}

impl Face<'_> {
    /// Returns the embedding permissions from `fsType` in the `OS/2` table.
    pub fn embedding_rights(&self) -> EmbeddingRights {
        let os2 = self.opt_table(self.idx.os2);
        match (u16_at(os2, 0), u16_at(os2, 8)) {
            (Some(version), Some(fs_type)) => EmbeddingRights::from_fs_type(fs_type, version),
            _ => EmbeddingRights::default(),
        }
    }
}
