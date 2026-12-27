use std::sync::Arc;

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
