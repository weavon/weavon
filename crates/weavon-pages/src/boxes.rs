use crate::geometry::{Rect, Rotation, Transform2D};

/// The boundaries (ISO 32000-1, 14.11.2) and the rotation of a page.
///
/// A PDF page has its origin at the bottom left and y goes up. The shown
/// page, or display space, has its origin at the top left of the visible
/// crop box after the rotation, and y goes down. Each [`crate::PageItem`]
/// is in display space. A typesetter that gives a media box at the origin
/// and no rotation can use display space directly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageBoxes {
    pub(crate) media: Rect,
    pub(crate) crop: Option<Rect>,
    pub(crate) bleed: Option<Rect>,
    pub(crate) trim: Option<Rect>,
    pub(crate) art: Option<Rect>,
    pub(crate) rotation: Rotation,
}

impl PageBoxes {
    /// The boxes of a page with this media box, no other box and no
    /// rotation.
    pub fn new(media: Rect) -> Self {
        Self {
            media,
            crop: None,
            bleed: None,
            trim: None,
            art: None,
            rotation: Rotation::Deg0,
        }
    }

    /// Sets the crop box as the source gives it.
    pub fn with_crop(self, crop: Rect) -> Self {
        Self {
            crop: Some(crop),
            ..self
        }
    }

    /// Sets the bleed box as the source gives it.
    pub fn with_bleed(self, bleed: Rect) -> Self {
        Self {
            bleed: Some(bleed),
            ..self
        }
    }

    /// Sets the trim box as the source gives it.
    pub fn with_trim(self, trim: Rect) -> Self {
        Self {
            trim: Some(trim),
            ..self
        }
    }

    /// Sets the art box as the source gives it.
    pub fn with_art(self, art: Rect) -> Self {
        Self {
            art: Some(art),
            ..self
        }
    }

    /// Sets the rotation.
    pub fn with_rotation(self, rotation: Rotation) -> Self {
        Self { rotation, ..self }
    }

    /// The media box.
    pub fn media(&self) -> Rect {
        self.media
    }

    /// The visible region, which is the crop box clipped to the media box.
    /// It is the media box when the crop box is absent or has no width or no
    /// height inside the media box.
    pub fn crop(&self) -> Rect {
        self.clip(self.crop).unwrap_or(self.media)
    }

    /// The bleed box clipped to the media box. It is the visible region when
    /// the bleed box is absent or has no width or no height inside the media
    /// box.
    pub fn bleed(&self) -> Rect {
        self.clip(self.bleed).unwrap_or_else(|| self.crop())
    }

    /// The trim box clipped to the media box. It is the visible region when
    /// the trim box is absent or has no width or no height inside the media
    /// box.
    pub fn trim(&self) -> Rect {
        self.clip(self.trim).unwrap_or_else(|| self.crop())
    }

    /// The art box clipped to the media box. It is the visible region when
    /// the art box is absent or has no width or no height inside the media
    /// box.
    pub fn art(&self) -> Rect {
        self.clip(self.art).unwrap_or_else(|| self.crop())
    }

    fn clip(&self, rect: Option<Rect>) -> Option<Rect> {
        rect?
            .intersect(self.media)
            .filter(|clipped| clipped.x0() < clipped.x1() && clipped.y0() < clipped.y1())
    }

    /// The rotation.
    pub fn rotation(&self) -> Rotation {
        self.rotation
    }

    /// The width and the height of the shown page. A quarter turn swaps the
    /// two sides of the crop box.
    pub fn display_size(&self) -> (f32, f32) {
        let crop = self.crop();
        if self.rotation.is_quarter_turn() {
            (crop.height(), crop.width())
        } else {
            (crop.width(), crop.height())
        }
    }

    /// The transform from PDF user space to display space. The visible crop
    /// box goes to `[0, width] × [0, height]` of [`Self::display_size`].
    pub fn pdf_to_display_transform(&self) -> Transform2D {
        let crop = self.crop();
        let (x0, y0, x1, y1) = (crop.x0(), crop.y0(), crop.x1(), crop.y1());
        Transform2D::from_finite(match self.rotation {
            Rotation::Deg0 => [1.0, 0.0, 0.0, -1.0, -x0, y1],
            Rotation::Deg90 => [0.0, 1.0, 1.0, 0.0, -y0, -x0],
            Rotation::Deg180 => [-1.0, 0.0, 0.0, 1.0, x1, -y0],
            Rotation::Deg270 => [0.0, -1.0, -1.0, 0.0, y1, x1],
        })
    }

    /// The part of a rectangle in PDF user space that is inside the visible
    /// region, in display space. It is `None` when the rectangle does not
    /// touch the visible region.
    pub fn pdf_rect_to_display(&self, pdf_rect: Rect) -> Option<Rect> {
        let visible = pdf_rect.intersect(self.crop())?;
        self.pdf_to_display_transform().transform_rect(visible)
    }

    /// The transform from display space to PDF user space, the inverse of
    /// [`Self::pdf_to_display_transform`].
    pub fn display_to_pdf_transform(&self) -> Transform2D {
        let crop = self.crop();
        let (x0, y0, x1, y1) = (crop.x0(), crop.y0(), crop.x1(), crop.y1());
        Transform2D::from_finite(match self.rotation {
            Rotation::Deg0 => [1.0, 0.0, 0.0, -1.0, x0, y1],
            Rotation::Deg90 => [0.0, 1.0, 1.0, 0.0, x0, y0],
            Rotation::Deg180 => [-1.0, 0.0, 0.0, 1.0, x1, y0],
            Rotation::Deg270 => [0.0, -1.0, -1.0, 0.0, x1, y1],
        })
    }
}
