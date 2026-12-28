use std::sync::Arc;

use weavon_core::{Context, ScenePayload};

use crate::SceneDoc;

/// Access to the source layout captured during a conversion.
#[doc(hidden)]
pub trait SceneContext {
    /// Borrows the captured layout without cloning its shared handle.
    fn scene(&self) -> Option<&SceneDoc>;

    /// Shares the layout with another consumer.
    fn scene_arc(&self) -> Option<Arc<SceneDoc>>;

    /// Replaces or clears the layout without changing the capture setting.
    fn set_scene(&mut self, scene: Option<Arc<SceneDoc>>);

    /// Removes and returns the layout.
    fn take_scene(&mut self) -> Option<Arc<SceneDoc>>;
}

impl ScenePayload for SceneDoc {}

impl SceneContext for Context {
    fn scene(&self) -> Option<&SceneDoc> {
        self.scene_payload().ok().flatten()
    }

    fn scene_arc(&self) -> Option<Arc<SceneDoc>> {
        self.scene_payload_arc().ok().flatten()
    }

    fn set_scene(&mut self, scene: Option<Arc<SceneDoc>>) {
        self.set_scene_payload(scene);
    }

    fn take_scene(&mut self) -> Option<Arc<SceneDoc>> {
        self.take_scene_payload().ok().flatten()
    }
}

const _: () = {
    const fn shared_between_threads<T: Send + Sync + 'static>() {}
    shared_between_threads::<SceneDoc>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocSettings, Family, SceneBuilder};
    use weavon_core::CompatMode;

    fn layout() -> Arc<SceneDoc> {
        let builder = SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 20);
        Arc::new(builder.finish(&weavon_ast::Pandoc::default()).scene)
    }

    #[test]
    fn the_scene_slot_shares_the_original_layout_and_keeps_capture_separate() {
        let mut context = Context::pure();
        context.set_capture_scene(true);
        assert!(!context.capture_scene());
        assert!(context.scene().is_none());
        context.set_compat_mode(CompatMode::Native);
        let first = layout();
        context.set_scene(Some(Arc::clone(&first)));
        assert!(std::ptr::eq(context.scene().unwrap(), &*first));
        assert_eq!(Arc::strong_count(&first), 2);
        let shared = context.scene_arc().unwrap();
        assert!(Arc::ptr_eq(&shared, &first));
        assert_eq!(Arc::strong_count(&first), 3);
        context.set_scene(Some(layout()));
        assert_eq!(Arc::strong_count(&first), 2);
        let second = context.take_scene().unwrap();
        assert_eq!(Arc::strong_count(&second), 1);
        assert!(context.scene_arc().is_none());
        context.set_scene(Some(second));
        context.set_scene(None);
        assert!(context.take_scene().is_none());
        assert!(context.capture_scene());
    }

    #[test]
    fn a_payload_of_a_different_type_reads_as_no_scene_and_stays_in_the_slot() {
        struct Other;
        impl ScenePayload for Other {}

        let other = Arc::new(Other);
        let mut context = Context::pure();
        context.set_scene_payload(Some(Arc::clone(&other)));
        assert!(context.scene().is_none());
        assert!(context.scene_arc().is_none());
        assert!(context.take_scene().is_none());
        let kept = context.take_scene_payload::<Other>().unwrap().unwrap();
        assert!(Arc::ptr_eq(&kept, &other));
    }
}
