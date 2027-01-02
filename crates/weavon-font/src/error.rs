//! Errors and resource limits for font parsing.

use std::fmt;

/// Resource limits for untrusted font data.
///
/// The parser rejects a font that goes above a limit. The defaults accept all
/// normal fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontLimits {
    /// The maximum size of a single font file in bytes.
    pub max_font_bytes: usize,
    /// The maximum size of a font collection file (`.ttc`, `.otc`) in bytes.
    /// A collection holds several faces, so it can be larger than one font.
    pub max_collection_bytes: usize,
    /// The maximum number of faces in a font collection (`numFonts`).
    pub max_collection_faces: u32,
    /// The maximum number of glyphs (`maxp.numGlyphs`).
    pub max_glyphs: u16,
    /// The maximum nesting depth of composite glyphs.
    pub max_composite_depth: u8,
    /// The maximum number of tables in the table directory.
    pub max_table_count: u16,
}

impl Default for FontLimits {
    fn default() -> Self {
        Self {
            max_font_bytes: 32 * 1024 * 1024,
            max_collection_bytes: 256 * 1024 * 1024,
            max_collection_faces: 1024,
            max_glyphs: u16::MAX,
            max_composite_depth: 16,
            max_table_count: 256,
        }
    }
}

/// A font parsing or subsetting error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    /// The font file is larger than [`FontLimits::max_font_bytes`], or the
    /// collection file is larger than [`FontLimits::max_collection_bytes`].
    TooLarge {
        /// The size of the font file.
        len: usize,
        /// The limit.
        max: usize,
    },
    /// The first four bytes are not a known SFNT version.
    BadMagic(u32),
    /// The header of a font collection (`ttcf`) is not valid.
    BadCollection(&'static str),
    /// A font collection has more faces than
    /// [`FontLimits::max_collection_faces`].
    TooManyFaces(u32),
    /// The requested face index is not smaller than the number of faces.
    FaceIndexOutOfRange {
        /// The requested index.
        index: usize,
        /// The number of faces in the file.
        count: usize,
    },
    /// The table directory has more tables than [`FontLimits::max_table_count`].
    TooManyTables(u16),
    /// The font has more glyphs than [`FontLimits::max_glyphs`].
    TooManyGlyphs(u16),
    /// A required table is missing.
    MissingTable([u8; 4]),
    /// A table or a structure in a table ends before its declared end.
    Truncated([u8; 4]),
    /// A table has a value that is not valid.
    BadTable {
        /// The tag of the table.
        tag: [u8; 4],
        /// What is wrong.
        reason: &'static str,
    },
    /// A glyph ID is not smaller than the number of glyphs.
    GlyphOutOfRange(u16),
    /// Composite glyphs are nested deeper than
    /// [`FontLimits::max_composite_depth`], or they make a cycle.
    CompositeTooDeep,
    /// A composite glyph has too many components in total.
    TooManyComponents,
    /// The operation needs TrueType (`glyf`) outlines, but the font has CFF
    /// outlines.
    UnsupportedOutline,
    /// A table that the subsetter writes is too large for its offset fields.
    Overflow([u8; 4]),
}

fn push_tag(out: &mut String, tag: &[u8; 4]) {
    for &b in tag {
        out.push(if b.is_ascii_graphic() || b == b' ' {
            char::from(b)
        } else {
            '?'
        });
    }
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use weavon_data::{push_hex, push_u64};
        let mut out = String::new();
        match self {
            Self::TooLarge { len, max } => {
                out.push_str("font has ");
                push_u64(&mut out, *len as u64);
                out.push_str(" bytes, which is more than the limit ");
                push_u64(&mut out, *max as u64);
            }
            Self::BadMagic(v) => {
                out.push_str("unknown SFNT version 0x");
                push_hex(&mut out, u64::from(*v), 8, true);
            }
            Self::BadCollection(reason) => {
                out.push_str("font collection is not valid: ");
                out.push_str(reason);
            }
            Self::TooManyFaces(n) => {
                out.push_str("font collection has ");
                push_u64(&mut out, u64::from(*n));
                out.push_str(" faces, which is too many");
            }
            Self::FaceIndexOutOfRange { index, count } => {
                out.push_str("face index ");
                push_u64(&mut out, *index as u64);
                out.push_str(" is out of range: the file has ");
                push_u64(&mut out, *count as u64);
                out.push_str(" faces");
            }
            Self::TooManyTables(n) => {
                out.push_str("font has ");
                push_u64(&mut out, u64::from(*n));
                out.push_str(" tables, which is too many");
            }
            Self::TooManyGlyphs(n) => {
                out.push_str("font has ");
                push_u64(&mut out, u64::from(*n));
                out.push_str(" glyphs, which is too many");
            }
            Self::MissingTable(t) => {
                out.push_str("required table '");
                push_tag(&mut out, t);
                out.push_str("' is missing");
            }
            Self::Truncated(t) => {
                out.push_str("table '");
                push_tag(&mut out, t);
                out.push_str("' is truncated");
            }
            Self::BadTable { tag, reason } => {
                out.push_str("table '");
                push_tag(&mut out, tag);
                out.push_str("' is not valid: ");
                out.push_str(reason);
            }
            Self::GlyphOutOfRange(g) => {
                out.push_str("glyph ");
                push_u64(&mut out, u64::from(*g));
                out.push_str(" is out of range");
            }
            Self::CompositeTooDeep => {
                return f.write_str(cold!(
                    "composite glyphs are nested too deeply or make a cycle"
                ));
            }
            Self::TooManyComponents => {
                return f.write_str(cold!("composite glyph has too many components"));
            }
            Self::UnsupportedOutline => {
                return f.write_str(cold!("the font does not have TrueType outlines"));
            }
            Self::Overflow(t) => {
                out.push_str("table '");
                push_tag(&mut out, t);
                out.push_str("' is too large");
            }
        }
        f.write_str(&out)
    }
}

impl std::error::Error for FontError {}
