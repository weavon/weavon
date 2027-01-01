//! Font collections (`.ttc` and `.otc` files) and the selection of a face
//! by style.
//!
//! A collection file starts with the `ttcf` header. The header gives the
//! offset of the table directory of each face. The table records in each
//! directory give offsets from the start of the whole file, not from the
//! start of the directory, so a [`Face`] of a collection keeps the bytes of
//! the whole file.

use crate::error::{FontError, FontLimits};
use crate::face::Face;
use crate::reader::{u16_at, u32_at};

/// The tag `ttcf` at the start of a font collection.
pub(crate) const TTCF: u32 = 0x7474_6366;

/// The weight, slope and width of a face.
///
/// [`Face::style`] reads the values from the `OS/2` and `head` tables.
/// [`Collection::best_match`] compares them with a requested style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceStyle {
    /// The weight class from 1 to 1000: 400 is regular, 700 is bold.
    pub weight: u16,
    /// True for an italic or an oblique face.
    pub italic: bool,
    /// The width class from 1 (ultra-condensed) to 9 (ultra-expanded): 5 is
    /// normal.
    pub width: u16,
}

impl FaceStyle {
    /// The regular style: weight 400, upright, normal width.
    pub const REGULAR: Self = Self {
        weight: 400,
        italic: false,
        width: 5,
    };
    /// The bold style: weight 700, upright, normal width.
    pub const BOLD: Self = Self {
        weight: 700,
        italic: false,
        width: 5,
    };
    /// The italic style: weight 400, italic, normal width.
    pub const ITALIC: Self = Self {
        weight: 400,
        italic: true,
        width: 5,
    };
    /// The bold italic style: weight 700, italic, normal width.
    pub const BOLD_ITALIC: Self = Self {
        weight: 700,
        italic: true,
        width: 5,
    };

    /// Returns true when the weight is 600 (semibold) or more.
    pub fn is_bold(&self) -> bool {
        self.weight >= 600
    }

    /// Returns how far `self` is from `wanted`. A smaller value is a better
    /// match. A different slope costs more than any width difference, and a
    /// width difference costs more than any weight difference.
    fn distance(&self, wanted: &Self) -> u32 {
        let slope = if self.italic == wanted.italic {
            0
        } else {
            100_000
        };
        let width = u32::from(self.width.abs_diff(wanted.width)) * 1000;
        slope + width + u32::from(self.weight.abs_diff(wanted.weight))
    }
}

impl Default for FaceStyle {
    fn default() -> Self {
        Self::REGULAR
    }
}

/// The faces of a font file.
///
/// A collection file (`ttcf`) has one or more faces. A single TrueType or
/// OpenType font is a collection of one face, so the same code reads both
/// kinds of file.
///
/// ```
/// use weavon_font::{Collection, FaceStyle, FontLimits};
///
/// # fn faces(bytes: &[u8]) -> Result<(), weavon_font::FontError> {
/// let collection = Collection::parse(bytes, &FontLimits::default())?;
/// let bold = collection.best_match(FaceStyle::BOLD).unwrap_or(0);
/// let face = collection.face(bold)?;
/// println!("{:?}", face.postscript_name());
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug)]
pub struct Collection<'a> {
    data: &'a [u8],
    /// The offset of the table directory of each face.
    directories: Vec<usize>,
    /// The major version of the `ttcf` header, or `None` for a single font.
    version: Option<u16>,
    limits: FontLimits,
}

impl<'a> Collection<'a> {
    /// Reads the header of a font collection, or of a single font.
    ///
    /// # Errors
    ///
    /// Returns an error if the file is larger than a limit, if the `ttcf`
    /// header is truncated, has an unknown version, has no faces or has more
    /// faces than [`FontLimits::max_collection_faces`]. The faces are
    /// parsed only when [`Collection::face`] reads them.
    pub fn parse(data: &'a [u8], limits: &FontLimits) -> Result<Self, FontError> {
        let (directories, version) = directories(data, limits)?;
        Ok(Self {
            data,
            directories,
            version,
            limits: *limits,
        })
    }

    /// Returns the number of faces.
    pub fn len(&self) -> usize {
        self.directories.len()
    }

    /// Returns true when the file has no faces. A parsed file always has at
    /// least one face, so this is always false.
    pub fn is_empty(&self) -> bool {
        self.directories.is_empty()
    }

