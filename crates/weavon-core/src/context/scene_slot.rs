//! The slot of a [`Context`] for the layout model of the source document.
//!
//! The model lives in `weavon-scene`, which depends on this crate, so the slot
//! holds an erased handle. `weavon_scene::SceneContext` gives typed access.

use std::any::Any;
use std::sync::Arc;

use super::Context;

/// A layout model that [`Context::set_scene_payload`] can store.
///
/// `weavon_scene::SceneDoc` is the one type of Weavon that implements it. Rust
/// cannot stop a different crate from implementing it too, so each typed access
/// checks the type of the stored model.
#[doc(hidden)]
pub trait ScenePayload: Any + Send + Sync + 'static {}

/// The slot holds a layout model of a different type than the caller names.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScenePayloadMismatch;

impl Context {
    /// Borrows the stored layout model. An empty slot gives `Ok(None)`.
    ///
    /// # Errors
    ///
    /// [`ScenePayloadMismatch`] when the slot holds a different type.
    #[doc(hidden)]
    pub fn scene_payload<T: ScenePayload>(&self) -> Result<Option<&T>, ScenePayloadMismatch> {
        self.inner
            .scene
            .as_deref()
            .map(|payload| payload.downcast_ref().ok_or(ScenePayloadMismatch))
            .transpose()
    }

    /// Shares the stored layout model. An empty slot gives `Ok(None)`.
    ///
    /// # Errors
    ///
    /// [`ScenePayloadMismatch`] when the slot holds a different type.
    #[doc(hidden)]
    pub fn scene_payload_arc<T: ScenePayload>(
        &self,
    ) -> Result<Option<Arc<T>>, ScenePayloadMismatch> {
        let payload = self.inner.scene.clone().map(Arc::downcast);
        payload.transpose().map_err(|_| ScenePayloadMismatch)
    }

    /// Replaces or clears the stored layout model, whatever type it has.
    #[doc(hidden)]
    pub fn set_scene_payload<T: ScenePayload>(&mut self, payload: Option<Arc<T>>) {
        self.inner.scene = payload.map(|payload| payload as Arc<dyn Any + Send + Sync>);
    }

    /// Removes and returns the stored layout model. An empty slot gives
    /// `Ok(None)`.
    ///
    /// # Errors
    ///
    /// [`ScenePayloadMismatch`] when the slot holds a different type. The model
    /// stays in the slot.
    #[doc(hidden)]
    pub fn take_scene_payload<T: ScenePayload>(
        &mut self,
    ) -> Result<Option<Arc<T>>, ScenePayloadMismatch> {
        let payload = self.inner.scene.take().map(Arc::downcast);
        payload.transpose().map_err(|payload| {
            self.inner.scene = Some(payload);
            ScenePayloadMismatch
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct Pages(u8);
    struct Slides;

    impl ScenePayload for Pages {}
    impl ScenePayload for Slides {}

    #[test]
    fn an_empty_slot_is_no_mismatch() {
        let mut context = Context::pure();
        assert_eq!(context.scene_payload::<Pages>(), Ok(None));
        assert_eq!(context.scene_payload_arc::<Pages>(), Ok(None));
        assert_eq!(context.take_scene_payload::<Pages>(), Ok(None));
    }

    #[test]
    fn a_borrow_adds_no_handle_a_share_adds_one_and_a_take_moves_the_stored_one() {
        let pages = Arc::new(Pages(1));
        let mut context = Context::pure();
        context.set_scene_payload(Some(Arc::clone(&pages)));
        assert_eq!(Arc::strong_count(&pages), 2);

        let borrowed = context.scene_payload::<Pages>().unwrap().unwrap();
        assert!(std::ptr::eq(borrowed, &*pages));
        assert_eq!(Arc::strong_count(&pages), 2);

        let shared = context.scene_payload_arc::<Pages>().unwrap().unwrap();
        assert!(Arc::ptr_eq(&shared, &pages));
        assert_eq!(Arc::strong_count(&pages), 3);

        let taken = context.take_scene_payload::<Pages>().unwrap().unwrap();
        assert!(Arc::ptr_eq(&taken, &pages));
        assert_eq!(Arc::strong_count(&pages), 3);
        assert_eq!(context.scene_payload::<Pages>(), Ok(None));
    }

    #[test]
    fn a_wrong_type_is_a_mismatch_and_leaves_the_model_in_the_slot() {
        let pages = Arc::new(Pages(1));
        let mut context = Context::pure();
        context.set_scene_payload(Some(Arc::clone(&pages)));

        assert!(context.scene_payload::<Slides>().is_err());
        assert!(context.scene_payload_arc::<Slides>().is_err());
        assert!(context.take_scene_payload::<Slides>().is_err());

        assert_eq!(Arc::strong_count(&pages), 2);
        let kept = context.take_scene_payload::<Pages>().unwrap().unwrap();
        assert!(Arc::ptr_eq(&kept, &pages));
    }

    #[test]
    fn a_store_replaces_a_model_of_any_type() {
        let pages = Arc::new(Pages(1));
        let mut context = Context::pure();
        context.set_scene_payload(Some(Arc::clone(&pages)));
        context.set_scene_payload(Some(Arc::new(Slides)));
        assert_eq!(Arc::strong_count(&pages), 1);
        assert!(context.scene_payload::<Slides>().unwrap().is_some());

        context.set_scene_payload::<Pages>(None);
        assert!(context.scene_payload::<Slides>().unwrap().is_none());
    }
}
