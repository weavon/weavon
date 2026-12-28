use super::Context;
use crate::OfficeShadow;

impl Context {
    /// Borrows the source data for an Office round trip.
    pub fn office_shadow(&self) -> Option<&OfficeShadow> {
        self.office_shadow.as_ref()
    }

    /// Replaces or clears the source data without changing the capture setting.
    pub fn set_office_shadow(&mut self, shadow: Option<OfficeShadow>) {
        self.office_shadow = shadow;
    }

    /// Removes and returns the source data for an Office round trip.
    pub fn take_office_shadow(&mut self) -> Option<OfficeShadow> {
        self.office_shadow.take()
    }

    /// Controls whether native DOCX and PPTX readers capture
    /// [`Self::office_shadow`] and preserve round-trip style metadata.
    pub fn set_preserve_office_shadow(&mut self, enable: bool) {
        self.inner.preserve_office_shadow = enable;
    }

    /// Returns `true` when native Office readers should capture a lossless
    /// round-trip shadow. Always `false` in compat mode.
    pub fn preserve_office_shadow(&self) -> bool {
        self.inner.preserve_office_shadow && self.inner.compat.is_native()
    }

    /// Controls whether a native reader captures the source layout. A
    /// caller enables it when the output is a page format, for example PDF.
    pub fn set_capture_scene(&mut self, enable: bool) {
        self.inner.capture_scene = enable;
    }

    /// Returns `true` when a native reader captures the source layout.
    /// Always `false` in compat mode.
    pub fn capture_scene(&self) -> bool {
        self.inner.capture_scene && self.inner.compat.is_native()
    }
}
