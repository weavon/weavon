//! The mode for Pandoc never sees a scene.

use weavon_scene_docx::*;

use crate::common::{package, sample};

#[test]
fn the_mode_for_pandoc_has_no_scene() {
    let scene = sample();
    for requested in [None, Some(&scene)] {
        for source_unchanged in [false, true] {
            let route = route(WriteMode::CompatPandoc, requested, source_unchanged);
            // `Route::Compat` has no value, so its writer gets nothing of the scene.
            assert!(matches!(route, Route::Compat));
        }
    }
}

#[test]
fn the_native_mode_writes_a_scene_only_when_a_command_asks_for_it() {
    let scene = sample();
    let native = |requested, unchanged| route(WriteMode::NativeScene, requested, unchanged);
    assert!(matches!(native(None, true), Route::Replay));
    assert!(matches!(native(None, false), Route::Flow));
    assert!(matches!(native(Some(&scene), true), Route::Scene(_)));
    assert!(matches!(native(Some(&scene), false), Route::Scene(_)));
}

#[test]
fn a_question_about_the_route_does_not_change_the_scene() {
    let scene = sample();
    let before = (scene.clone(), package(&scene));
    let _ = route(WriteMode::CompatPandoc, Some(&scene), false);
    assert_eq!((scene.clone(), package(&scene)), before);
}
