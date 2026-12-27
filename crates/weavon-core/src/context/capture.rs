use std::sync::Arc;
use weavon_scene::{SceneContext, SceneDoc};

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

impl SceneContext for Context {
    fn scene(&self) -> Option<&SceneDoc> {
        self.scene.as_deref()
    }

    fn scene_arc(&self) -> Option<Arc<SceneDoc>> {
        self.scene.clone()
    }

    fn set_scene(&mut self, scene: Option<Arc<SceneDoc>>) {
        self.scene = scene;
    }

    fn take_scene(&mut self) -> Option<Arc<SceneDoc>> {
        self.scene.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CompatMode;
    use weavon_scene::{DocSettings, Family, SceneBuilder};

    #[test]
    fn the_scene_slot_shares_the_original_layout_and_keeps_capture_separate() {
        fn transferable<T: Send + Sync + 'static>() {}
        transferable::<SceneDoc>();
        let build = || {
            let builder = SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 20);
            Arc::new(builder.finish(&weavon_ast::Pandoc::default()).scene)
        };
        let mut context = Context::pure();
        context.set_capture_scene(true);
        assert!(!context.capture_scene());
        assert!(context.scene().is_none());
        context.set_compat_mode(CompatMode::Native);
        let first = build();
        context.set_scene(Some(Arc::clone(&first)));
        assert!(std::ptr::eq(context.scene().unwrap(), &*first));
        assert_eq!(Arc::strong_count(&first), 2);
        let shared = context.scene_arc().unwrap();
        assert!(Arc::ptr_eq(&shared, &first));
        assert_eq!(Arc::strong_count(&first), 3);
        context.set_scene(Some(build()));
        assert_eq!(Arc::strong_count(&first), 2);
        let second = context.take_scene().unwrap();
        assert_eq!(Arc::strong_count(&second), 1);
        assert!(context.scene_arc().is_none());
        context.set_scene(Some(second));
        context.set_scene(None);
        assert!(context.take_scene().is_none());
        assert!(context.capture_scene());
    }
}