    /// Returns true when the file is a font collection (`ttcf`), and false
    /// for a single font.
    pub fn is_collection(&self) -> bool {
        self.version.is_some()
    }

    /// Returns the major version of the `ttcf` header (1 or 2), or `None`
    /// for a single font.
    pub fn version(&self) -> Option<u16> {
        self.version
    }

    /// Parses the face at `index`.
    ///
    /// # Errors
    ///
    /// Returns [`FontError::FaceIndexOutOfRange`] for an index that is not
    /// smaller than [`Collection::len`], or the error of [`Face::parse`].
    pub fn face(&self, index: usize) -> Result<Face<'a>, FontError> {
        let dir = *self
            .directories
            .get(index)
            .ok_or(FontError::FaceIndexOutOfRange {
                index,
                count: self.directories.len(),
            })?;
        Face::parse_at(self.data, dir, index, self.is_collection(), &self.limits)
    }

    /// Returns the index of the face that is nearest to `wanted`.
    ///
    /// The slope (italic or upright) counts first, then the width, then the
    /// weight. Of two faces at the same distance, the first one wins. Faces
    /// that do not parse do not count. Returns `None` when no face parses.
    pub fn best_match(&self, wanted: FaceStyle) -> Option<usize> {
        (0..self.len())
            .filter_map(|index| {
                let face = self.face(index).ok()?;
                Some((face.style().distance(&wanted), index))
            })
            .min()
            .map(|(_, index)| index)
    }
}

/// Returns the offset of the table directory of each face, and the major
/// version of the `ttcf` header (`None` for a single font).
fn directories(data: &[u8], limits: &FontLimits) -> Result<(Vec<usize>, Option<u16>), FontError> {
    const TRUNCATED: FontError = FontError::BadCollection("the header is truncated");
    if u32_at(data, 0) != Some(TTCF) {
        if data.len() > limits.max_font_bytes {
            return Err(FontError::TooLarge {
                len: data.len(),
                max: limits.max_font_bytes,
            });
        }
        return Ok((vec![0], None));
    }
    if data.len() > limits.max_collection_bytes {
        return Err(FontError::TooLarge {
            len: data.len(),
            max: limits.max_collection_bytes,
        });
    }
    let major = u16_at(data, 4).ok_or(TRUNCATED)?;
    let minor = u16_at(data, 6).ok_or(TRUNCATED)?;
    if !matches!(major, 1 | 2) || minor != 0 {
        return Err(FontError::BadCollection(cold!(
            "the version is not 1.0 or 2.0"
        )));
    }
    let count = u32_at(data, 8).ok_or(TRUNCATED)?;
    if count == 0 {
        return Err(FontError::BadCollection(cold!(
            "the collection has no faces"
        )));
    }
    if count > limits.max_collection_faces {
        return Err(FontError::TooManyFaces(count));
    }
    let count = usize::try_from(count).map_err(|_| FontError::TooManyFaces(count))?;
    // The face directories come after the offset array and, in version
    // 2.0, after the three `DSIG` fields (12 bytes).
    let dsig_fields = if major == 2 { 12 } else { 0 };
    let header_end = count
        .checked_mul(4)
        .and_then(|n| n.checked_add(12 + dsig_fields))
        .ok_or(TRUNCATED)?;
    if data.len() < header_end {
        return Err(TRUNCATED);
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let offset = u32_at(data, 12 + 4 * i).ok_or(TRUNCATED)?;
        let offset = usize::try_from(offset)
            .map_err(|_| FontError::BadCollection(cold!("a face offset is too large")))?;
        // The offset table of the face (12 bytes) must be in the file.
        if offset < header_end || data.len().saturating_sub(12) < offset {
            return Err(FontError::BadCollection(cold!(
                "a face offset is outside the file"
            )));
        }
        out.push(offset);
    }
    Ok((out, Some(major)))
}

/// Returns the table directory offset of the face at `index`, and true when
/// the file is a collection.
pub(crate) fn directory(
    data: &[u8],
    index: usize,
    limits: &FontLimits,
) -> Result<(usize, bool), FontError> {
    let (dirs, version) = directories(data, limits)?;
    let dir = *dirs.get(index).ok_or(FontError::FaceIndexOutOfRange {
        index,
        count: dirs.len(),
    })?;
    Ok((dir, version.is_some()))
}
