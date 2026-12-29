//! Pictures and their places.

use crate::units::{Emu, SignedEmu};

/// An image file of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Media {
    /// The file format.
    pub format: ImageFormat,
    /// The bytes of the file.
    pub bytes: Vec<u8>,
}

/// An image format that Word shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageFormat {
    /// PNG.
    Png,
    /// JPEG.
    Jpeg,
    /// GIF.
    Gif,
    /// BMP.
    Bmp,
    /// TIFF.
    Tiff,
    /// Enhanced metafile.
    Emf,
    /// Windows metafile.
    Wmf,
}

impl ImageFormat {
    /// The format of an image file, from its first bytes.
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        const SIGNATURES: [(&[u8], ImageFormat); 8] = [
            (b"\x89PNG\r\n\x1a\n", ImageFormat::Png),
            (b"\xFF\xD8\xFF", ImageFormat::Jpeg),
            (b"GIF8", ImageFormat::Gif),
            (b"BM", ImageFormat::Bmp),
            (b"II*\0", ImageFormat::Tiff),
            (b"MM\0*", ImageFormat::Tiff),
            (b"\xD7\xCD\xC6\x9A", ImageFormat::Wmf),
            (b"\x01\0\0\0", ImageFormat::Emf),
        ];
        let emf = || bytes.get(40..44) == Some(b" EMF");
        SIGNATURES
            .iter()
            .find(|(signature, format)| {
                bytes.starts_with(signature) && (*format != Self::Emf || emf())
            })
            .map(|(_, format)| *format)
    }

    pub(crate) const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Tiff => "tiff",
            Self::Emf => "emf",
            Self::Wmf => "wmf",
        }
    }

    pub(crate) const fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
            Self::Tiff => "image/tiff",
            Self::Emf => "image/x-emf",
            Self::Wmf => "image/x-wmf",
        }
    }
}

/// The index of an image in [`SceneDoc::media`](crate::SceneDoc::media).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaIx(pub u32);

/// A picture in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// The image.
    pub media: MediaIx,
    /// The width.
    pub width: Emu,
    /// The height.
    pub height: Emu,
    /// The text for a person who cannot see the picture.
    pub description: String,
    /// Where the picture is.
    pub placement: Placement,
}

/// Where a picture is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Placement {
    /// In the line, like a character (`wp:inline`).
    #[default]
    Inline,
    /// At a place on the page (`wp:anchor`).
    Anchor(Box<Anchor>),
}

/// The place of a picture that is not in the line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Anchor {
    /// The horizontal place.
    pub horizontal: AnchorPosition,
    /// The vertical place.
    pub vertical: AnchorPosition,
    /// How the text goes around the picture.
    pub wrap: Wrap,
    /// The picture is behind the text.
    pub behind_text: bool,
    /// The paint order. A higher number is in front.
    pub order: u32,
    /// The space to the text: above, below, left and right.
    pub distance: [Emu; 4],
}

/// The place of a picture on one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AnchorPosition {
    /// What the place is measured from.
    pub from: AnchorBase,
    /// The place.
    pub place: AnchorPlace,
}

/// What the place of a picture is measured from. Word has the first three values
/// on both axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnchorBase {
    /// The text column, or the paragraph on the vertical axis.
    #[default]
    Text,
    /// The edge of the page.
    Page,
    /// The page margin.
    Margin,
}

/// An offset or an alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorPlace {
    /// A distance to the right or down.
    Offset(SignedEmu),
    /// At the left or the top.
    Start,
    /// In the centre.
    Center,
    /// At the right or the bottom.
    End,
}

impl Default for AnchorPlace {
    fn default() -> Self {
        Self::Offset(SignedEmu::new(0))
    }
}

/// How the text goes around a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Wrap {
    /// Around the box of the picture.
    #[default]
    Square,
    /// Above and below only.
    TopAndBottom,
    /// The text ignores the picture.
    None,
}
